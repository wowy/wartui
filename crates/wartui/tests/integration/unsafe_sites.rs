//! `unsafe_code` is `deny`, not `forbid`, so an approved site can `#[allow]` it (AGENTS.md, the
//! `clippy::all` bullet). The compiler then lets any new allow through without a word, so these
//! tests hold the line: they fail on an `unsafe_code` attribute or an `unsafe` token outside
//! [`APPROVED`], on an allow without a `reason`, and on a manifest or cargo config that relaxes
//! the lint. Adding a site is the user's decision, made in review, and the PR that adds it updates
//! [`APPROVED`] and the AGENTS.md bullet together.

use std::collections::BTreeSet;
use std::path::Path;
use std::str::FromStr;
use std::sync::OnceLock;

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use syn::{Attribute, ImplItem, Item, TraitItem, Type};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const AGENTS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../AGENTS.md"));

/// An approved site: the file, the item the walk names, the `unsafe` tokens inside it, and the
/// name AGENTS.md's `unsafe_code` bullet gives it.
struct Approved {
    path: &'static str,
    item: &'static str,
    unsafe_count: usize,
    doc: &'static str,
}

const fn site(
    path: &'static str,
    item: &'static str,
    unsafe_count: usize,
    doc: &'static str,
) -> Approved {
    Approved { path, item, unsafe_count, doc }
}

const APPROVED: &[Approved] = &[
    site("crates/wartui-desktop/src/health.rs", "mailbox_call", 1, "mailbox_call"),
    site("crates/wartui-desktop/src/clock.rs", "kernel_clock", 1, "kernel_clock"),
    site(
        "crates/wartui-desktop/src/serial.rs",
        "tty::update_status_flags",
        2,
        "update_status_flags",
    ),
    site("crates/wartui-usb/src/fd.rs", "adopt_vetted", 1, "adopt_vetted"),
    site("firmware/common/src/health.rs", "vdd_mv", 2, "health::vdd_mv"),
    site("firmware/common/src/health.rs", "die_temp_c", 2, "health::die_temp_c"),
    site("firmware/c6-loader/src/flash.rs", "Nor::erase", 1, "Nor::erase"),
    site("firmware/c6-loader/src/flash.rs", "Nor::write", 1, "Nor::write"),
    site("firmware/node/src/silence.rs", "receive_only", 2, "silence::receive_only"),
    site("firmware/node/src/silence.rs", "holds", 1, "silence::holds"),
    site("firmware/node/src/silence.rs", "radio_off", 2, "silence::radio_off"),
    site("firmware/node/src/silence.rs", "__wrap_hal_mac_set_addr", 3, "__wrap_hal_mac_set_addr"),
    site(
        "firmware/node/src/silence.rs",
        "__wrap_hal_mac_rx_set_policy",
        4,
        "__wrap_hal_mac_rx_set_policy",
    ),
    site("firmware/node/src/calibrate.rs", "recalibrate", 4, "calibrate::recalibrate"),
    site(
        "firmware/node/src/calibrate.rs",
        "__wrap_phy_set_rx_gain_cal_iq",
        4,
        "__wrap_phy_set_rx_gain_cal_iq",
    ),
    site("firmware/p4-bridge/src/cache.rs", "map", 1, "cache::map"),
    site(
        "firmware/p4-bridge/src/host_rx.rs",
        "impl DmaRxBuffer for Ring",
        1,
        "impl DmaRxBuffer for host_rx::Ring",
    ),
];

/// What the walk found across `crates/` and `firmware/`.
#[derive(Default)]
struct Scan {
    files: usize,
    /// `(path, item, unsafe tokens)` for every item an `unsafe_code` attribute sits on.
    sites: BTreeSet<(String, String, usize)>,
    /// `path: item` for every site with an `unsafe_code` attribute that gives no `reason`.
    unreasoned: Vec<String>,
    /// Files holding an `unsafe` or `unsafe_code` token that no site accounts for.
    unattributed: Vec<String>,
}

