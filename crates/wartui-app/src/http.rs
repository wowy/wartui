//! What the site clients share, the uploads' and the territories': the agent, the reading of an
//! answer, WDGWars' statuses, and [`SiteError`], what a site's API did other than what was asked.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};
use ureq::unversioned::multipart::Part;

/// How long to wait for a response's headers, and then for its body.
const RECV_TIMEOUT: Duration = Duration::from_secs(60);

/// How much of an unexpected answer to quote back.
const QUOTE_CHARS: usize = 200;

/// The MIME type of the file an upload carries.
const GZIP: &str = "application/gzip";

/// The file at `path` as an upload's part, sent as `filename`. Its length is read from the file,
/// so the request carries it and the body streams from disk.
pub(crate) fn file_part<'a>(path: &Path, filename: &str) -> std::io::Result<Part<'a>> {
    let part = Part::file(path)?.file_name(filename);
    Ok(part.mime_str(GZIP).expect("a valid MIME type"))
}

/// What a site's API did other than queue the upload or answer the poll. Site-neutral: the front
/// end knows which site it asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SiteError {
    /// The upload's request failed in transport, with the transport's reason. When it was the
    /// answer that was lost, the site may still have taken the file.
    #[error("sending to {url}: {error}")]
    Unsent { url: String, error: String },
    /// A poll's request failed in transport, with the transport's reason.
    #[error("reaching {url}: {error}")]
    Unreached { url: String, error: String },
    /// WDGWars redirected to its login page: the endpoint wants a logged-in session.
    #[error("redirected to the login page at {location}")]
    LoginRequired { location: String },
    /// The site redirected elsewhere, to the `Location` it named, if it named one.
    #[error("redirected to {location:?}")]
    Redirected { location: Option<String> },
    /// The site refused the credentials (WDGWars' 401 or 403, WiGLE's 401), with its reason.
    #[error("credentials rejected")]
    CredentialsRejected { reason: Option<String> },
    /// WDGWars' 413.
    #[error("too large")]
    TooLarge,
    /// WiGLE's 429, with its reason.
    #[error("too many uploads")]
    TooManyUploads { reason: Option<String> },
    /// Any other status, with what the site said.
    #[error("status {code}")]
    Status { code: u16, said: Option<String> },
    /// A 2xx body that could not be read, with the transport's reason.
    #[error("reading the answer: {error}")]
    Unread { error: String },
    /// A 2xx body that is not UTF-8.
    #[error("the answer is not UTF-8")]
    NotText,
    /// An answer that is not a JSON object, quoted.
    #[error("not a JSON object: {quoted}")]
    NotJson { quoted: String },
    /// The answer says `"ok": false` or `"success": false`, with its reason.
    #[error("refused: {reason}")]
    Refused { reason: String },
    /// The upload was accepted, naming no job or transaction. The answer, quoted.
    #[error("accepted, naming nothing: {quoted}")]
    Unnamed { quoted: String },
    /// A job status this build does not know. The answer, quoted.
    #[error("unknown job status: {quoted}")]
    UnknownState { quoted: String },
}

/// An agent for a site's API. Every request names wartui and its version. Statuses are mapped by
/// each client rather than by `ureq`, so a refusal is reported in the site's own terms, and
/// redirects reach the client rather than being followed. Sending the body has no deadline: a
/// large file over a slow tether takes as long as it takes. A front end fetches its map's own
/// requests with it too, so they name wartui as these do.
#[must_use]
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(crate::USER_AGENT)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(RECV_TIMEOUT))
        .timeout_recv_body(Some(RECV_TIMEOUT))
        .build()
        .into()
}

/// Where a redirect points, if it names a place.
pub(crate) fn location(response: &ureq::http::Response<ureq::Body>) -> Option<String> {
    let location = response.headers().get(ureq::http::header::LOCATION)?;
    Some(String::from_utf8_lossy(location.as_bytes()).into_owned())
}

/// A response's body, read up to a limit, as the status asked for it: a 2xx body whole, or a
/// refusal's as text to quote, empty when it cannot be read.
pub(crate) enum Body {
    Success(Result<String, SiteError>),
    Refusal(String),
}

/// `response`'s body, as [`Body`] says. Not for a redirect, whose body is the page being
/// redirected from, not an answer.
pub(crate) fn body(response: &mut ureq::http::Response<ureq::Body>) -> Body {
    if response.status().is_success() {
        return Body::Success(success_text(response));
    }
    Body::Refusal(refusal_text(response))
}

/// The most of a body read whole.
const MAX_READ: u64 = 1024 * 1024;

/// A 2xx body, read whole up to a limit, as text.
pub(crate) fn success_text(
    response: &mut ureq::http::Response<ureq::Body>,
) -> Result<String, SiteError> {
    response
        .body_mut()
        .with_config()
        .limit(MAX_READ)
        .read_to_vec()
        .map_err(|error| SiteError::Unread { error: error.to_string() })
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| SiteError::NotText))
}

/// A refusal's body as text to quote, empty when it cannot be read.
fn refusal_text(response: &mut ureq::http::Response<ureq::Body>) -> String {
    let body = response.body_mut().with_config().limit(MAX_READ).read_to_vec();
    body.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// A WDGWars response with a 2xx status, its body unread, or why its status means it has no
/// answer: a redirect to the login page is [`SiteError::LoginRequired`], another redirect
/// [`SiteError::Redirected`], a 401 or 403 [`SiteError::CredentialsRejected`], a 413
/// [`SiteError::TooLarge`], and any other [`SiteError::Status`]. A refusal's body is read only to
/// quote, so one that cannot be read or is not UTF-8 still gives the status's error. A redirect's
/// body is not read: it is the page being redirected from, not an answer.
pub(crate) fn wdgwars_status(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<ureq::http::Response<ureq::Body>, SiteError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    if status.is_redirection() {
        let location = location(&response);
        if let Some(login) = location.as_ref().filter(|at| at.contains("/login")) {
            return Err(SiteError::LoginRequired { location: login.clone() });
        }
        return Err(SiteError::Redirected { location });
    }
    let text = refusal_text(&mut response);
    Err(match status.as_u16() {
        401 | 403 => SiteError::CredentialsRejected { reason: site_reason(&text) },
        413 => SiteError::TooLarge,
        // The body as it came, when there is one.
        code => {
            SiteError::Status { code, said: Some(quote(&text)).filter(|said| !said.is_empty()) }
        }
    })
}

/// The site's reason in a refusal's body: its `error` or `message`, or the quoted text.
pub(crate) fn site_reason(text: &str) -> Option<String> {
    let reason = match serde_json::from_str(text) {
        Ok(Value::Object(object)) => reason(&object),
        _ => None,
    };
    reason.or_else(|| Some(quote(text)).filter(|text| !text.is_empty()))
}

/// At most [`QUOTE_CHARS`] of `text`, trimmed.
pub(crate) fn quote(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(QUOTE_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// `text` as a JSON object.
pub(crate) fn object(text: &str) -> Result<Map<String, Value>, SiteError> {
    match serde_json::from_str(text) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(SiteError::NotJson { quoted: quote(text) }),
    }
}

/// The site's explanation, under `error` or `message`.
pub(crate) fn reason(object: &Map<String, Value>) -> Option<String> {
    ["error", "message"].iter().find_map(|key| object.get(*key)?.as_str().map(str::to_owned))
}
