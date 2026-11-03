//! Fetching game-sokoban.com pages.
//!
//! Two requests only: one collection page (eight cards, no board) and one
//! `getexactdata` reply (one `<l>` element, the board) — docs/api/game-sokoban.md
//! §3.1 and §3.3. The play page is never asked for: it carries the same board
//! for fifteen times the bytes.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use indicatif::ProgressBar;

use super::{Namespace, level, listing};
use crate::http::Fetcher;

const BASE: &str = "https://game-sokoban.com";

/// Cards per collection page. The site fixes it at eight, and the per-page
/// `q=` its pager offers is ignored for guests (§3.3), so eight is the most a
/// request returns.
const PER_PAGE: usize = 8;

pub struct Client {
    base: String,
    http: Fetcher,
}

impl Client {
    pub fn new(delay: Duration, timeout: Duration, stop: Arc<AtomicBool>) -> Self {
        Self {
            base: BASE.to_owned(),
            // The site's certificate is self-signed and expired (docs §6), so
            // there is nothing to verify; see `Fetcher::with_unverified_tls`.
            http: Fetcher::with_unverified_tls(delay, timeout, stop),
        }
    }

    /// A client aimed at a local mock server: the rate-limit delay stays small
    /// but real, retries happen instantly.
    #[cfg(test)]
    pub(crate) fn test_client(base: &str, stop: Arc<AtomicBool>) -> Self {
        Self {
            base: base.to_owned(),
            http: Fetcher::with(
                Duration::from_millis(30),
                Duration::from_secs(10),
                Duration::ZERO,
                stop,
            ),
        }
    }

    /// Every card of one collection, page by page, with the collection's name.
    ///
    /// A page past the last one is not empty: the site answers it with the
    /// **first** page again (§3.3), so a page that adds no new id is what ends
    /// the walk. Without that check a collection whose level count is a
    /// multiple of eight would be listed forever.
    pub fn collection(
        &self,
        namespace: Namespace,
        id: &str,
        progress: &ProgressBar,
    ) -> anyhow::Result<(String, Vec<listing::Card>)> {
        let mut cards: Vec<listing::Card> = Vec::new();
        let mut seen = HashSet::new();
        let mut name = String::new();
        let mut page = 1;
        loop {
            let url = format!(
                "{}/index.php?mode={}&cid={id}&page={page}",
                self.base,
                namespace.collection_mode()
            );
            let html = self.http.get_text(&url)?;
            let listed = listing::parse(&html);
            if page == 1 {
                name = listed.name;
            }
            let fresh: Vec<listing::Card> = listed
                .cards
                .into_iter()
                .filter(|card| seen.insert(card.id))
                .collect();
            let added = fresh.len();
            cards.extend(fresh);
            progress.set_message(format!(
                "listing {} {id}: page {page}, {} levels",
                namespace.collection_mode(),
                cards.len()
            ));
            if added < PER_PAGE {
                return Ok((name, cards));
            }
            page += 1;
        }
    }

