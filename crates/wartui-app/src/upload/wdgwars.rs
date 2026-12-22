//! Uploading to the WDGWars leaderboard.
//!
//! It uses the v2 CSV queue: one POST hands over the gzipped CSV and gets a job id back, and that
//! is the upload. The POST returns once the bytes have landed, so a slow uplink in a car park
//! cannot run into a server-side request timeout while the leaderboard imports, and the queue
//! accepts the CSV gzipped, which is several times smaller over a phone's tether.
//!
//! wartui does not follow the import: the site usually takes longer to import than anyone waits
//! for it. The import shows on wdgwars.pl.
//!
//! The site's JSON upload is not used. It would re-express what the WiGLE export already
//! decides — recapture windows, which sighting submits, how identifiers are written — in a
//! second schema that could drift from the first. Its HMAC signature adds nothing over TLS
//! and the key already in the header.
//!
//! Redirects are not followed, because an API that redirects is not answering as the API, and
//! following one reads an HTML page as JSON.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::http::{
    SAY_EVERY, SiteError, agent, object, quote, reason, send_file, success_text, wdgwars_status,
};

/// The leaderboard.
pub const BASE: &str = "https://wdgwars.pl";

/// The largest CSV the queue accepts, counted before compression. The site counts a gzipped
/// file by its decompressed size and says 40 MB; the decimal reading is the smaller, so it is
/// the safe one.
pub const MAX_CSV: u64 = 40_000_000;

/// The leaderboard's CSV queue.
pub struct Client {
    base: String,
    key: String,
    agent: ureq::Agent,
    /// How often a submit says how far it is, at most.
    say_every: Duration,
}

impl Client {
    /// A client for the site at `base`.
    #[must_use]
    pub fn new(base: &str, key: String) -> Self {
        Self {
            base: base.trim_end_matches('/').to_owned(),
            key,
            agent: agent(),
            say_every: SAY_EVERY,
        }
    }

    /// Hand over the file at `path` as `filename` and return the job it was queued as. The file
    /// is streamed, never read whole.
    /// `sent` hears how many of its bytes are handed over so far ([`send_file`]).
    ///
    /// # Errors
    /// [`SiteError`] when the site did not queue it.
    pub fn submit(
        &self,
        path: &Path,
        filename: &str,
        sent: impl FnMut(u64),
    ) -> Result<u64, SiteError> {
        let url = self.upload_url();
        let request = self.agent.post(&url).header("X-API-Key", &self.key);
        let response = send_file(request, &url, (path, filename), self.say_every, sent)?;
        parse_submit(&answer(response)?)
    }

    /// Where an upload is sent.
    pub(super) fn upload_url(&self) -> String {
        format!("{}/api/v2/upload-csv", self.base)
    }
}

/// A response's body, or why its status means it has none worth reading
/// ([`wdgwars_status`]).
fn answer(response: ureq::http::Response<ureq::Body>) -> Result<String, SiteError> {
    success_text(&mut wdgwars_status(response)?)
}

/// The job a submit was queued as.
fn parse_submit(text: &str) -> Result<u64, SiteError> {
    let object = object(text)?;
    refused(&object, text)?;
    object
        .get("job_id")
        .and_then(Value::as_u64)
        .ok_or_else(|| SiteError::Unnamed { quoted: quote(text) })
}

