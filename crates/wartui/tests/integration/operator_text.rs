//! A line a phone or Pager screen shows never holds an error's own text: an HTTP client's, the
//! OS's, SQLite's or a Bluetooth stack's. The line says what failed and what to do, and the error's
//! text goes to the log. The wording tests check only the strings they are fed, so a line built
//! from an error passes them until one feeds it that error. This scan fails on the pattern itself.
//!
//! It reads the wording modules of `wartui-mobile` and `wartui-pager`, listed from their
//! directories so a new file is covered without a list to update. Only those two: the terminal
//! keeps the OS's words for a file or network error, so the rule there has exceptions a name scan
//! cannot tell apart. Items under `#[cfg(test)]` are skipped, since tests build errors and name
//! them freely.
//!
//! It flags a binding or field named like an error ([`ERROR_NAMES`]) whose text goes into a
//! string: a formatting macro that interpolates it, inline or as an argument, a conversion called
//! on it ([`CONVERSIONS`]), `String::from` of it, and `push_str` of it. An error passed to a
//! function that words it is not flagged. The scan cannot see an error bound under another name
//! (`let text = said;`), a bare one returned from a function, a `Display` impl that prints a
//! source, or a `Debug` print of a struct that holds one.
//!
//! An approved exception in [`APPROVED`] names an item and matches every finding inside it. The
//! PR that needs one adds it, with its reason, for review.

use std::fmt;
use std::path::Path;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use syn::{ImplItem, Item, TraitItem, Type};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The front ends scanned: each one's `src/wording.rs` and every `.rs` under `src/wording/`.
const CRATES: &[&str] = &["crates/wartui-mobile", "crates/wartui-pager"];

/// The names an error's binding takes in this code. `reason`, `why` and `cause` stay off the
/// list: in today's code they hold words the wording wrote itself, or a site's own reason.
const ERROR_NAMES: &[&str] = &["error", "err", "e", "said", "source"];

/// The macros that build or print a string. `panic!` stays off: it is not operator text.
const FORMAT_MACROS: &[&str] =
    &["format", "write", "writeln", "format_args", "print", "println", "eprint", "eprintln"];

/// The methods that make a string of an error's text, flagged when called with no argument on a
/// name in [`ERROR_NAMES`]. `TransportError::said()` returns `&str`, so its text leaves through a
/// conversion as readily as through a macro.
const CONVERSIONS: &[&str] = &["to_string", "to_owned", "into", "clone"];

/// An approved exception: every finding inside `item` in `path`.
struct Approved {
    path: &'static str,
    item: &'static str,
    reason: &'static str,
}

const APPROVED: &[Approved] = &[
    Approved {
        path: "crates/wartui-mobile/src/wording/captures.rs",
        item: "chain",
        reason: "joins an error's sources for the log: its callers in `app.rs` pass it only to \
                 `tracing::warn!` when an export fails",
    },
    Approved {
        path: "crates/wartui-pager/src/wording/upload.rs",
        item: "chain",
        reason: "joins an error's sources for the log: its caller in `captures.rs` passes it only \
                 to `tracing::warn!` when an export fails",
    },
];

/// One place an error's text goes into a string.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Finding {
    path: String,
    item: String,
    what: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.path, self.item, self.what)
    }
}

/// The wording files, as root-relative paths. Fails when a crate's `wording.rs` or `wording/`
/// is missing or empty, so a rename cannot turn the scan into a no-op.
fn wording_files() -> Vec<String> {
    let mut files = Vec::new();
    for krate in CRATES {
        let module = format!("{krate}/src/wording.rs");
        assert!(Path::new(ROOT).join(&module).is_file(), "{module} is missing");
        files.push(module);
        let dir = format!("{krate}/src/wording");
        let before = files.len();
        collect_rs(&dir, &mut files);
        assert!(files.len() > before, "{dir} holds no .rs file");
    }
    files
}

/// Every `.rs` file under `dir`, named from the root.
fn collect_rs(dir: &str, files: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(Path::new(ROOT).join(dir))
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .map(|entry| entry.unwrap_or_else(|e| panic!("{dir}: {e}")))
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let rel = format!("{dir}/{}", entry.file_name().to_string_lossy());
        let file_type = entry.file_type().unwrap_or_else(|e| panic!("{rel}: {e}"));
        if file_type.is_dir() {
            collect_rs(&rel, files);
        } else if file_type.is_file() && rel.ends_with(".rs") {
            files.push(rel);
        }
    }
}