/// One file's share of the walk.
struct FileScan<'a> {
    path: &'a str,
    sites: Vec<(String, usize)>,
    unreasoned: Vec<String>,
    /// `unsafe_code` tokens inside the sites' attributes.
    lint_idents: usize,
}

fn scan() -> &'static Scan {
    static SCAN: OnceLock<Scan> = OnceLock::new();
    SCAN.get_or_init(|| {
        let mut scan = Scan::default();
        for top in ["crates", "firmware"] {
            walk(&Path::new(ROOT).join(top), top, &mut scan);
        }
        scan
    })
}

/// Scan every `.rs` file under `dir`, named `rel` from the root, skipping build output.
fn walk(dir: &Path, rel: &str, scan: &mut Scan) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .map(|entry| entry.unwrap_or_else(|e| panic!("{rel}: {e}")))
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = format!("{rel}/{name}");
        let file_type = entry.file_type().unwrap_or_else(|e| panic!("{rel}: {e}"));
        if file_type.is_dir() && name != "target" {
            walk(&entry.path(), &rel, scan);
        } else if file_type.is_file() && name.ends_with(".rs") {
            scan_file(&entry.path(), &rel, scan);
        }
    }
}

fn scan_file(path: &Path, rel: &str, scan: &mut Scan) {
    let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{rel}: {e}"));
    let file = syn::parse_file(&source).unwrap_or_else(|e| panic!("{rel}: {e}"));
    let mut out = FileScan { path: rel, sites: Vec::new(), unreasoned: Vec::new(), lint_idents: 0 };
    let nested = visit_items(&file.items, "", &mut out);
    let attributed = record(&mut out, "(file)".into(), &file.attrs, file.to_token_stream(), nested);

    // Counted from the raw tokens rather than the parse, so an attribute or block the walk does
    // not reach (on a statement, a static or a nested fn) still shows up here.
    let tokens = TokenStream::from_str(&source).unwrap_or_else(|e| panic!("{rel}: {e}"));
    if count_ident(tokens.clone(), "unsafe") != attributed
        || count_ident(tokens, "unsafe_code") != out.lint_idents
    {
        scan.unattributed.push(rel.to_owned());
    }
    scan.files += 1;
    scan.unreasoned.append(&mut out.unreasoned);
    scan.sites.extend(out.sites.into_iter().map(|(item, n)| (rel.to_owned(), item, n)));
}

/// Visit `items` under module `prefix`; returns the `unsafe` tokens the sites among them hold.
fn visit_items(items: &[Item], prefix: &str, out: &mut FileScan) -> usize {
    items.iter().map(|item| visit_item(item, prefix, out)).sum()
}

fn visit_item(item: &Item, prefix: &str, out: &mut FileScan) -> usize {
    let tokens = item.to_token_stream();
    match item {
        Item::Fn(f) => record(out, join(prefix, &f.sig.ident.to_string()), &f.attrs, tokens, 0),
        Item::Impl(imp) => {
            let ty = type_name(&imp.self_ty);
            let nested = imp
                .items
                .iter()
                .map(|it| match it {
                    ImplItem::Fn(f) => {
                        let name = join(prefix, &format!("{ty}::{}", f.sig.ident));
                        record(out, name, &f.attrs, f.to_token_stream(), 0)
                    }
                    _ => 0,
                })
                .sum();
            let name = match &imp.trait_ {
                Some((path, _)) => format!("impl {} for {ty}", last_segment(path)),
                None => format!("impl {ty}"),
            };
            record(out, join(prefix, &name), &imp.attrs, tokens, nested)
        }
        Item::Mod(m) => {
            let name = join(prefix, &m.ident.to_string());
            let nested = match &m.content {
                Some((_, items)) => visit_items(items, &name, out),
                None => 0,
            };
            record(out, name, &m.attrs, tokens, nested)
        }
        Item::Trait(t) => {
            let name = join(prefix, &t.ident.to_string());
            let nested = t
                .items
                .iter()
                .map(|it| match it {
                    TraitItem::Fn(f) => {
                        let method = join(&name, &f.sig.ident.to_string());
                        record(out, method, &f.attrs, f.to_token_stream(), 0)
                    }
                    _ => 0,
                })
                .sum();
            record(out, name, &t.attrs, tokens, nested)
        }
        _ => 0,
    }
}

