//! Uploading to WiGLE.
//!
//! One multipart POST to `/api/v2/file/upload` hands over the file, and the answer names the
//! transaction it was queued as. It is the endpoint WiGLE's own Android app uses
//! (`UrlConfig.FILE_POST_URL` in wiglenet/wigle-wifi-wardriving). WiGLE's spec also lists
//! `/api/v3/upload`, but the server answers 404 there. The file is a gzipped CSV, as WDGWars
//! takes, under the same name: WiGLE gunzips a `.gz` name before reading it.
//!
//! The `donate` field, which offers the upload for commercial use, is not sent, so uploads are
//! not donated.
//!
//! WiGLE authenticates an upload with HTTP Basic: the account's API Name is the username and
//! its API Token the password. `ureq` has no helper for it, so the header is built here.
//!
//! Nothing is polled. The upload's answer is the last word wartui reads: the API names no
//! states for a transaction's import, so there is nothing to tell the operator but where to
//! look. The upload is recorded `queued` as soon as WiGLE names the transaction.
//!
//! WiGLE places a network from every observation it is sent, rather than scoring one per
//! cooldown as WDGWars does. So every positioned sighting is a row of its own: a fold would only
//! discard observations.
//!
//! WiGLE's size limit is on the file sent, so it counts the gzipped body, not the CSV inside it.
//!
//! Statuses are mapped here and redirects are not followed, as for WDGWars, so a refusal is
//! reported in WiGLE's own terms and an HTML page is never read as the API's answer.

use std::path::Path;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::http::{
    Body, SAY_EVERY, SiteError, agent, body, location, object, quote, reason, send_file,
    site_reason,
};

/// WiGLE's API.
pub const BASE: &str = "https://api.wigle.net";

/// The largest file WiGLE takes, counted on the file as sent: the gzipped body.
pub const MAX_FILE: u64 = 180 * 1024 * 1024;

/// An upload WiGLE queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    /// WiGLE's name for it.
    pub trans_id: String,
    /// What WiGLE warned of, when it warned.
    pub warning: Option<String>,
}

/// WiGLE's upload endpoint.
pub struct Client {
    base: String,
    /// `Basic` and the name and token, encoded.
    authorization: String,
    agent: ureq::Agent,
    /// How often a submit says how far it is, at most.
    say_every: Duration,
}

impl Client {
    /// A client for WiGLE at `base`, signing in as `name` with `token`.
    #[must_use]
    pub fn new(base: &str, name: &str, token: &str) -> Self {
        let authorization = format!("Basic {}", STANDARD.encode(format!("{name}:{token}")));
        Self {
            base: base.trim_end_matches('/').to_owned(),
            authorization,
            agent: agent(),
            say_every: SAY_EVERY,
        }
    }

    /// Hand over the file at `path` as `filename` and return the transaction it was queued as.
    /// The file is streamed, never read whole. `sent` hears how many of its bytes are handed over
    /// so far ([`send_file`]).
    ///
    /// # Errors
    /// [`SiteError`] when WiGLE did not queue it.
    pub fn submit(
        &self,
        path: &Path,
        filename: &str,
        sent: impl FnMut(u64),
    ) -> Result<Queued, SiteError> {
        let url = self.upload_url();
        let request = self.agent.post(&url).header("Authorization", &self.authorization);
        let response = send_file(request, &url, (path, filename), self.say_every, sent)?;
        answer(response)
    }

    /// Where an upload is sent.
    pub(super) fn upload_url(&self) -> String {
        format!("{}/api/v2/file/upload", self.base)
    }
}

/// The transaction a response names, or why it names none. A refusal's body is read only to
/// quote, so one that cannot be read still gives the status's error. A redirect's body is not
/// read.
fn answer(mut response: ureq::http::Response<ureq::Body>) -> Result<Queued, SiteError> {
    let status = response.status();
    if status.is_redirection() {
        return Err(SiteError::Redirected { location: location(&response) });
    }
    let text = match body(&mut response) {
        Body::Success(text) => return parse_upload(&text?),
        Body::Refusal(text) => text,
    };
    let reason = site_reason(&text);
    Err(match status.as_u16() {
        401 => SiteError::CredentialsRejected { reason },
        429 => SiteError::TooManyUploads { reason },
        code => SiteError::Status { code, said: reason },
    })
}