/// Refuse an answer that says `"ok": false`, with its reason.
fn refused(object: &Map<String, Value>, text: &str) -> Result<(), SiteError> {
    if object.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(SiteError::Refused { reason: reason(object).unwrap_or_else(|| quote(text)) });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Client, parse_submit};
    use crate::upload::SiteError;
    use crate::upload::testing::{header_values, serve_once, serve_once_with, wire_text};

    /// `bytes` in a file, as a part is built.
    fn file(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
        file
    }

    #[test]
    fn upload_parser_reads_job_id_when_submit_returns_accepted() {
        let id = parse_submit(r#"{"ok":true,"job_id":42,"poll_url":"/api/v2/upload-job/42"}"#);
        assert_eq!(id.unwrap(), 42);
    }

    #[test]
    fn upload_parser_reports_refusal_when_answer_says_not_ok() {
        let answer = parse_submit(r#"{"ok":false,"error":"quota"}"#);
        assert_eq!(answer, Err(SiteError::Refused { reason: "quota".to_owned() }));
        let answer = parse_submit(r#"{"ok":true}"#);
        assert_eq!(answer, Err(SiteError::Unnamed { quoted: r#"{"ok":true}"#.to_owned() }));
        let answer = parse_submit("<html>");
        assert_eq!(answer, Err(SiteError::NotJson { quoted: "<html>".to_owned() }));
    }

    #[test]
    fn upload_client_sends_api_key_and_multipart_file_when_submitting() {
        let (base, server) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
        let client = Client::new(&base, "secret".to_owned());
        let job = client
            .submit(file(b"gzipped bytes").path(), "wartui-2026-09-30-19-02-11.csv.gz", |_| {})
            .unwrap();
        assert_eq!(job, 42);

        let request = String::from_utf8_lossy(&server.join().unwrap()).into_owned();
        assert!(request.starts_with("POST /api/v2/upload-csv "), "{request}");
        assert!(request.to_ascii_lowercase().contains("x-api-key: secret\r\n"), "{request}");
        assert!(request.contains("name=\"file\""), "{request}");
        assert!(request.contains("filename=\"wartui-2026-09-30-19-02-11.csv.gz\""), "{request}");
        assert!(request.contains("application/gzip"), "{request}");
        assert!(request.contains("gzipped bytes"), "{request}");
    }

    #[test]
    fn upload_client_sends_file_whole_with_its_length_when_submitting() {
        let (base, server) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
        Client::new(&base, "secret".to_owned())
            .submit(file(b"gzipped bytes").path(), "x.csv.gz", |_| {})
            .unwrap();
        let request = wire_text(&server.join().unwrap());
        // Every header and byte the site is sent.
        let expected = format!(
            "POST /api/v2/upload-csv HTTP/1.1\r\n\
             accept-encoding: gzip\r\n\
             user-agent: {}\r\n\
             accept: */*\r\n\
             host: HOST\r\n\
             x-api-key: secret\r\n\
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
    fn upload_client_counts_file_up_to_its_size_when_submitting() {
        let bytes = vec![7; 1_000_000];
        let (base, server) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
        let mut client = Client::new(&base, "secret".to_owned());
        client.say_every = Duration::ZERO;
        let mut said = Vec::new();
        client.submit(file(&bytes).path(), "x.csv.gz", |sent| said.push(sent)).unwrap();
        server.join().unwrap();
        assert!(said.len() > 2 && said.is_sorted_by(|a, b| a < b), "{said:?}");
        // The file's bytes alone, none of the form's.
        assert_eq!(said.last(), Some(&1_000_000));
    }

    #[test]
    fn upload_client_sends_user_agent_when_submitting() {
        let (base, server) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
        let client = Client::new(&base, "secret".to_owned());
        assert_eq!(client.submit(file(b"gzipped bytes").path(), "x.csv.gz", |_| {}).unwrap(), 42);

        let request = String::from_utf8_lossy(&server.join().unwrap()).into_owned();
        let expected = [concat!("wartui/", env!("CARGO_PKG_VERSION"))];
        assert_eq!(header_values(&request, "user-agent"), expected, "{request}");
    }

    #[test]
    fn upload_client_reports_key_rejected_when_server_returns_401() {
        let (base, server) = serve_once("401 Unauthorized", r#"{"ok":false,"error":"bad key"}"#);
        let client = Client::new(&base, "wrong".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::CredentialsRejected { reason: Some("bad key".to_owned()) });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_quotes_answer_when_server_returns_unexpected_status() {
        let (base, server) = serve_once("500 Internal Server Error", "it broke");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Status { code: 500, said: Some("it broke".to_owned()) });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_redirect_when_submit_redirects() {
        let (base, server) = serve_once_with("302 Found", "Location: /elsewhere\r\n", b"");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Redirected { location: Some("/elsewhere".to_owned()) });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_redirect_to_nowhere_when_location_missing() {
        let (base, server) = serve_once_with("302 Found", "", b"");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Redirected { location: None });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_bare_status_when_error_body_is_empty() {
        let (base, server) = serve_once("502 Bad Gateway", "  ");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::Status { code: 502, said: None });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_login_required_when_submit_redirects_to_login() {
        let (base, server) = serve_once_with("302 Found", "Location: /login/\r\n", b"");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::LoginRequired { location: "/login/".to_owned() });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_includes_site_reason_when_submit_returns_401() {
        let (base, server) =
            serve_once("401 Unauthorized", r#"{"ok":false,"error":"key revoked"}"#);
        let client = Client::new(&base, "wrong".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(
            error,
            SiteError::CredentialsRejected { reason: Some("key revoked".to_owned()) }
        );
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_key_rejected_when_server_returns_403() {
        let (base, server) = serve_once("403 Forbidden", r#"{"ok":false,"message":"no scope"}"#);
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::CredentialsRejected { reason: Some("no scope".to_owned()) });
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_status_when_error_body_is_not_utf8() {
        let (base, server) = serve_once_with("413 Payload Too Large", "", b"\xff\xfe too big");
        let client = Client::new(&base, "secret".to_owned());
        let error = client.submit(file(b"bytes").path(), "x.csv.gz", |_| {}).unwrap_err();
        assert_eq!(error, SiteError::TooLarge);
        server.join().unwrap();
    }

    #[test]
    fn upload_client_reports_unsent_when_nothing_listens() {
        // Bound then dropped, so the port refuses the connection.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = Client::new(&base, "secret".to_owned()).submit(
            file(b"bytes").path(),
            "x.csv.gz",
            |_| {},
        );
        let Err(SiteError::Unsent { url, .. }) = error else { panic!("{error:?}") };
        assert_eq!(url, format!("{base}/api/v2/upload-csv"));
    }
}