fn scan_tree() -> Vec<Finding> {
    wording_files()
        .iter()
        .flat_map(|rel| {
            let source = std::fs::read_to_string(Path::new(ROOT).join(rel))
                .unwrap_or_else(|e| panic!("{rel}: {e}"));
            scan_source(rel, &source)
        })
        .collect()
}

/// The findings in `source`, a file named `path`.
fn scan_source(path: &str, source: &str) -> Vec<Finding> {
    let file = syn::parse_file(source).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut out = Vec::new();
    visit_items(&file.items, "", path, &mut out);
    out
}

fn visit_items(items: &[Item], prefix: &str, path: &str, out: &mut Vec<Finding>) {
    for item in items {
        let tokens = item.to_token_stream();
        if is_test_only(&tokens) {
            continue;
        }
        match item {
            Item::Fn(f) => emit(path, join(prefix, &f.sig.ident.to_string()), tokens, out),
            Item::Impl(imp) => {
                let ty = type_name(&imp.self_ty);
                for it in &imp.items {
                    let tokens = it.to_token_stream();
                    if is_test_only(&tokens) {
                        continue;
                    }
                    let name = match it {
                        ImplItem::Fn(f) => format!("{ty}::{}", f.sig.ident),
                        ImplItem::Const(c) => format!("{ty}::{}", c.ident),
                        _ => format!("impl {ty}"),
                    };
                    emit(path, join(prefix, &name), tokens, out);
                }
            }
            Item::Trait(t) => {
                for it in &t.items {
                    let tokens = it.to_token_stream();
                    if is_test_only(&tokens) {
                        continue;
                    }
                    let name = match it {
                        TraitItem::Fn(f) => format!("{}::{}", t.ident, f.sig.ident),
                        _ => format!("trait {}", t.ident),
                    };
                    emit(path, join(prefix, &name), tokens, out);
                }
            }
            Item::Mod(m) => {
                if let Some((_, items)) = &m.content {
                    visit_items(items, &join(prefix, &m.ident.to_string()), path, out);
                }
            }
            other => emit(path, join(prefix, &kind_name(other)), tokens, out),
        }
    }
}

/// Record a finding in `item` for each place `tokens` put an error's text into a string.
fn emit(path: &str, item: String, tokens: TokenStream, out: &mut Vec<Finding>) {
    let mut whats = Vec::new();
    visit_tokens(tokens, &mut whats);
    out.extend(whats.into_iter().map(|what| Finding {
        path: path.to_owned(),
        item: item.clone(),
        what,
    }));
}

/// Walk `tokens`, inside groups too, for a formatting macro that interpolates an error, a
/// conversion called on one, and `String::from` or `push_str` of one.
fn visit_tokens(tokens: TokenStream, whats: &mut Vec<String>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(ident) => {
                let name = ident.to_string();
                let after = &trees[i + 1..];
                if FORMAT_MACROS.contains(&name.as_str())
                    && let [TokenTree::Punct(bang), TokenTree::Group(args), ..] = after
                    && bang.as_char() == '!'
                {
                    check_macro(&name, args.stream(), whats);
                }
                if ERROR_NAMES.contains(&name.as_str())
                    && let [
                        TokenTree::Punct(dot),
                        TokenTree::Ident(call),
                        TokenTree::Group(args),
                        ..,
                    ] = after
                    && is_dot(dot)
                    && CONVERSIONS.contains(&call.to_string().as_str())
                    && args.delimiter() == Delimiter::Parenthesis
                    && args.stream().is_empty()
                {
                    whats.push(format!("`{}.{call}()`", chain_ending_at(&trees[..=i])));
                }
                if name == "from"
                    && i >= 3
                    && let [TokenTree::Ident(ty), TokenTree::Punct(c1), TokenTree::Punct(c2)] =
                        &trees[i - 3..i]
                    && ty == "String"
                    && c1.as_char() == ':'
                    && c2.as_char() == ':'
                    && let Some(passed) = call_argument(after)
                {
                    whats.push(format!("`String::from({passed})`"));
                }
                if name == "push_str"
                    && let Some(TokenTree::Punct(dot)) = i.checked_sub(1).map(|at| &trees[at])
                    && is_dot(dot)
                    && let Some(passed) = call_argument(after)
                {
                    whats.push(format!("`push_str({passed})`"));
                }
            }
            TokenTree::Group(group) => visit_tokens(group.stream(), whats),
            _ => {}
        }
    }
}