/// The transaction an accepted upload's answer names.
fn parse_upload(text: &str) -> Result<Queued, SiteError> {
    let object = object(text)?;
    if object.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(SiteError::Refused { reason: reason(&object).unwrap_or_else(|| quote(text)) });
    }
    let trans_id = object
        .get("results")
        .and_then(|results| results.get("transids"))
        .and_then(|ids| ids.get(0))
        .and_then(|id| id.get("transId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| SiteError::Unnamed { quoted: quote(text) })?;
    let warning = object
        .get("warning")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|warning| !warning.is_empty())
        .map(str::to_owned);
    Ok(Queued { trans_id: trans_id.to_owned(), warning })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Client, Queued};
    use crate::upload::SiteError;
    use crate::upload::testing::{header_values, serve_once, serve_once_with, wire_text};

    /// `bytes` in a file, as a part is built.
    fn file(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
        file
    }

    /// An answer accepting the upload as `20261122-00017`, warning `warning`.
    fn accepted(warning: &str) -> String {
        format!(
            r#"{{"success":true,"warning":{warning},"results":{{"timeTaken":"1 s","filesize":655,
                "filename":"wartui.csv.gz","transids":[{{"file":"wartui.csv.gz","size":655,
                "transId":"20261122-00017"}}]}},"observer":"example"}}"#
        )
    }

    fn client(base: &str) -> Client {
        Client::new(base, "AIDexamplename", "exampletoken789")
    }

    #[test]
    fn wigle_client_sends_basic_auth_and_multipart_file_when_submitting() {
        let (base, server) = serve_once("200 OK", &accepted("null"));
        client(&base)
            .submit(file(b"gzipped bytes").path(), "wartui-2026-09-30-19-02-11.csv.gz", |_| {})
            .unwrap();

        let request = String::from_utf8_lossy(&server.join().unwrap()).into_owned();
        assert!(request.starts_with("POST /api/v2/file/upload "), "{request}");
        // The base64 of `AIDexamplename:exampletoken789`. Header names are case-insensitive.
        let auth = request.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization").then(|| value.trim())
        });
        assert_eq!(auth, Some("Basic QUlEZXhhbXBsZW5hbWU6ZXhhbXBsZXRva2VuNzg5"), "{request}");
        assert!(request.contains("name=\"file\""), "{request}");
        assert!(request.contains("filename=\"wartui-2026-09-30-19-02-11.csv.gz\""), "{request}");
        assert!(request.contains("gzipped bytes"), "{request}");
        assert!(!request.to_ascii_lowercase().contains("x-api-key"), "{request}");
        // Uploads are not donated for commercial use.
        assert!(!request.contains("name=\"donate\""), "{request}");
    }

    #[test]
    fn wigle_client_sends_file_whole_with_its_length_when_submitting() {
        let (base, server) = serve_once("200 OK", &accepted("null"));
        client(&base).submit(file(b"gzipped bytes").path(), "x.csv.gz", |_| {}).unwrap();
        let request = wire_text(&server.join().unwrap());
        // Every header and byte the site is sent.
        let expected = format!(
            "POST /api/v2/file/upload HTTP/1.1\r\n\
             accept-encoding: gzip\r\n\
             user-agent: {}\r\n\
             accept: */*\r\n\
             host: HOST\r\n\
             authorization: Basic QUlEZXhhbXBsZW5hbWU6ZXhhbXBsZXRva2VuNzg5\r\n\
             content-length: 225\r\n\
             content-type: multipart/form-data; boundary=BOUNDARY\r\n\r\n\
             --BOUNDARY\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"x.csv.gz\"\r\n\
             Content-Type: application/gzip\r\n\r\n\
             gzipped bytes\r\n\
             --BOUNDARY--\r\n",
            crate::USER_AGENT
        );
        assert_eq!(request, expected);
    }

    #[test]
    fn wigle_client_counts_file_up_to_its_size_when_submitting() {
        let bytes = vec![7; 1_000_000];
        let (base, server) = serve_once("200 OK", &accepted("null"));
        let mut client = client(&base);
        client.say_every = Duration::ZERO;
        let mut said = Vec::new();
        client.submit(file(&bytes).path(), "x.csv.gz", |sent| said.push(sent)).unwrap();
        server.join().unwrap();
        assert!(said.len() > 2 && said.is_sorted_by(|a, b| a < b), "{said:?}");
        // The file's bytes alone, none of the form's.
        assert_eq!(said.last(), Some(&1_000_000));
    }

    #[test]
    fn wigle_client_sends_user_agent_when_submitting() {
        let (base, server) = serve_once("200 OK", &accepted("null"));
        client(&base).submit(file(b"gzipped bytes").path(), "x.csv.gz", |_| {}).unwrap();

        let request = String::from_utf8_lossy(&server.join().unwrap()).into_owned();
        let expected = [concat!("wartui/", env!("CARGO_PKG_VERSION"))];
        assert_eq!(header_values(&request, "user-agent"), expected, "{request}");
    }

    #[test]
    fn wigle_client_returns_transaction_when_upload_accepted() {
        let (base, server) = serve_once("200 OK", &accepted(r#""  ""#));
        let queued = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap();
        // An empty warning is no warning.
        assert_eq!(queued, Queued { trans_id: "20261122-00017".to_owned(), warning: None });
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_returns_warning_when_upload_accepted_with_one() {
        let (base, server) = serve_once("200 OK", &accepted(r#""duplicate file""#));
        let queued = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap();
        assert_eq!(queued.warning.as_deref(), Some("duplicate file"));
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_no_transaction_when_accepted_answer_names_none() {
        let answer = r#"{"success":true,"results":{"transids":[]}}"#;
        let (base, server) = serve_once("200 OK", answer);
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Unnamed { quoted: answer.to_owned() });
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_refusal_when_answer_says_no_success() {
        let (base, server) =
            serve_once("200 OK", r#"{"success":false,"message":"file too small"}"#);
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Refused { reason: "file too small".to_owned() });
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_not_text_when_accepted_answer_is_not_utf8() {
        let (base, server) = serve_once_with("200 OK", "", b"\xff\xfe");
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::NotText);
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_credentials_rejected_when_server_returns_401() {
        let (base, server) = serve_once("401 Unauthorized", "");
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::CredentialsRejected { reason: None });
        server.join().unwrap();

        let (base, server) =
            serve_once("401 Unauthorized", r#"{"success":false,"message":"bad token"}"#);
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::CredentialsRejected { reason: Some("bad token".to_owned()) });
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_daily_limit_when_server_returns_429() {
        let (base, server) = serve_once(
            "429 Too Many Requests",
            r#"{"success":false,"message":"Too many uploads today"}"#,
        );
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(
            error,
            SiteError::TooManyUploads { reason: Some("Too many uploads today".to_owned()) }
        );
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_status_when_server_returns_404() {
        // What WiGLE answers for a path it does not route.
        let (base, server) =
            serve_once("404 Not Found", r#"{"code":404,"message":"HTTP 404 Not Found"}"#);
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(
            error,
            SiteError::Status { code: 404, said: Some("HTTP 404 Not Found".to_owned()) }
        );
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_reports_redirect_when_submit_redirects() {
        let (base, server) = serve_once_with("302 Found", "Location: /elsewhere\r\n", b"");
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Redirected { location: Some("/elsewhere".to_owned()) });
        // `serve_once` panics, failing the join, if the redirect was followed.
        server.join().unwrap();
    }

    #[test]
    fn wigle_client_quotes_answer_when_server_returns_unexpected_status() {
        let (base, server) =
            serve_once("400 Bad Request", r#"{"success":false,"message":"filename required"}"#);
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(
            error,
            SiteError::Status { code: 400, said: Some("filename required".to_owned()) }
        );
        server.join().unwrap();

        let (base, server) = serve_once("500 Internal Server Error", "it broke");
        let error = client(&base).submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Status { code: 500, said: Some("it broke".to_owned()) });
        server.join().unwrap();
    }
}
