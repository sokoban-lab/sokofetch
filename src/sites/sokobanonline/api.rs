//! Minimal client for the public sokobanonline.com REST API
//! (see docs/api/sokobanonline.md).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, bail};
use indicatif::ProgressBar;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::http::Fetcher;

const BASE: &str = "https://www.sokobanonline.com/api/v1";

/// The requested pack/author page does not exist.
pub use crate::http::NotFound;

#[derive(Debug, Deserialize)]
struct Meta {
    total: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct Envelope<D> {
    #[serde(default)]
    status: String,
    meta: Option<Meta>,
    data: D,
}

/// Pack metadata from the listing endpoint.
#[derive(Debug, Clone, Deserialize)]
pub struct Pack {
    pub name: String,
    #[serde(rename = "fullslug")]
    pub full_slug: String,
    /// The page path. A listing reports it, a puzzle detail's `pack` does not
    /// (docs/api/sokobanonline.md §3.3), so it is derived from the slug when absent.
    #[serde(default)]
    pub path: String,
    /// The site's own level counter for this pack. For a container it counts
    /// its sub-packs' levels *and* its own (docs/api/sokobanonline.md §3.2.1).
    #[serde(default, rename = "numpuzzles")]
    pub num_puzzles: Option<u64>,
}

impl Pack {
    /// The page path, filled in from the slug when the API omits it.
    pub fn page_path(&self) -> String {
        if self.path.is_empty() {
            format!("/play/{}", self.full_slug)
        } else {
            self.path.clone()
        }
    }
}

/// Author info embedded in a puzzle detail.
#[derive(Debug, Clone, Deserialize)]
pub struct Author {
    #[serde(default, rename = "displayname")]
    pub display_name: Option<String>,
}

/// One puzzle entry of a pack listing (no board data).
#[derive(Debug, Clone, Deserialize)]
pub struct PuzzleItem {
    #[serde(rename = "puzzleid")]
    pub puzzle_id: i64,
    pub name: String,
}

impl PuzzleItem {
    /// `name (id)`, or just the id when the site gives the level no name.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            self.puzzle_id.to_string()
        } else {
            format!("{} ({})", self.name, self.puzzle_id)
        }
    }
}

/// One sub-pack entry of a container listing.
#[derive(Debug, Clone, Deserialize)]
pub struct PackRef {
    pub name: String,
    #[serde(rename = "fullslug")]
    pub full_slug: String,
    /// The site's own puzzle count for this sub-pack; may be stale or missing.
    #[serde(rename = "numpuzzles")]
    pub num_puzzles: Option<u64>,
}

/// What one listing hierarchy yielded, split by entry kind.
#[derive(Debug, Default)]
pub struct Listing {
    pub puzzles: Vec<PuzzleItem>,
    pub packs: Vec<PackRef>,
    /// Levels that sit directly on the page instead of inside one of its
    /// sub-packs. The listing reports them as one unpaginated bundle next to
    /// its first page, so they arrive together with the sub-packs
    /// (docs/api/sokobanonline.md §3.2.1). Empty when the page holds none.
    pub loose: Vec<PuzzleItem>,
}

/// Listing entries come in two shapes: puzzles (`puzzle_id`) and sub-packs
/// (`packid`/`full_slug`).
#[derive(Debug, Deserialize)]
struct ListItem {
    #[serde(default, rename = "puzzleid")]
    puzzle_id: Option<i64>,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "fullslug")]
    full_slug: Option<String>,
    #[serde(default)]
    path: String,
    #[serde(default, rename = "numpuzzles")]
    num_puzzles: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ListData {
    pack: Option<Pack>,
    #[serde(default)]
    items: Vec<ListItem>,
    /// The levels sitting directly on the page; `None` on pages that hold
    /// none and on every page after the first.
    #[serde(default)]
    loose: Option<Loose>,
}