/// Record `name` as a site when one of `attrs` names `unsafe_code`. Its count is the `unsafe`
/// tokens in `tokens` less the `nested` ones its own sites hold. Returns the `unsafe` tokens
/// attributed within it.
fn record(
    out: &mut FileScan,
    name: String,
    attrs: &[Attribute],
    tokens: TokenStream,
    nested: usize,
) -> usize {
    let lints: Vec<TokenStream> = attrs
        .iter()
        .map(ToTokens::to_token_stream)
        .filter(|attr| count_ident(attr.clone(), "unsafe_code") > 0)
        .collect();
    if lints.is_empty() {
        return nested;
    }
    out.lint_idents +=
        lints.iter().map(|attr| count_ident(attr.clone(), "unsafe_code")).sum::<usize>();
    if !lints.into_iter().all(has_reason) {
        out.unreasoned.push(format!("{}: {name}", out.path));
    }
    let total = count_ident(tokens, "unsafe");
    out.sites.push((name, total - nested));
    total
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() { name.to_owned() } else { format!("{prefix}::{name}") }
}

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Path(path) => last_segment(&path.path),
        other => other.to_token_stream().to_string(),
    }
}

fn last_segment(path: &syn::Path) -> String {
    path.segments.last().map(|segment| segment.ident.to_string()).unwrap_or_default()
}

/// Identifiers spelled `name` in `tokens`, inside groups too.
fn count_ident(tokens: TokenStream, name: &str) -> usize {
    tokens
        .into_iter()
        .map(|tree| match tree {
            TokenTree::Ident(ident) => usize::from(ident == name),
            TokenTree::Group(group) => count_ident(group.stream(), name),
            _ => 0,
        })
        .sum()
}

/// Whether `tokens` hold `reason =`, inside groups too.
fn has_reason(tokens: TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    trees.windows(2).any(|pair| {
        matches!(pair, [TokenTree::Ident(ident), TokenTree::Punct(punct)]
            if ident == "reason" && punct.as_char() == '=')
    }) || trees
        .iter()
        .any(|tree| matches!(tree, TokenTree::Group(group) if has_reason(group.stream())))
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(Path::new(ROOT).join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn manifest(rel: &str) -> toml::Table {
    read(rel).parse().unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The directories directly under `top`, as root-relative paths.
fn subdirs(top: &str) -> Vec<String> {
    let mut dirs: Vec<String> = std::fs::read_dir(Path::new(ROOT).join(top))
        .unwrap_or_else(|e| panic!("{top}: {e}"))
        .map(|entry| entry.unwrap_or_else(|e| panic!("{top}: {e}")))
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| format!("{top}/{}", entry.file_name().to_string_lossy()))
        .collect();
    dirs.sort();
    dirs
}

/// `table`'s value at `keys`, if every step is a table.
fn lookup<'a>(table: &'a toml::Table, keys: &[&str]) -> Option<&'a toml::Value> {
    let (last, path) = keys.split_last()?;
    path.iter().try_fold(table, |t, key| t.get(*key)?.as_table())?.get(*last)
}

/// Whether a lint's setting, `"deny"` or `{ level = "deny", … }`, is `deny` or `forbid`.
fn denies(value: Option<&toml::Value>) -> bool {
    let level = match value {
        Some(toml::Value::String(level)) => Some(level.as_str()),
        Some(toml::Value::Table(table)) => table.get("level").and_then(toml::Value::as_str),
        _ => None,
    };
    matches!(level, Some("deny" | "forbid"))
}