/// Check the arguments of `name!`: its format string's inline arguments, then the arguments
/// after it.
fn check_macro(name: &str, args: TokenStream, whats: &mut Vec<String>) {
    let args = split_args(args);
    let at = usize::from(matches!(name, "write" | "writeln"));
    let Some(format) = args.get(at) else { return };
    // A format string that is not a literal, as `concat!(…)`, still has its arguments checked.
    if let Ok(format) = syn::parse2::<syn::LitStr>(format.iter().cloned().collect()) {
        for placeholder in placeholders(&format.value()) {
            let named = placeholder.split(':').next().unwrap_or_default().trim();
            if ERROR_NAMES.contains(&named) {
                whats.push(format!("`{name}!` interpolates `{{{placeholder}}}`"));
            }
        }
    }
    for arg in &args[at + 1..] {
        if let Some(passed) = passed_name(arg) {
            whats.push(format!("`{name}!` passes `{passed}`"));
        }
    }
}

/// `tokens` split at their top-level commas.
fn split_args(tokens: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut args = vec![Vec::new()];
    for tree in tokens {
        match &tree {
            TokenTree::Punct(punct) if punct.as_char() == ',' => args.push(Vec::new()),
            _ => args.last_mut().expect("args starts with one").push(tree),
        }
    }
    args.retain(|arg| !arg.is_empty());
    args
}

/// The text inside each `{…}` of a format string, `{{` and `}}` escapes aside.
fn placeholders(format: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = format;
    while let Some(at) = rest.find(['{', '}']) {
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            rest = &tail[2..];
        } else if let Some(after) = tail.strip_prefix('}') {
            rest = after;
        } else if let Some(end) = tail.find('}') {
            found.push(&tail[1..end]);
            rest = &tail[end + 1..];
        } else {
            break;
        }
    }
    found
}

/// The error's text when a macro argument is [`error_text`], alone or as `name = ` one.
fn passed_name(arg: &[TokenTree]) -> Option<String> {
    match arg {
        [TokenTree::Ident(_), TokenTree::Punct(eq), value @ ..]
            if eq.as_char() == '=' && eq.spacing() == Spacing::Alone =>
        {
            error_text(value)
        }
        _ => error_text(arg),
    }
}

/// The error's text when `trees` open with a parenthesized argument that is [`error_text`].
fn call_argument(trees: &[TokenTree]) -> Option<String> {
    match trees {
        [TokenTree::Group(args), ..] if args.delimiter() == Delimiter::Parenthesis => {
            error_text(&args.stream().into_iter().collect::<Vec<_>>())
        }
        _ => None,
    }
}

/// The field chain `trees` hold, behind any `&` or `*`, when it is identifiers joined by `.` and
/// nothing else, and its last identifier is in [`ERROR_NAMES`]. A bare name is a chain of one.
fn error_text(trees: &[TokenTree]) -> Option<String> {
    let mut rest = trees;
    while let [TokenTree::Punct(punct), tail @ ..] = rest
        && matches!(punct.as_char(), '&' | '*')
    {
        rest = tail;
    }
    let [TokenTree::Ident(first), tail @ ..] = rest else { return None };
    let mut parts = vec![first.to_string()];
    rest = tail;
    while let [TokenTree::Punct(dot), TokenTree::Ident(next), tail @ ..] = rest
        && is_dot(dot)
    {
        parts.push(next.to_string());
        rest = tail;
    }
    let last = parts.last().map(String::as_str).unwrap_or_default();
    (rest.is_empty() && ERROR_NAMES.contains(&last)).then(|| parts.join("."))
}

/// The field chain that ends with the last of `trees`, an identifier: `self.said` for `said`.
fn chain_ending_at(trees: &[TokenTree]) -> String {
    let mut parts = Vec::new();
    let mut rest = trees;
    while let [head @ .., TokenTree::Ident(ident)] = rest {
        parts.push(ident.to_string());
        match head {
            [before @ .., TokenTree::Punct(dot)] if is_dot(dot) => rest = before,
            _ => break,
        }
    }
    parts.reverse();
    parts.join(".")
}