/// The bundle of levels a container page lists outside its sub-packs.
#[derive(Debug, Deserialize)]
struct Loose {
    #[serde(default)]
    items: Vec<ListItem>,
    /// The site's own count for them; larger than `items` only if it truncated.
    #[serde(default)]
    total: Option<u64>,
}

/// Full puzzle as returned by `/puzzles/{id}`, including the board `design`.
#[derive(Debug, Deserialize)]
pub struct Puzzle {
    #[serde(rename = "puzzleid")]
    pub puzzle_id: i64,
    pub name: String,
    pub path: String,
    #[serde(rename = "puzzletype")]
    pub puzzle_type: String,
    pub design: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// ISO 8601 UTC timestamp; imported web archives carry no date.
    #[serde(default, rename = "publisheddate")]
    pub published_date: Option<String>,
    #[serde(default, rename = "guestlocked")]
    pub guest_locked: bool,
    #[serde(default)]
    pub author: Option<Author>,
    /// The pack the level belongs to. Carries the slug but no page path
    /// (docs/api/sokobanonline.md §3.3); `Pack::page_path` fills that in.
    #[serde(default)]
    pub pack: Option<Pack>,
}

impl Puzzle {
    /// Display name of the level author, falling back to the pack name.
    pub fn author_name<'a>(&'a self, pack: &'a Pack) -> &'a str {
        self.author
            .as_ref()
            .and_then(|author| author.display_name.as_deref())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&pack.name)
    }

    /// The date part of `published_date`, e.g. `2023-08-18`.
    pub fn publish_date(&self) -> Option<&str> {
        let date = self.published_date.as_deref()?.split('T').next()?;
        (!date.is_empty()).then_some(date)
    }
}

/// Split raw listing entries by kind: items with a `puzzle_id` are puzzles,
/// the rest are sub-packs (a sub-pack must carry a path).
fn split_items(items: Vec<ListItem>) -> Listing {
    let mut listing = Listing::default();
    for item in items {
        match item.puzzle_id {
            Some(puzzle_id) => listing.puzzles.push(PuzzleItem {
                puzzle_id,
                name: item.name,
            }),
            None => {
                let full_slug = item
                    .full_slug
                    .unwrap_or_else(|| path_to_fullslug(&item.path));
                if !full_slug.is_empty() {
                    listing.packs.push(PackRef {
                        name: item.name,
                        full_slug,
                        num_puzzles: item.num_puzzles,
                    });
                }
            }
        }
    }
    listing
}

/// Drop the top-level collection from a full slug for user-facing output:
/// `community/t1024` and `web-archive/author/pack` become `t1024` and
/// `author/pack`.
pub fn display_path(full_slug: &str) -> &str {
    full_slug
        .split_once('/')
        .map_or(full_slug, |(_, rest)| rest)
}

/// Sequential, rate-limited API client shared across the fetch phases.
pub struct Client {
    base: String,
    http: Fetcher,
}

impl Client {
    pub fn new(delay: Duration, timeout: Duration, stop: Arc<AtomicBool>) -> Self {
        Self::with_base(BASE, delay, timeout, Duration::from_secs(2), stop)
    }