#[test]
fn unsafe_sites_match_approved_list_when_sources_scanned() {
    let scan = scan();
    // Guards against a walk that reads nothing passing as a clean tree.
    assert!(scan.files > 100, "the walk parsed only {} files", scan.files);

    let approved: BTreeSet<(String, String, usize)> = APPROVED
        .iter()
        .map(|site| (site.path.to_owned(), site.item.to_owned(), site.unsafe_count))
        .collect();
    let missing: Vec<_> = approved.difference(&scan.sites).collect();
    let unexpected: Vec<_> = scan.sites.difference(&approved).collect();
    assert!(
        missing.is_empty() && unexpected.is_empty() && scan.unattributed.is_empty(),
        "`unsafe` sites differ from the approved list (path, item, unsafe tokens)\n\
         missing: {missing:#?}\nunexpected: {unexpected:#?}\n\
         files with `unsafe` or `unsafe_code` outside a function, impl, trait or module: \
         {:#?}\n\
         A new site needs the user's approval in review, and then updates APPROVED here and \
         AGENTS.md's `unsafe_code` bullet together.",
        scan.unattributed
    );
}

#[test]
fn unsafe_code_lint_stays_denied_when_manifests_read() {
    let root = manifest("Cargo.toml");
    assert!(
        denies(lookup(&root, &["workspace", "lints", "rust", "unsafe_code"])),
        "Cargo.toml: [workspace.lints.rust] unsafe_code is not deny or forbid"
    );

    let crates: Vec<String> = subdirs("crates")
        .into_iter()
        .map(|dir| format!("{dir}/Cargo.toml"))
        .filter(|path| Path::new(ROOT).join(path).is_file())
        .collect();
    assert!(crates.len() >= 5, "found only {crates:?}");
    for path in &crates {
        let table = manifest(path);
        assert_eq!(
            lookup(&table, &["lints", "workspace"]).and_then(toml::Value::as_bool),
            Some(true),
            "{path}: [lints] workspace = true is missing"
        );
        assert!(
            lookup(&table, &["lints", "rust", "unsafe_code"]).is_none(),
            "{path}: sets unsafe_code itself"
        );
    }

    // Every firmware package, listed rather than named, so a new one has to opt in.
    let mut firmware = 0;
    for dir in subdirs("firmware") {
        let path = format!("{dir}/Cargo.toml");
        if !Path::new(ROOT).join(&path).is_file() {
            continue;
        }
        let table = manifest(&path);
        if table.contains_key("package") {
            firmware += 1;
            assert!(
                denies(lookup(&table, &["lints", "rust", "unsafe_code"])),
                "{path}: [lints.rust] unsafe_code is not deny or forbid"
            );
        }
    }
    assert!(firmware >= 4, "found only {firmware} firmware packages");

    let dirs = [vec![".".to_owned()], subdirs("crates"), subdirs("firmware")].concat();
    for dir in dirs {
        for name in ["config", "config.toml"] {
            let path = format!("{dir}/.cargo/{name}");
            if Path::new(ROOT).join(&path).is_file() {
                assert!(!read(&path).contains("unsafe_code"), "{path}: names unsafe_code");
            }
        }
    }
}

#[test]
fn unsafe_sites_named_in_agents_md_when_listed() {
    let bullet: String = AGENTS
        .lines()
        .skip_while(|line| !line.contains("**`clippy::all` is denied"))
        .enumerate()
        .take_while(|(i, line)| *i == 0 || !line.starts_with("- **"))
        .map(|(_, line)| format!("{line}\n"))
        .collect();
    assert!(!bullet.is_empty(), "AGENTS.md: the `clippy::all` bullet is missing");
    for site in APPROVED {
        assert!(
            bullet.contains(&format!("`{}`", site.doc)),
            "AGENTS.md's `unsafe_code` bullet does not name `{}` ({}, {})",
            site.doc,
            site.path,
            site.item
        );
    }
}

#[test]
fn unsafe_sites_give_reason_when_allowed() {
    assert!(
        scan().unreasoned.is_empty(),
        "`unsafe_code` attributes without `reason = \"...\"`: {:#?}",
        scan().unreasoned
    );
}