/// Whether `punct` is a field access's `.`, not part of `..`.
fn is_dot(punct: &proc_macro2::Punct) -> bool {
    punct.as_char() == '.' && punct.spacing() == Spacing::Alone
}

/// Whether the outer attributes leading `tokens` hold a `cfg` that needs `test`.
fn is_test_only(tokens: &TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    trees
        .chunks(2)
        .map_while(|pair| match pair {
            [TokenTree::Punct(hash), TokenTree::Group(attr)]
                if hash.as_char() == '#' && attr.delimiter() == Delimiter::Bracket =>
            {
                Some(attr.stream())
            }
            _ => None,
        })
        .any(|attr| match attr.into_iter().collect::<Vec<_>>().as_slice() {
            [TokenTree::Ident(cfg), TokenTree::Group(predicate)] if cfg == "cfg" => {
                needs_test(predicate.stream())
            }
            _ => false,
        })
}

/// Whether a `cfg` predicate holds only when `test` does: `test`, or `all(…)` with such a part.
fn needs_test(predicate: TokenStream) -> bool {
    match predicate.into_iter().collect::<Vec<_>>().as_slice() {
        [TokenTree::Ident(test)] => test == "test",
        [TokenTree::Ident(all), TokenTree::Group(parts)] if all == "all" => {
            split_args(parts.stream())
                .into_iter()
                .any(|part| needs_test(part.into_iter().collect()))
        }
        _ => false,
    }
}

/// The name of an item that is not a fn, impl, trait or module: its kind and name.
fn kind_name(item: &Item) -> String {
    match item {
        Item::Const(c) => format!("const {}", c.ident),
        Item::Static(s) => format!("static {}", s.ident),
        Item::Struct(s) => format!("struct {}", s.ident),
        Item::Enum(e) => format!("enum {}", e.ident),
        Item::Macro(m) => {
            format!("macro {}", m.ident.as_ref().map(ToString::to_string).unwrap_or_default())
        }
        _ => "(item)".to_owned(),
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() { name.to_owned() } else { format!("{prefix}::{name}") }
}

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Path(path) => {
            path.path.segments.last().map(|segment| segment.ident.to_string()).unwrap_or_default()
        }
        other => other.to_token_stream().to_string(),
    }
}

fn approves(approved: &Approved, finding: &Finding) -> bool {
    approved.path == finding.path && approved.item == finding.item
}

#[test]
fn operator_text_wording_interpolates_no_error_when_scanned() {
    let unapproved: Vec<String> = scan_tree()
        .into_iter()
        .filter(|finding| !APPROVED.iter().any(|approved| approves(approved, finding)))
        .map(|finding| finding.to_string())
        .collect();
    assert!(
        unapproved.is_empty(),
        "a wording line holds an error's own text:\n{}\n\
         Word the failure by the step that failed, log the error where the failure is reported, \
         and see .claude/rules/operator-text.md.",
        unapproved.join("\n")
    );
}

#[test]
fn operator_text_approved_list_matches_a_site_when_scanned() {
    let findings = scan_tree();
    for approved in APPROVED {
        assert!(
            !approved.reason.is_empty(),
            "{}: {} gives no reason",
            approved.path,
            approved.item
        );
        assert!(
            findings.iter().any(|finding| approves(approved, finding)),
            "APPROVED names {}: {}, which holds no finding: remove the entry",
            approved.path,
            approved.item
        );
    }
}

/// `item: what` for each finding in `source`.
fn findings(source: &str) -> Vec<String> {
    scan_source("snippet.rs", source)
        .into_iter()
        .map(|finding| format!("{}: {}", finding.item, finding.what))
        .collect()
}