    /// Alternate base URL and retry backoff: tests point `base` at a local
    /// mock server and collapse the backoff to zero.
    pub(crate) fn with_base(
        base: &str,
        delay: Duration,
        timeout: Duration,
        retry_backoff: Duration,
        stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            base: base.to_owned(),
            http: Fetcher::with(delay, timeout, retry_backoff, stop),
        }
    }

    /// A client aimed at a local mock server: the rate-limit delay stays
    /// small but real, retries happen instantly.
    #[cfg(test)]
    pub(crate) fn test_client(base: &str, stop: Arc<AtomicBool>) -> Self {
        Self::with_base(
            base,
            Duration::from_millis(30),
            Duration::from_secs(10),
            Duration::ZERO,
            stop,
        )
    }

    fn get_json<D: DeserializeOwned>(&self, path: &str) -> anyhow::Result<Envelope<D>> {
        let url = format!("{}{path}", self.base);
        let body = self.http.get_text(&url)?;
        let envelope: Envelope<D> =
            serde_json::from_str(&body).with_context(|| format!("decoding response of {url}"))?;
        if envelope.status != "success" {
            bail!("API reported status {:?} for {url}", envelope.status);
        }
        Ok(envelope)
    }

    /// Fetch every puzzle of one collection: either the page lists puzzles
    /// directly, or it is a container whose sub-packs are fetched in turn.
    /// Sub-pack levels come first, then the ones sitting on the page itself.
    pub fn fetch_pack(
        &self,
        path: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Pack, Vec<PuzzleItem>)> {
        match self.fetch_pack_inner(path, progress) {
            Err(err) if err.downcast_ref::<NotFound>().is_some() => {
                bail!("author/pack not found: {path} (https://www.sokobanonline.com/play/{path})")
            }
            other => other,
        }
    }

    fn fetch_pack_inner(
        &self,
        path: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Pack, Vec<PuzzleItem>)> {
        self.collect_pack(path, path, progress)
    }

    fn collect_pack(
        &self,
        full_slug: &str,
        label: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Pack, Vec<PuzzleItem>)> {
        let (pack, listing) = self.fetch_listing(full_slug, label, progress)?;
        let mut items = Vec::new();
        // Container page: collect the puzzles of every sub-pack, recursively.
        for sub in &listing.packs {
            let label = format!("{} ({})", display_path(&sub.full_slug), sub.name);
            let (_, sub_items) = self.collect_pack(&sub.full_slug, &label, progress)?;
            items.extend(sub_items);
        }
        // Then the page's own levels: on a page without sub-packs the listing
        // returns them as items, on a container as `loose`.
        items.extend(listing.puzzles);
        items.extend(listing.loose);
        Ok((pack, items))
    }

    /// List one collection: the pack plus its direct puzzles or sub-packs,
    /// without fetching puzzle details.
    pub fn list_pack(&self, path: &str, progress: &ProgressBar) -> anyhow::Result<(Pack, Listing)> {
        match self.list(path, path, progress) {
            Err(err) if err.downcast_ref::<NotFound>().is_some() => {
                bail!("author/pack not found: {path} (https://www.sokobanonline.com/play/{path})")
            }
            other => other,
        }
    }

    /// List one page by its full slug, with `label` naming it in the progress
    /// display.
    pub fn list(
        &self,
        full_slug: &str,
        label: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Pack, Listing)> {
        self.fetch_listing(full_slug, label, progress)
    }

    /// Paginate `/packs/by-path/{fullslug}`; entries may be puzzles or sub-packs.
    /// `label` is only for the progress display (fullslug, optionally with a name).
    fn fetch_listing(
        &self,
        fullslug: &str,
        label: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Pack, Listing)> {
        let mut listing = Listing::default();
        let mut page: u64 = 1;
        loop {
            let envelope =
                self.get_json::<ListData>(&format!("/packs/by-path/{fullslug}?page={page}"))?;
            let data = envelope.data;
            let pack = match data.pack {
                Some(pack) => pack,
                None if page == 1 => return Err(NotFound(fullslug.to_owned()).into()),
                None => bail!("pack metadata missing on page {page}"),
            };
            let total = envelope.meta.and_then(|meta| meta.total).unwrap_or(0);
            let batch_len = data.items.len();
            let split = split_items(data.items);
            listing.puzzles.extend(split.puzzles);
            listing.packs.extend(split.packs);
            // The levels outside every sub-pack come as one unpaginated bundle
            // next to the first page; `None` means the page owns none.
            if let Some(loose) = data.loose {
                listing.loose = split_items(loose.items).puzzles;
                let listed = listing.loose.len() as u64;
                if let Some(total) = loose.total.filter(|total| *total > listed) {
                    eprintln!(
                        "  warning: {fullslug} listed {listed} of {total} levels that sit on the page"
                    );
                }
            }
            let seen = (listing.puzzles.len() + listing.packs.len()) as u64;
            progress.set_message(format!(
                "listing {label}: page {page}, {}/{} entries",
                seen,
                total.max(seen),
            ));
            if seen >= total || batch_len == 0 {
                return Ok((pack, listing));
            }
            page += 1;
        }
    }

    /// Fetch one puzzle with its board `design`.
    pub fn fetch_puzzle(&self, puzzleid: i64) -> anyhow::Result<Puzzle> {
        let envelope = self.get_json::<Puzzle>(&format!("/puzzles/{puzzleid}"))?;
        Ok(envelope.data)
    }
}

