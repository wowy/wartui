//! The street tiles' host: OpenFreeMap, through the app's agent, whose User-Agent names wartui as
//! OpenFreeMap asks.
//!
//! **The tiles' address comes from the TileJSON**, `{base}/planet`, whose `tiles` template names a
//! versioned set. It is kept for [`TILEJSON_AGE`], so a new set is taken up within a day, and an
//! old template stays in use while a newer one cannot be fetched: a failed refresh is not tried
//! again for `FAILED_HOLD`, so the tiles meanwhile cost one request each, not two. A keep's
//! requests run at once (`crate::keep`), so a fetch of the TileJSON holds the template's lock, and
//! the tiles that wait on it take its answer rather than each asking.
//!
//! **Each request that reaches the network logs one line**, `map request: tile from
//! tiles.openfreemap.org`, its kind and its host, as the phone's `MapRequestLog` does. A tile's
//! path is its z/x/y, which says where the operator was, so no path, box or query reaches a log at
//! any level: a failure is logged by its kind and host and a [`Why`] this module words, never the
//! HTTP client's own text, and `ureq`'s own lines, which carry the path, are capped at `info` in
//! every log file (`wartui_desktop::log`).
//!
//! **Gzip either way.** The agent asks for gzip and inflates a body sent with `Content-Encoding:
//! gzip`; a body that is itself a gzip stream is inflated by the decoder
//! (`super::mvt::inflate`). A redirect is not followed, as for every request the agent sends.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use wartui_app::territory::FAILED_HOLD;

use super::tile::TileId;

/// OpenFreeMap, where the street tiles come from.
pub const OPENFREEMAP: &str = "https://tiles.openfreemap.org";

/// The TileJSON's path under the base.
const TILEJSON: &str = "/planet";

/// How long a TileJSON's template is used before it is asked for again.
pub const TILEJSON_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The most bytes one answer may hold.
const MAX_BODY: u64 = 8 * 1024 * 1024;

/// What a request asks for, as its log line names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The TileJSON.
    Metadata,
    /// A tile.
    Tile,
}

impl std::fmt::Display for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Metadata => "metadata",
            Self::Tile => "tile",
        })
    }
}

/// Why a fetch drew nothing new, in this module's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The request reached no host: no network, or the host is down.
    Unreached,
    /// The host took too long to answer.
    TimedOut,
    /// The host answered another status.
    Status(u16),
    /// The answer's body could not be read whole.
    Unread,
    /// The TileJSON names no tile template.
    NotTileJson,
    /// The tile does not decode.
    NotATile,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreached => f.write_str("not reached"),
            Self::TimedOut => f.write_str("timed out"),
            Self::Status(code) => write!(f, "status {code}"),
            Self::Unread => f.write_str("answer unread"),
            Self::NotTileJson => f.write_str("no tile template in the answer"),
            Self::NotATile => f.write_str("the tile does not decode"),
        }
    }
}

/// A failed request: its kind, its host and why. It names no path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What it asked for.
    pub request: Request,
    /// The host it asked.
    pub host: String,
    /// Why it failed.
    pub why: Why,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} from {}: {}", self.request, self.host, self.why)
    }
}

/// The tiles' host. No `Debug`: its template is no secret, but a request built from it says where.
pub struct Client {
    base: String,
    agent: ureq::Agent,
    /// The TileJSON's template, and when to ask for it again.
    template: Mutex<Option<(String, Instant)>>,
}

impl Client {
    /// A client for the host at `base`, such as [`OPENFREEMAP`].
    #[must_use]
    pub fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_owned(),
            agent: wartui_app::agent(),
            template: Mutex::new(None),
        }
    }

    /// The bytes of `tile`, as the agent read them: inflated from `Content-Encoding: gzip`, else
    /// as sent, and the host that sent them. A 204 is an empty tile. Blocking.
    ///
    /// # Errors
    /// A [`Failure`] of the TileJSON or of the tile.
    pub fn tile(&self, tile: TileId) -> Result<(Vec<u8>, String), Failure> {
        self.tile_at(tile, Instant::now())
    }

    /// [`Self::tile`] as of `now`, which decides when the TileJSON is asked for again.
    ///
    /// # Errors
    /// A [`Failure`] of the TileJSON or of the tile.
    pub fn tile_at(&self, tile: TileId, now: Instant) -> Result<(Vec<u8>, String), Failure> {
        let template = self.template(now)?;
        let url = template
            .replace("{z}", &tile.z.to_string())
            .replace("{x}", &tile.x.to_string())
            .replace("{y}", &tile.y.to_string());
        let bytes = self.get(Request::Tile, &url)?;
        Ok((bytes, host(&url).to_owned()))
    }

    /// The tile template as of `now`, as kept or fetched now. The lock is held across a fetch, so
    /// tiles asked for at once wait for one TileJSON rather than each asking for it.
    fn template(&self, now: Instant) -> Result<String, Failure> {
        let mut held = self.template.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((template, again)) = held.as_ref()
            && now < *again
        {
            return Ok(template.clone());
        }
        let kept = held.take();
        let url = format!("{}{TILEJSON}", self.base);
        let fetched = self.get(Request::Metadata, &url).and_then(|body| {
            template_of(&body).ok_or_else(|| Failure {
                request: Request::Metadata,
                host: host(&url).to_owned(),
                why: Why::NotTileJson,
            })
        });
        let (kept, answer) = match (fetched, kept) {
            (Ok(template), _) => (Some((template.clone(), now + TILEJSON_AGE)), Ok(template)),
            // A newer one cannot be had: the old one still names tiles, and the TileJSON waits.
            (Err(_), Some((template, _))) => {
                (Some((template.clone(), now + FAILED_HOLD)), Ok(template))
            }
            (Err(failure), None) => (None, Err(failure)),
        };
        *held = kept;
        answer
    }

    /// The body at `url`, logging the request's kind and host as it goes.
    fn get(&self, request: Request, url: &str) -> Result<Vec<u8>, Failure> {
        let host = host(url);
        let failed = |why| Failure { request, host: host.to_owned(), why };
        tracing::info!("map request: {request} from {host}");
        let mut response = self.agent.get(url).call().map_err(|error| failed(why_of(&error)))?;
        match response.status().as_u16() {
            200 => {}
            204 => return Ok(Vec::new()),
            code => return Err(failed(Why::Status(code))),
        }
        response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|error| {
            failed(match why_of(&error) {
                Why::TimedOut => Why::TimedOut,
                _ => Why::Unread,
            })
        })
    }
}

/// What `error` counts as, by its kind alone.
const fn why_of(error: &ureq::Error) -> Why {
    match error {
        ureq::Error::Timeout(_) => Why::TimedOut,
        _ => Why::Unreached,
    }
}

/// The first of a TileJSON's `tiles` that names a tile by `{z}`, `{x}` and `{y}` over HTTP.
fn template_of(body: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    json.get("tiles")?.as_array()?.iter().filter_map(serde_json::Value::as_str).find_map(|tiles| {
        let web = tiles.starts_with("https://") || tiles.starts_with("http://");
        let named = ["{z}", "{x}", "{y}"].iter().all(|part| tiles.contains(part));
        (web && named).then(|| tiles.to_owned())
    })
}

/// The host `url` names: no scheme, user, port, path or query.
#[must_use]
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed.split(']').next().unwrap_or("");
    }
    authority.split(':').next().unwrap_or("")
}