#[test]
fn operator_text_flags_line_when_format_inlines_error() {
    assert_eq!(
        findings(r#"fn line(error: E) -> String { format!("x: {error}") }"#),
        ["line: `format!` interpolates `{error}`"]
    );
}

#[test]
fn operator_text_flags_line_when_format_passes_error() {
    assert_eq!(
        findings(r#"fn line(error: E) -> String { format!("x ({})", error) }"#),
        ["line: `format!` passes `error`"]
    );
}

#[test]
fn operator_text_flags_line_when_format_passes_error_by_reference() {
    assert_eq!(
        findings(r#"fn line(e: E) -> String { format!("x: {}", &e) }"#),
        ["line: `format!` passes `e`"]
    );
}

#[test]
fn operator_text_flags_line_when_format_names_error_argument() {
    assert_eq!(
        findings(r#"fn line(error: E) -> String { format!("x: {why}", why = error) }"#),
        ["line: `format!` passes `error`"]
    );
}

#[test]
fn operator_text_flags_line_when_write_inlines_err_debug() {
    assert_eq!(
        findings(
            r#"impl fmt::Display for Line {
                fn fmt(&self, f: &mut Formatter) -> fmt::Result { write!(f, "{err:?}") }
            }"#
        ),
        ["Line::fmt: `write!` interpolates `{err:?}`"]
    );
}

#[test]
fn operator_text_flags_line_when_error_to_string_called() {
    assert_eq!(
        findings("fn line(error: E) -> String { error.to_string() }"),
        ["line: `error.to_string()`"]
    );
}

#[test]
fn operator_text_flags_line_when_format_nested_in_closure_in_match_arm() {
    let source = r#"
        fn lines(result: Result<(), E>) -> Option<String> {
            match result {
                Ok(()) => None,
                Err(error) => Some(()).map(|()| format!("failed: {error:#}")),
            }
        }
    "#;
    assert_eq!(findings(source), ["lines: `format!` interpolates `{error:#}`"]);
}

#[test]
fn operator_text_passes_line_when_format_names_no_error() {
    assert!(
        findings(r#"fn line(label: &str) -> String { format!("{label} could not be reached") }"#)
            .is_empty()
    );
}

#[test]
fn operator_text_passes_line_when_error_goes_to_wording_function() {
    let source =
        r#"fn line(site: S, error: E) -> String { format!("x: {}", site_error(site, error)) }"#;
    assert!(findings(source).is_empty());
}

#[test]
fn operator_text_passes_line_when_braces_escaped() {
    assert!(findings(r#"fn line() -> String { format!("{{error}}") }"#).is_empty());
}

#[test]
fn operator_text_passes_line_when_error_method_is_not_a_conversion() {
    let source =
        "fn parts(error: E) -> (Kind, Option<&dyn Error>) { (error.kind(), error.source()) }";
    assert!(findings(source).is_empty());
}

#[test]
fn operator_text_flags_line_when_format_passes_error_field() {
    let source = r#"
        fn lines(&self, failure: F) -> [String; 2] {
            [format!("x: {}", self.error), format!("x: {}", &failure.source)]
        }
    "#;
    assert_eq!(
        findings(source),
        ["lines: `format!` passes `self.error`", "lines: `format!` passes `failure.source`"]
    );
}

#[test]
fn operator_text_flags_line_when_format_string_is_not_literal() {
    // Only the placeholder check needs a literal; the arguments after it are checked regardless.
    assert_eq!(
        findings(r#"fn line(error: E) -> String { format!(concat!("x: {}", "\n"), error) }"#),
        ["line: `format!` passes `error`"]
    );
}

#[test]
fn operator_text_flags_line_when_error_text_converted() {
    let source = r#"
        fn lines(&self, said: &str, error: E) {
            let a: String = said.to_owned();
            let b: String = said.into();
            let c = error.clone();
            let d = self.said.to_owned();
            let e = String::from(said);
            text.push_str(said);
            text.push_str(&self.error);
        }
    "#;
    assert_eq!(
        findings(source),
        [
            "lines: `said.to_owned()`",
            "lines: `said.into()`",
            "lines: `error.clone()`",
            "lines: `self.said.to_owned()`",
            "lines: `String::from(said)`",
            "lines: `push_str(said)`",
            "lines: `push_str(self.error)`",
        ]
    );
}

#[test]
fn operator_text_passes_line_when_no_error_text_converted() {
    // A call, or a field not named like an error, is not an error's text.
    let source = r#"
        fn lines(&self, label: &str, error: E) {
            let a = format!("x: {}", error.kind());
            let b = format!("x: {}", self.label);
            let c = label.to_owned();
            let d = String::from(label);
            text.push_str(label);
        }
    "#;
    assert!(findings(source).is_empty());
}

#[test]
fn operator_text_skips_item_when_cfg_test() {
    let source = r#"
        #[cfg(test)]
        mod tests {
            fn line(error: E) -> String { format!("x: {error}") }
        }
    "#;
    assert!(findings(source).is_empty());
}