/// `/play/<slug>` -> `<slug>`.
fn path_to_fullslug(path: &str) -> String {
    path.strip_prefix("/play/")
        .unwrap_or(path)
        .trim_matches('/')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// Puzzle detail with the site's wire field names, plus extra fields the
    /// real payloads carry (they must be ignored).
    const DETAIL_JSON: &str = r#"{
        "puzzleid": 1,
        "name": "corner01",
        "path": "/play/community/t1024/1_corner01",
        "puzzletype": "classic",
        "width": 8,
        "height": 6,
        "design": "  #####",
        "publisheddate": "2023-08-18T12:34:56Z",
        "guestlocked": false,
        "author": { "userid": 1, "displayname": "T1024", "slug": "t1024" },
        "numsolve": 7,
        "position": 1
    }"#;

    /// Listing envelope mixing a puzzle entry and a sub-pack entry, again with
    /// extra wire fields.
    const LISTING_JSON: &str = r#"{
        "status": "success",
        "meta": { "timestamp": "2026-10-23T18:53:26.955Z", "page": 1, "perpage": 30, "total": 2 },
        "data": {
            "kind": "puzzles",
            "pack": {
                "packid": 1,
                "name": "T1024",
                "fullslug": "community/t1024",
                "path": "/play/community/t1024",
                "numpuzzles": 2
            },
            "items": [
                { "puzzleid": 11, "name": "p1", "position": 1 },
                {
                    "packid": 2,
                    "name": "Corner Set",
                    "fullslug": "community/t1024/corner-set",
                    "path": "/play/community/t1024/corner-set",
                    "numpuzzles": 15
                }
            ]
        }
    }"#;

    #[test]
    fn puzzle_deserializes_from_wire_json() {
        let puzzle: Puzzle = serde_json::from_str(DETAIL_JSON).unwrap();
        assert_eq!(puzzle.puzzle_id, 1);
        assert_eq!(puzzle.puzzle_type, "classic");
        assert_eq!(puzzle.publish_date(), Some("2023-08-18"));
        assert!(!puzzle.guest_locked);
        assert_eq!(
            puzzle.author.as_ref().unwrap().display_name.as_deref(),
            Some("T1024")
        );
    }

    #[test]
    fn puzzle_defaults_tolerate_missing_fields() {
        let puzzle: Puzzle = serde_json::from_str(
            r#"{ "puzzleid": 2, "name": "x", "path": "/p", "puzzletype": "modern", "design": "" }"#,
        )
        .unwrap();
        assert!(puzzle.publish_date().is_none());
        assert!(!puzzle.guest_locked);
        assert!(puzzle.author.is_none());
        let null_date: Puzzle = serde_json::from_str(
            r#"{ "puzzleid": 3, "name": "x", "path": "/p", "puzzletype": "classic", "design": "",
                 "publisheddate": null }"#,
        )
        .unwrap();
        assert!(null_date.publish_date().is_none());
    }

    #[test]
    fn author_falls_back_to_the_pack_name() {
        let mut puzzle: Puzzle = serde_json::from_str(DETAIL_JSON).unwrap();
        let pack: Pack = serde_json::from_str(
            r#"{ "name": "t1024", "fullslug": "community/t1024", "path": "/play/community/t1024" }"#,
        )
        .unwrap();
        assert_eq!(puzzle.author_name(&pack), "T1024");
        puzzle.author = None;
        assert_eq!(puzzle.author_name(&pack), "t1024");
    }

    #[test]
    fn listing_deserializes_from_wire_json() {
        let envelope: Envelope<ListData> = serde_json::from_str(LISTING_JSON).unwrap();
        assert_eq!(envelope.status, "success");
        assert_eq!(envelope.meta.unwrap().total, Some(2));
        assert_eq!(envelope.data.pack.unwrap().full_slug, "community/t1024");

        let listing = split_items(envelope.data.items);
        assert_eq!(listing.puzzles.len(), 1);
        assert_eq!(listing.puzzles[0].puzzle_id, 11);

        assert_eq!(listing.packs.len(), 1);
        let sub = &listing.packs[0];
        assert_eq!(sub.num_puzzles, Some(15));
        assert_eq!(display_path(&sub.full_slug), "t1024/corner-set");
    }

    // ---- client behaviour against a local mock server ----

    use crate::test_support::{
        Action, MockServer, Response, wire_detail, wire_listing, wire_listing_loose, wire_pack,
        wire_pack_item, wire_puzzle_item,
    };

    /// A mock server + a client aimed at it (short rate-limit delay, no
    /// retry backoff).
    fn server_with(
        handler: impl Fn(usize, &str) -> Action + Send + Sync + 'static,
    ) -> (Arc<MockServer>, Client) {
        let server = MockServer::start();
        server.set_handler(handler);
        let client = Client::test_client(&server.base, Arc::new(AtomicBool::new(false)));
        (server, client)
    }

    #[test]
    fn fetch_puzzle_parses_the_detail_envelope() {
        let (server, client) = server_with(|_call, target| match target {
            "/puzzles/11" => Action::Respond(Response::json(
                200,
                wire_detail(11, "classic", "#####\n#@$.#\n#####", false),
            )),
            _ => Action::Respond(Response::plain(500, "unexpected target")),
        });
        let puzzle = client.fetch_puzzle(11).unwrap();
        assert_eq!(puzzle.name, "p11");
        assert_eq!(puzzle.publish_date(), Some("2023-08-18"));
        assert_eq!(puzzle.design, "#####\n#@$.#\n#####");
        assert_eq!(server.calls(), ["/puzzles/11"]);
    }

    #[test]
    fn rate_limited_requests_wait_and_retry() {
        let (server, client) = server_with(|call, _target| {
            if call == 0 {
                Action::Respond(Response::json(429, "{}").with_header("Retry-After", "0"))
            } else {
                Action::Respond(Response::json(200, wire_detail(11, "classic", "#", false)))
            }
        });
        assert!(client.fetch_puzzle(11).is_ok());
        assert_eq!(server.calls().len(), 2);
    }

    #[test]
    fn rate_limit_without_retry_after_can_be_interrupted() {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let server = MockServer::start();
        server.set_handler(move |_call, _target| {
            flag.store(true, Ordering::Relaxed);
            Action::Respond(Response::json(429, "{}"))
        });
        let client = Client::test_client(&server.base, stop);
        // the 30s default wait notices the stop flag immediately
        let err = client.fetch_puzzle(11).unwrap_err();
        assert!(err.to_string().contains("interrupted"), "{err:#}");
    }

    #[test]
    fn server_errors_are_retried_then_reported_with_the_api_message() {
        let (server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(
                503,
                r#"{"data":{"error":{"message":"upstream exploded"}}}"#,
            ))
        });
        let message = client.fetch_puzzle(11).unwrap_err().to_string();
        assert!(message.contains("HTTP 503"), "{message}");
        assert!(message.contains("upstream exploded"), "{message}");
        assert_eq!(server.calls().len(), 4, "every attempt is retried");
    }

    #[test]
    fn plain_text_errors_keep_one_truncated_line() {
        let (_server, client) = server_with(|_call, _target| {
            Action::Respond(Response::plain(
                403,
                format!("{}\nsecond line", "a".repeat(250)),
            ))
        });
        let message = client.fetch_puzzle(11).unwrap_err().to_string();
        assert!(message.contains("HTTP 403"), "{message}");
        assert!(message.contains(&"a".repeat(200)));
        assert!(!message.contains(&"a".repeat(201)));
        assert!(!message.contains("second line"));
    }

    #[test]
    fn non_utf8_error_bodies_degrade_to_an_empty_excerpt() {
        let (_server, client) =
            server_with(|_call, _target| Action::Respond(Response::plain(400, vec![0xff, 0xfe])));
        let message = client.fetch_puzzle(11).unwrap_err().to_string();
        assert!(message.contains("HTTP 400"), "{message}");
    }

    #[test]
    fn connection_failures_are_retried() {
        let (server, client) = server_with(|call, _target| {
            if call == 0 {
                Action::Close
            } else {
                Action::Respond(Response::json(200, wire_detail(11, "classic", "#", false)))
            }
        });
        assert!(client.fetch_puzzle(11).is_ok());
        assert_eq!(server.calls().len(), 2);
    }

    #[test]
    fn transport_errors_name_the_url_after_max_attempts() {
        let (server, client) = server_with(|_call, _target| Action::Close);
        let err = client.fetch_puzzle(11).unwrap_err();
        assert!(format!("{err:#}").contains("requesting"), "{err:#}");
        assert_eq!(server.calls().len(), 4);
    }

    #[test]
    fn rate_limited_requests_give_up_after_max_attempts() {
        let (server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(429, "{}").with_header("Retry-After", "0"))
        });
        let err = client.fetch_puzzle(11).unwrap_err();
        assert!(err.to_string().contains("giving up"), "{err:#}");
        assert_eq!(server.calls().len(), 4);
    }

    #[test]
    fn error_envelopes_are_rejected_even_with_http_200() {
        let (_server, client) = server_with(|_call, _target| {
            let envelope = serde_json::json!({
                "status": "error",
                "meta": { "total": 0 },
                "data": {
                    "puzzleid": 11,
                    "name": "p11",
                    "path": "/p",
                    "puzzletype": "classic",
                    "design": "#"
                }
            });
            Action::Respond(Response::json(200, envelope.to_string()))
        });
        let err = client.fetch_puzzle(11).unwrap_err();
        assert!(
            err.to_string().contains(r#"API reported status "error""#),
            "{err:#}"
        );
    }

    #[test]
    fn non_json_success_bodies_fail_with_a_decode_context() {
        let (_server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(200, "<html>not json</html>"))
        });
        let err = client.fetch_puzzle(11).unwrap_err();
        assert!(format!("{err:#}").contains("decoding response"), "{err:#}");
    }

    #[test]
    fn unknown_collections_report_a_friendly_not_found() {
        let (server, client) =
            server_with(|_call, _target| Action::Respond(Response::json(404, "{}")));
        let err = client
            .fetch_pack("community/ghost", &ProgressBar::hidden())
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("author/pack not found: community/ghost"),
            "{err:#}"
        );
        let err = client
            .list_pack("community/ghost", &ProgressBar::hidden())
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("author/pack not found: community/ghost"),
            "{err:#}"
        );
        assert_eq!(server.calls().len(), 2);
    }

    #[test]
    fn not_found_displays_as_not_found() {
        assert_eq!(
            NotFound("https://example.com/x".to_owned()).to_string(),
            "not found: https://example.com/x"
        );
    }

    #[test]
    fn listings_paginate_until_the_reported_total() {
        let (server, client) = server_with(|call, _target| {
            let items = if call == 0 {
                vec![wire_puzzle_item(11)]
            } else {
                vec![wire_puzzle_item(12), wire_puzzle_item(13)]
            };
            Action::Respond(Response::json(
                200,
                wire_listing(Some(wire_pack("t1024")), items, 3),
            ))
        });
        let (pack, items) = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        assert_eq!(pack.name, "t1024");
        let ids: Vec<i64> = items.into_iter().map(|p| p.puzzle_id).collect();
        assert_eq!(ids, [11, 12, 13]);
        let calls = server.calls();
        assert!(calls[0].ends_with("page=1"), "{calls:?}");
        assert!(calls[1].ends_with("page=2"), "{calls:?}");
    }

    #[test]
    fn listings_without_pack_metadata_are_not_found() {
        let (_server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(
                200,
                wire_listing(None, vec![wire_puzzle_item(11)], 1),
            ))
        });
        let err = client
            .list_pack("community/t1024", &ProgressBar::hidden())
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("author/pack not found: community/t1024"),
            "{err:#}"
        );
    }

    #[test]
    fn missing_pack_metadata_on_later_pages_fails() {
        let (server, client) = server_with(|call, _target| {
            let data = if call == 0 {
                wire_listing(Some(wire_pack("t1024")), vec![wire_puzzle_item(11)], 2)
            } else {
                wire_listing(None, vec![wire_puzzle_item(12)], 2)
            };
            Action::Respond(Response::json(200, data))
        });
        let err = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap_err();
        assert!(
            err.to_string().contains("pack metadata missing on page 2"),
            "{err:#}"
        );
        assert_eq!(server.calls().len(), 2);
    }

    #[test]
    fn container_packs_merge_their_sub_pack_puzzles() {
        let (server, client) = server_with(|call, _target| {
            let data = if call == 0 {
                wire_listing(
                    Some(wire_pack("t1024")),
                    vec![
                        wire_puzzle_item(11),
                        wire_pack_item("community/t1024/corner-set"),
                    ],
                    2,
                )
            } else {
                wire_listing(
                    Some(wire_pack("corner-set")),
                    vec![wire_puzzle_item(21), wire_puzzle_item(22)],
                    2,
                )
            };
            Action::Respond(Response::json(200, data))
        });
        let (_, items) = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        let ids: Vec<i64> = items.into_iter().map(|p| p.puzzle_id).collect();
        assert_eq!(ids, [21, 22, 11], "the sub-packs' levels, then the page's");
        assert!(
            server.calls()[1].starts_with("/packs/by-path/community/t1024/corner-set"),
            "{:?}",
            server.calls()
        );
    }

    #[test]
    fn nested_sub_packs_are_collected_recursively() {
        let (server, client) = server_with(|call, _target| {
            let data = match call {
                0 => wire_listing(
                    Some(wire_pack("t1024")),
                    vec![wire_pack_item("community/t1024/corner-set")],
                    1,
                ),
                1 => wire_listing(
                    Some(wire_pack("corner-set")),
                    vec![wire_pack_item("community/t1024/corner-set/inner")],
                    1,
                ),
                _ => wire_listing(Some(wire_pack("inner")), vec![wire_puzzle_item(33)], 1),
            };
            Action::Respond(Response::json(200, data))
        });
        let (_, items) = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        let ids: Vec<i64> = items.into_iter().map(|p| p.puzzle_id).collect();
        assert_eq!(ids, [33]);
        assert_eq!(server.calls().len(), 3);
    }

    #[test]
    fn items_without_a_fullslug_fall_back_to_their_path() {
        let listing = split_items(vec![
            ListItem {
                puzzle_id: None,
                name: "corner-set".into(),
                full_slug: None,
                path: "/play/community/t1024/corner-set".into(),
                num_puzzles: Some(3),
            },
            ListItem {
                puzzle_id: None,
                name: "broken".into(),
                full_slug: None,
                path: String::new(),
                num_puzzles: None,
            },
        ]);
        assert_eq!(listing.packs.len(), 1);
        assert_eq!(listing.packs[0].full_slug, "community/t1024/corner-set");
        assert_eq!(listing.packs[0].num_puzzles, Some(3));
    }

    // ---- levels that belong to no sub-pack (docs/api/sokobanonline.md §3.2.1) ----

    #[test]
    fn loose_levels_come_with_the_first_listing_page() {
        let (server, client) = server_with(|call, _target| {
            let data = if call == 0 {
                wire_listing_loose(
                    Some(wire_pack("t1024")),
                    vec![wire_pack_item("community/t1024/corner-set")],
                    1,
                    vec![wire_puzzle_item(99)],
                )
            } else {
                wire_listing(Some(wire_pack("corner-set")), vec![wire_puzzle_item(21)], 1)
            };
            Action::Respond(Response::json(200, data))
        });
        let (_, items) = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        let ids: Vec<i64> = items.iter().map(|p| p.puzzle_id).collect();
        assert_eq!(ids, [21, 99], "the sub-pack's levels, then the loose one");
        assert_eq!(
            server.calls(),
            [
                "/packs/by-path/community/t1024?page=1",
                "/packs/by-path/community/t1024/corner-set?page=1",
            ],
            "no sitemap is consulted"
        );
    }

    #[test]
    fn a_page_without_sub_packs_lists_its_levels_as_items() {
        let (_server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(
                200,
                wire_listing(Some(wire_pack("t1024")), vec![wire_puzzle_item(11)], 1),
            ))
        });
        let (_, items) = client
            .fetch_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        let ids: Vec<i64> = items.iter().map(|p| p.puzzle_id).collect();
        assert_eq!(ids, [11]);
    }

    #[test]
    fn web_archive_packs_fetch_by_their_full_slug() {
        let (server, client) = server_with(|_call, target| match target {
            "/packs/by-path/web-archive/marti-homs-caussa/device-based?page=1" => {
                Action::Respond(Response::json(
                    200,
                    wire_listing(
                        Some(serde_json::json!({
                            "packid": 977,
                            "name": "Device-based",
                            "fullslug": "web-archive/marti-homs-caussa/device-based",
                            "path": "/play/web-archive/marti-homs-caussa/device-based",
                            "numpuzzles": 1
                        })),
                        vec![wire_puzzle_item(86989)],
                        1,
                    ),
                ))
            }
            _ => Action::Respond(Response::plain(500, "unexpected target")),
        });
        let (pack, items) = client
            .fetch_pack(
                "web-archive/marti-homs-caussa/device-based",
                &ProgressBar::hidden(),
            )
            .unwrap();
        assert_eq!(pack.name, "Device-based");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].puzzle_id, 86989);
        assert_eq!(
            server.calls(),
            ["/packs/by-path/web-archive/marti-homs-caussa/device-based?page=1"]
        );
    }

    #[test]
    fn display_path_drops_the_top_level_collection() {
        assert_eq!(display_path("community/t1024"), "t1024");
        assert_eq!(
            display_path("web-archive/marti-homs-caussa/device-based"),
            "marti-homs-caussa/device-based"
        );
    }

    #[test]
    fn loose_levels_keep_their_names() {
        let (_server, client) = server_with(|_call, _target| {
            Action::Respond(Response::json(
                200,
                wire_listing_loose(
                    Some(wire_pack("t1024")),
                    vec![wire_pack_item("community/t1024/corner-set")],
                    1,
                    vec![wire_puzzle_item(99)],
                ),
            ))
        });
        let (_, listing) = client
            .list_pack("community/t1024", &ProgressBar::hidden())
            .unwrap();
        assert_eq!(listing.loose.len(), 1);
        assert_eq!(listing.loose[0].label(), "p99 (99)");
    }
}