    /// One level's board and facts, or `None` when the site has no such level.
    ///
    /// The id goes in the parameter the namespace uses: `lid=` reads the
    /// curated table, `ulid=` the submitted one, and the same number means a
    /// different level in each (§2).
    pub fn level(
        &self,
        namespace: Namespace,
        id: &str,
    ) -> anyhow::Result<Option<level::LevelData>> {
        let url = format!(
            "{}/index.php?mode=getexactdata&{}={id}",
            self.base,
            namespace.id_param()
        );
        let body = self.http.get_text(&url)?;
        level::parse(&body).map_err(|reason| anyhow::anyhow!("{reason} ({url})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        Action, GameLevel, MockServer, Response, wire_game_level, wire_game_page,
    };

    fn stop() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn mock(
        handler: impl Fn(usize, &str) -> Action + Send + Sync + 'static,
    ) -> (Arc<MockServer>, Client) {
        let server = MockServer::start_with("");
        server.set_handler(handler);
        let client = Client::test_client(&server.base, stop());
        (server, client)
    }

    /// A page holding `ids` as curated cards.
    fn page(name: &str, ids: &[u64]) -> Action {
        let cards: Vec<String> = ids
            .iter()
            .map(|id| crate::test_support::wire_game_card(*id, &format!("level {id}"), false))
            .collect();
        Action::Respond(Response::plain(200, wire_game_page(name, &cards)))
    }

    #[test]
    fn a_collection_is_walked_page_by_page() {
        let (server, client) = mock(|_call, target| match target {
            "/index.php?mode=catalog&cid=502&page=1" => {
                page("First steps", &[1, 2, 3, 4, 5, 6, 7, 8])
            }
            "/index.php?mode=catalog&cid=502&page=2" => page("First steps", &[9, 10]),
            _ => Action::Respond(Response::plain(500, "unexpected page")),
        });
        let (name, cards) = client
            .collection(Namespace::Site, "502", &ProgressBar::hidden())
            .unwrap();
        assert_eq!(name, "First steps");
        assert_eq!(cards.len(), 10);
        assert_eq!(cards[9].id, 10);
        assert_eq!(
            server.calls(),
            [
                "/index.php?mode=catalog&cid=502&page=1",
                "/index.php?mode=catalog&cid=502&page=2"
            ]
        );
    }

    #[test]
    fn a_page_past_the_last_one_ends_the_walk() {
        // The site answers an out-of-range page with the first one again, so
        // eight ids would never run out if the walk trusted the page number.
        let (server, client) = mock(|_call, target| match target {
            "/index.php?mode=catalog&cid=1&page=1" => page("classic", &[1, 2, 3, 4, 5, 6, 7, 8]),
            _ => page("classic", &[1, 2, 3, 4, 5, 6, 7, 8]),
        });
        let (_, cards) = client
            .collection(Namespace::Site, "1", &ProgressBar::hidden())
            .unwrap();
        assert_eq!(cards.len(), 8, "the repeated page adds nothing");
        assert_eq!(server.calls().len(), 2);
    }

    #[test]
    fn the_submitted_namespace_lists_through_ucollection() {
        let (server, client) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                wire_game_page(
                    "A1master",
                    &[crate::test_support::wire_game_card(367, "367", true)],
                ),
            ))
        });
        let (name, cards) = client
            .collection(Namespace::Submitted, "104", &ProgressBar::hidden())
            .unwrap();
        assert_eq!(name, "A1master");
        assert_eq!(cards[0].id, 367);
        assert_eq!(
            server.calls(),
            ["/index.php?mode=ucollection&cid=104&page=1"]
        );
    }

    #[test]
    fn a_level_is_read_through_the_endpoint_of_its_namespace() {
        let reply = wire_game_level(GameLevel {
            id: 4674,
            name: "001",
            cid: 498,
            cname: "0906ab",
            rows: &["3w", "w,a,w", "3w"],
            boxes: &[4],
            player: 4,
            ..GameLevel::default()
        });
        let (server, client) =
            mock(move |_call, _target| Action::Respond(Response::plain(200, reply.clone())));
        let level = client
            .level(Namespace::Submitted, "4674")
            .unwrap()
            .expect("a level");
        assert_eq!(level.name, "001");
        assert_eq!(server.calls(), ["/index.php?mode=getexactdata&ulid=4674"]);

        let (server, client) = mock(|_call, _target| Action::Respond(Response::plain(200, "")));
        assert_eq!(client.level(Namespace::Site, "99999999").unwrap(), None);
        assert_eq!(
            server.calls(),
            ["/index.php?mode=getexactdata&lid=99999999"]
        );
    }

    #[test]
    fn a_malformed_reply_names_the_url() {
        let (_server, client) =
            mock(|_call, _target| Action::Respond(Response::plain(200, "<l id=\"1\"></l>")));
        let err = client.level(Namespace::Site, "1").unwrap_err();
        assert!(err.to_string().contains("holds no rows"), "{err:#}");
        assert!(err.to_string().contains("getexactdata"), "{err:#}");
    }
}
