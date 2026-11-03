//! game-sokoban.com: one PHP script, two independent id namespaces.
//!
//! What the site stores and how its boards are encoded is in
//! `docs/api/game-sokoban.md`; this module maps it onto the [`Site`]
//! abstraction.
//!
//! Only page URLs are accepted. Every level is a query string on the same
//! `index.php`, so there is no bare path shape to claim — and a bare id would
//! be ambiguous anyway: `lid=4674` and `ulid=4674` are different levels on
//! different boards (§2). The namespace therefore travels with the id, in the
//! canonical path (`level/47697`, `ucollection/498`).

mod board;
mod client;
mod level;
mod listing;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use indicatif::ProgressBar;

use super::{
    Collection, CollectionRef, Level, LevelRef, Outcome, Plan, Site, Skip, SkipKind, Target, Work,
    address,
};

/// Host the pages belong to.
const HOST: &str = "game-sokoban.com";

/// A site whose every page is `index.php?mode=…`.
pub struct GameSokoban {
    client: client::Client,
}

impl GameSokoban {
    pub fn new(delay: Duration, timeout: Duration, stop: Arc<AtomicBool>) -> Self {
        Self {
            client: client::Client::new(delay, timeout, stop),
        }
    }

    /// A site aimed at a mock server, with the usual test pacing.
    #[cfg(test)]
    pub(crate) fn test_client(base: &str, stop: Arc<AtomicBool>) -> Self {
        Self {
            client: client::Client::test_client(base, stop),
        }
    }
}

/// The two id spaces behind the same script (§2). Nothing in a page's markup
/// tells them apart, so the `mode` word is the only signal — and it decides
/// which table an id is looked up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Namespace {
    /// Admin-curated collections, scored.
    Site,
    /// Player uploads, unscored.
    Submitted,
}

impl Namespace {
    fn level_mode(self) -> &'static str {
        match self {
            Self::Site => "level",
            Self::Submitted => "ulevel",
        }
    }

    fn collection_mode(self) -> &'static str {
        match self {
            Self::Site => "catalog",
            Self::Submitted => "ucollection",
        }
    }

    /// The parameter a level id goes in.
    fn id_param(self) -> &'static str {
        match self {
            Self::Site => "lid",
            Self::Submitted => "ulid",
        }
    }

    fn from_level_mode(word: &str) -> Option<Self> {
        match word {
            "level" => Some(Self::Site),
            "ulevel" => Some(Self::Submitted),
            _ => None,
        }
    }

    fn from_collection_mode(word: &str) -> Option<Self> {
        match word {
            "catalog" => Some(Self::Site),
            "ucollection" => Some(Self::Submitted),
            _ => None,
        }
    }
}

impl Site for GameSokoban {
    fn name(&self) -> &'static str {
        "game-sokoban.com"
    }

    /// `…/index.php?mode=level&lid=<id>` for a level, `?mode=catalog&cid=<id>`
    /// for a collection — and the `ulevel`/`ucollection` pair for the submitted
    /// namespace. A bare path is never claimed: the site has none.
    fn target(&self, input: &str) -> anyhow::Result<Option<Target>> {
        let trimmed = input.trim();
        let Some(tail) = address(trimmed, HOST) else {
            return Ok(None);
        };
        // A link may carry a query or a fragment; only the query names a page.
        let tail = tail.split('#').next().unwrap_or_default();
        let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
        ensure!(
            path == "index.php",
            "unsupported page {trimmed:?}: expected https://{HOST}/index.php?mode=…"
        );
        // The markup writes the separators as `&amp;`, and a link copied out of
        // it carries them along.
        let query = query.replace("&amp;", "&");
        let params: Vec<(&str, &str)> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .collect();
        let param = |name: &str| {
            params
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        };
        let Some(mode) = param("mode") else {
            bail!("unsupported page {trimmed:?}: it names no mode");
        };
        if let Some(namespace) = Namespace::from_level_mode(mode) {
            let id = param("lid").with_context(|| {
                format!("unsupported page {trimmed:?}: ?mode={mode} needs &lid=<id>")
            })?;
            return Ok(Some(Target::Level(level_ref(namespace, id)?)));
        }
        if let Some(namespace) = Namespace::from_collection_mode(mode) {
            let id = param("cid").with_context(|| {
                format!("unsupported page {trimmed:?}: ?mode={mode} needs &cid=<id>")
            })?;
            return Ok(Some(Target::Collection(CollectionRef {
                path: format!(
                    "{}/{}",
                    namespace.collection_mode(),
                    numeric(id, "collection")?
                ),
            })));
        }
        bail!(
            "unsupported page {trimmed:?}: expected ?mode=level&lid=<id> or ?mode=catalog&cid=<id> \
             (ulevel/ucollection read the submitted collections)"
        )
    }

    fn inspect(
        &self,
        collection: &CollectionRef,
        progress: &ProgressBar,
    ) -> anyhow::Result<Collection> {
        let (namespace, name, cards) = self.listing(collection, progress)?;
        Ok(Collection {
            name,
            page: collection_url(namespace, collection_id(&collection.path)),
            total: Some(cards.len() as u64),
            groups: Vec::new(),
            own: cards
                .iter()
                .map(|card| level_ref_of(namespace, &collection.path, card))
                .collect(),
        })
    }

    fn plan(&self, target: &Target, progress: &ProgressBar) -> anyhow::Result<Plan> {
        match target {
            Target::Level(level) => self.plan_level(level),
            Target::Collection(collection) => self.plan_collection(collection, progress),
        }
    }

    fn fetch(&self, level: &LevelRef) -> anyhow::Result<Outcome> {
        let (namespace, id) = split_level(&level.path)?;
        let data = self.level(namespace, id, &level.path)?;
        Ok(outcome_of(namespace, &data))
    }

    /// The id a `; URL:` line names, read back through [`Site::target`] so a
    /// file this site wrote is always one it can resume.
    fn id_from_url(&self, url: &str) -> Option<String> {
        match self.target(url) {
            Ok(Some(Target::Level(level))) => Some(level.id),
            _ => None,
        }
    }
}

impl GameSokoban {
    /// Fetch one level, naming its path when the site has no such level.
    fn level(
        &self,
        namespace: Namespace,
        id: &str,
        path: &str,
    ) -> anyhow::Result<level::LevelData> {
        self.client.level(namespace, id)?.ok_or_else(|| {
            anyhow::anyhow!("level not found: {path} ({})", level_url(namespace, id))
        })
    }

    /// Every card of a collection, with its name. A collection with no levels
    /// is how the site answers a `cid` that does not exist.
    fn listing(
        &self,
        collection: &CollectionRef,
        progress: &ProgressBar,
    ) -> anyhow::Result<(Namespace, String, Vec<listing::Card>)> {
        let (namespace, id) = split_collection(&collection.path)?;
        let (name, cards) = self.client.collection(namespace, id, progress)?;
        ensure!(
            !cards.is_empty(),
            "collection not found: {} ({})",
            collection.path,
            collection_url(namespace, id)
        );
        Ok((namespace, name, cards))
    }

    /// One level: its `getexactdata` reply is both the plan and the board, so
    /// the run costs a single request and there is nothing left to fetch.
    fn plan_level(&self, target: &LevelRef) -> anyhow::Result<Plan> {
        let (namespace, id) = split_level(&target.path)?;
        let data = self.level(namespace, id, &target.path)?;
        let collection = Collection {
            name: data.collection_name.clone(),
            page: collection_url(namespace, &data.collection_id),
            total: Some(data.total),
            groups: Vec::new(),
            own: vec![target.clone()],
        };
        let level = LevelRef {
            id: target.id.clone(),
            collection: format!("{}/{}", namespace.collection_mode(), data.collection_id),
            label: label_of(&data),
            path: target.path.clone(),
        };
        Ok(Plan {
            collection,
            work: vec![Work::Done(level, Box::new(outcome_of(namespace, &data)))],
        })
    }

    /// A collection: every card is a level, and none of them carries a board,
    /// so each one is fetched on its own.
    fn plan_collection(
        &self,
        target: &CollectionRef,
        progress: &ProgressBar,
    ) -> anyhow::Result<Plan> {
        let (namespace, name, cards) = self.listing(target, progress)?;
        let levels: Vec<LevelRef> = cards
            .iter()
            .map(|card| level_ref_of(namespace, &target.path, card))
            .collect();
        let work = levels.iter().cloned().map(Work::Pending).collect();
        Ok(Plan {
            collection: Collection {
                name,
                page: collection_url(namespace, collection_id(&target.path)),
                total: Some(levels.len() as u64),
                groups: Vec::new(),
                own: levels,
            },
            work,
        })
    }
}

/// A level the user named, before its reply has been read: the collection it
/// belongs to is only in that reply, so it is left empty here.
fn level_ref(namespace: Namespace, id: &str) -> anyhow::Result<LevelRef> {
    let path = format!("{}/{}", namespace.level_mode(), numeric(id, "level")?);
    Ok(LevelRef {
        id: path.clone(),
        collection: String::new(),
        label: path.clone(),
        path,
    })
}

/// A level as a card describes it: the id, its collection and its caption.
fn level_ref_of(namespace: Namespace, collection: &str, card: &listing::Card) -> LevelRef {
    let path = format!("{}/{}", namespace.level_mode(), card.id);
    LevelRef {
        id: path.clone(),
        collection: collection.to_owned(),
        label: if card.title.is_empty() {
            path.clone()
        } else {
            card.title.clone()
        },
        path,
    }
}

/// Convert one reply into a board, or the reason there is none.
fn outcome_of(namespace: Namespace, data: &level::LevelData) -> Outcome {
    let facts = Level {
        id: format!("{}/{}", namespace.level_mode(), data.id),
        title: title_of(data),
        author: author_of(namespace, data),
        collection_name: data.collection_name.clone(),
        url: level_url(namespace, &data.id),
        published: data.created.map(date_of),
        notes: notes(data),
    };
    match board::to_xsb(data) {
        Ok(board) => Outcome::Level(facts, board),
        // Four cell types make this the whole alphabet, so a rejection means
        // the reply itself was malformed rather than a mechanism XSB cannot
        // express — nothing here is ever [`SkipKind::Unsupported`].
        Err(reason) => Outcome::Skip(facts, Skip::new(SkipKind::Invalid, reason)),
    }
}

/// The level's name, or the position the site gave it when the author left it
/// unnamed.
fn title_of(data: &level::LevelData) -> String {
    if data.name.is_empty() {
        format!("level {}", data.number)
    } else {
        data.name.clone()
    }
}

/// `name (id)`, for the progress display.
fn label_of(data: &level::LevelData) -> String {
    format!("{} ({})", title_of(data), data.id)
}

/// Who made the level. An upload's collection is named after whoever uploaded
/// it, so that stands in; a curated collection's name is not an author, and
/// inventing one there would be worse than an empty line.
fn author_of(namespace: Namespace, data: &level::LevelData) -> String {
    let author = data.author.trim();
    match (author.is_empty(), namespace) {
        (false, _) => author.to_owned(),
        (true, Namespace::Submitted) => data.collection_name.clone(),
        (true, Namespace::Site) => String::new(),
    }
}

/// The facts `info` prints after a level's label: the board's real size, and
/// the site's best known solution.
fn notes(data: &level::LevelData) -> Vec<String> {
    let (width, height) = board::size(data);
    let mut notes = vec![format!("{width}x{height}")];
    notes.push(match data.record {
        Some(record) => match record.pushes {
            Some(pushes) => format!("record {}/{}", record.moves, pushes),
            None => format!("record {}", record.moves),
        },
        None => "unsolved".to_owned(),
    });
    notes
}

/// `YYYY-MM-DD` for Unix seconds, in the proleptic Gregorian calendar — the
/// one field that needs a date, so the arithmetic is here rather than a
/// dependency.
fn date_of(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 {
        yoe + era * 400 + 1
    } else {
        yoe + era * 400
    };
    format!("{year:04}-{month:02}-{day:02}")
}

/// Reject anything that is not a plain id before it reaches a URL.
fn numeric<'a>(id: &'a str, what: &str) -> anyhow::Result<&'a str> {
    ensure!(
        !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()),
        "invalid {what} id {id:?} (expected digits)"
    );
    Ok(id)
}

/// The namespace and id out of a canonical level path, `level/47697`.
fn split_level(path: &str) -> anyhow::Result<(Namespace, &str)> {
    let (word, id) = path
        .split_once('/')
        .with_context(|| format!("invalid level path {path:?}"))?;
    let namespace =
        Namespace::from_level_mode(word).with_context(|| format!("invalid level path {path:?}"))?;
    Ok((namespace, id))
}

/// The namespace and id out of a canonical collection path, `catalog/502`.
fn split_collection(path: &str) -> anyhow::Result<(Namespace, &str)> {
    let (word, id) = path
        .split_once('/')
        .with_context(|| format!("invalid collection path {path:?}"))?;
    let namespace = Namespace::from_collection_mode(word)
        .with_context(|| format!("invalid collection path {path:?}"))?;
    Ok((namespace, id))
}

/// The collection id out of the canonical path, `catalog/502`.
fn collection_id(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn collection_url(namespace: Namespace, id: &str) -> String {
    format!(
        "https://{HOST}/index.php?mode={}&cid={id}",
        namespace.collection_mode()
    )
}

fn level_url(namespace: Namespace, id: &str) -> String {
    format!(
        "https://{HOST}/index.php?mode={}&lid={id}",
        namespace.level_mode()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        Action, GameLevel, MockServer, Response, wire_game_card, wire_game_level, wire_game_page,
    };

    fn stop() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn site(input: &str) -> anyhow::Result<Option<Target>> {
        GameSokoban::new(Duration::ZERO, Duration::from_secs(5), stop()).target(input)
    }

    /// A mock server + a site aimed at it.
    fn mock(
        handler: impl Fn(usize, &str) -> Action + Send + Sync + 'static,
    ) -> (Arc<MockServer>, GameSokoban) {
        let server = MockServer::start_with("");
        server.set_handler(handler);
        let site = GameSokoban::test_client(&server.base, stop());
        (server, site)
    }

    /// The reply for a level whose board is 5x3 with one box and one goal.
    fn level_reply(id: u64, name: &str, cid: u64, cname: &str, author: &str) -> String {
        wire_game_level(GameLevel {
            id,
            number: 43,
            total: 45,
            name,
            cid,
            cname,
            author,
            best: "ncrn8,1334,2187,233,344!Luggage,1334,3717,89,344!",
            created: 1_723_881_622,
            rows: &["5w", "w,2f,a,w", "5w"],
            boxes: &[6],
            player: 7,
        })
    }

    #[test]
    fn page_urls_address_levels_and_collections() {
        for input in [
            "https://game-sokoban.com/index.php?mode=level&lid=47697",
            "http://game-sokoban.com/index.php?mode=level&lid=47697",
            "https://www.game-sokoban.com/index.php?mode=level&lid=47697",
            " https://game-sokoban.com/index.php?mode=level&lid=47697 ",
            // a link copied out of the markup, separators still escaped
            "https://game-sokoban.com/index.php?mode=level&amp;lid=47697",
            // the fragment and the pager's parameter name nothing new
            "https://game-sokoban.com/index.php?mode=level&lid=47697#startLevel",
            "https://game-sokoban.com/index.php?mode=level&lid=47697&page=2",
        ] {
            match site(input)
                .expect("valid input")
                .expect("this site owns it")
            {
                Target::Level(level) => {
                    assert_eq!(level.id, "level/47697", "{input}");
                    // the canonical path, whatever the input spelled
                    assert_eq!(level.path, "level/47697", "{input}");
                }
                other => panic!("{input}: expected a level, got {other:?}"),
            }
        }

        // the same number in the other namespace is a different level
        match site("https://game-sokoban.com/index.php?mode=ulevel&lid=4674")
            .expect("valid input")
            .expect("this site owns it")
        {
            Target::Level(level) => assert_eq!(level.id, "ulevel/4674"),
            other => panic!("expected a level, got {other:?}"),
        }

        for input in [
            "https://game-sokoban.com/index.php?mode=catalog&cid=502",
            "https://game-sokoban.com/index.php?mode=catalog&cid=502&page=6",
        ] {
            match site(input)
                .expect("valid input")
                .expect("this site owns it")
            {
                Target::Collection(collection) => {
                    assert_eq!(collection.path, "catalog/502", "{input}");
                }
                other => panic!("{input}: expected a collection, got {other:?}"),
            }
        }

        match site("https://game-sokoban.com/index.php?mode=ucollection&cid=104")
            .expect("valid input")
            .expect("this site owns it")
        {
            Target::Collection(collection) => assert_eq!(collection.path, "ucollection/104"),
            other => panic!("expected a collection, got {other:?}"),
        }
    }

    #[test]
    fn bare_paths_are_left_to_the_next_site() {
        // Every page is a query string on one script, so this site has no bare
        // path shape — and the id alone is ambiguous anyway.
        for input in [
            "level/47697",
            "ulevel/4674",
            "catalog/502",
            "ucollection/104",
            "47697",
            "t1024/corner-set",
            "https://www.letslogic.com/level/89411",
        ] {
            assert!(site(input).expect("no error").is_none(), "{input}");
        }
    }

    #[test]
    fn a_page_on_this_host_it_does_not_support_is_an_error() {
        for input in [
            "https://game-sokoban.com/author/1",
            "https://game-sokoban.com/index.php",
            "https://game-sokoban.com/index.php?mode=help",
            "https://game-sokoban.com/index.php?mode=level",
            "https://game-sokoban.com/index.php?mode=level&lid=abc",
            "https://game-sokoban.com/index.php?mode=catalog",
            "https://game-sokoban.com/index.php?mode=catalog&cid=",
        ] {
            assert!(site(input).is_err(), "{input} must be rejected");
        }
        let err = site("https://game-sokoban.com/index.php?mode=help")
            .unwrap_err()
            .to_string();
        assert!(err.contains("expected"), "{err}");
    }

    #[test]
    fn resume_reads_the_id_out_of_a_url() {
        let site = GameSokoban::new(Duration::ZERO, Duration::from_secs(5), stop());
        assert_eq!(
            site.id_from_url("https://game-sokoban.com/index.php?mode=level&lid=47697")
                .as_deref(),
            Some("level/47697")
        );
        assert_eq!(
            site.id_from_url("https://game-sokoban.com/index.php?mode=ulevel&lid=4674")
                .as_deref(),
            Some("ulevel/4674")
        );
        // a collection is not a level, and another host is not ours
        assert_eq!(
            site.id_from_url("https://game-sokoban.com/index.php?mode=catalog&cid=502"),
            None
        );
        assert_eq!(
            site.id_from_url("https://www.letslogic.com/level/89411"),
            None
        );
    }

    #[test]
    fn inspect_reports_the_collection_and_its_levels() {
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                wire_game_page(
                    "First steps - Advanced",
                    &[
                        wire_game_card(47655, "level 01", false),
                        wire_game_card(47656, "level 02", false),
                    ],
                ),
            ))
        });
        let collection = site
            .inspect(
                &CollectionRef {
                    path: "catalog/502".into(),
                },
                &ProgressBar::hidden(),
            )
            .unwrap();
        assert_eq!(collection.name, "First steps - Advanced");
        assert_eq!(
            collection.page,
            "https://game-sokoban.com/index.php?mode=catalog&cid=502"
        );
        assert_eq!(collection.total, Some(2));
        assert!(collection.groups.is_empty(), "a collection has no groups");
        let ids: Vec<&str> = collection
            .own
            .iter()
            .map(|level| level.id.as_str())
            .collect();
        assert_eq!(ids, ["level/47655", "level/47656"]);
        assert_eq!(collection.own[0].label, "level 01");
        assert_eq!(collection.own[0].collection, "catalog/502");
    }

    #[test]
    fn a_collection_is_listed_page_by_page_and_left_pending() {
        let first: Vec<String> = (1..=8)
            .map(|id| wire_game_card(id, &format!("level {id:02}"), false))
            .collect();
        let (server, site) = mock(move |_call, target| match target {
            "/index.php?mode=catalog&cid=502&page=1" => {
                Action::Respond(Response::plain(200, wire_game_page("First steps", &first)))
            }
            "/index.php?mode=catalog&cid=502&page=2" => Action::Respond(Response::plain(
                200,
                wire_game_page("First steps", &[wire_game_card(9, "level 09", false)]),
            )),
            _ => Action::Respond(Response::plain(500, "unexpected page")),
        });
        let plan = site
            .plan(
                &Target::Collection(CollectionRef {
                    path: "catalog/502".into(),
                }),
                &ProgressBar::hidden(),
            )
            .unwrap();
        assert_eq!(plan.work.len(), 9);
        assert!(
            plan.work
                .iter()
                .all(|work| matches!(work, Work::Pending(_))),
            "a card carries no board, so every level is still to fetch"
        );
        assert_eq!(plan.collection.name, "First steps");
        assert_eq!(plan.collection.total, Some(9));
        assert_eq!(
            server.calls(),
            [
                "/index.php?mode=catalog&cid=502&page=1",
                "/index.php?mode=catalog&cid=502&page=2"
            ]
        );
    }

    #[test]
    fn a_level_url_costs_one_request_and_names_its_collection() {
        let (server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                level_reply(47697, "level 43", 502, "First steps - Advanced", "Jordi"),
            ))
        });
        let target = Target::Level(level_ref(Namespace::Site, "47697").unwrap());
        let plan = site.plan(&target, &ProgressBar::hidden()).unwrap();
        assert_eq!(plan.collection.name, "First steps - Advanced");
        assert_eq!(
            plan.collection.page,
            "https://game-sokoban.com/index.php?mode=catalog&cid=502"
        );
        assert_eq!(plan.collection.total, Some(45));
        assert_eq!(plan.work.len(), 1);
        match &plan.work[0] {
            Work::Done(level, outcome) => {
                assert_eq!(level.id, "level/47697");
                assert_eq!(level.label, "level 43 (47697)");
                assert!(matches!(**outcome, Outcome::Level(_, _)));
            }
            Work::Pending(_) => panic!("the reply is already in hand"),
        }
        assert_eq!(
            server.calls(),
            ["/index.php?mode=getexactdata&lid=47697"],
            "no listing is needed"
        );
    }

    #[test]
    fn fetch_converts_one_level() {
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                level_reply(47697, "level 43", 502, "First steps - Advanced", "Jordi"),
            ))
        });
        let outcome = site
            .fetch(&level_ref(Namespace::Site, "47697").unwrap())
            .unwrap();
        match outcome {
            Outcome::Level(facts, board) => {
                assert_eq!(facts.id, "level/47697");
                assert_eq!(facts.title, "level 43");
                assert_eq!(facts.author, "Jordi");
                assert_eq!(facts.collection_name, "First steps - Advanced");
                assert_eq!(
                    facts.url,
                    "https://game-sokoban.com/index.php?mode=level&lid=47697"
                );
                assert_eq!(facts.published.as_deref(), Some("2024-08-17"));
                // the board, not the padded canvas
                assert_eq!(facts.notes, ["5x3", "record 1334/344"]);
                assert_eq!(board, "#####\n#$@.#\n#####");
            }
            Outcome::Skip(_, skip) => panic!("expected a board, got {:?}", skip.reason),
        }
    }

    #[test]
    fn an_upload_without_an_author_is_named_after_its_uploader() {
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                level_reply(4674, "001", 498, "0906ab", ""),
            ))
        });
        match site
            .fetch(&level_ref(Namespace::Submitted, "4674").unwrap())
            .unwrap()
        {
            Outcome::Level(facts, _) => assert_eq!(facts.author, "0906ab"),
            Outcome::Skip(_, skip) => panic!("expected a board, got {:?}", skip.reason),
        }

        // a curated collection's name is not an author
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                level_reply(47697, "level 43", 502, "First steps - Advanced", ""),
            ))
        });
        match site
            .fetch(&level_ref(Namespace::Site, "47697").unwrap())
            .unwrap()
        {
            Outcome::Level(facts, _) => assert_eq!(facts.author, ""),
            Outcome::Skip(_, skip) => panic!("expected a board, got {:?}", skip.reason),
        }
    }

    #[test]
    fn the_same_number_is_two_different_levels() {
        let (server, site) = mock(|_call, target| {
            if target.contains("ulid=4674") {
                Action::Respond(Response::plain(
                    200,
                    level_reply(4674, "001", 498, "0906ab", ""),
                ))
            } else {
                Action::Respond(Response::plain(
                    200,
                    level_reply(4674, "kevin311", 61, "Kevin Reilly", "Kevin B. Reilly"),
                ))
            }
        });
        let uploaded = match site
            .fetch(&level_ref(Namespace::Submitted, "4674").unwrap())
            .unwrap()
        {
            Outcome::Level(facts, _) => facts,
            Outcome::Skip(_, skip) => panic!("expected a board, got {:?}", skip.reason),
        };
        let curated = match site
            .fetch(&level_ref(Namespace::Site, "4674").unwrap())
            .unwrap()
        {
            Outcome::Level(facts, _) => facts,
            Outcome::Skip(_, skip) => panic!("expected a board, got {:?}", skip.reason),
        };
        assert_eq!(uploaded.title, "001");
        assert_eq!(uploaded.collection_name, "0906ab");
        assert_eq!(curated.title, "kevin311");
        assert_eq!(curated.collection_name, "Kevin Reilly");
        assert_ne!(uploaded.id, curated.id);
        assert_eq!(
            server.calls(),
            [
                "/index.php?mode=getexactdata&ulid=4674",
                "/index.php?mode=getexactdata&lid=4674"
            ]
        );
    }

    #[test]
    fn a_missing_level_names_its_path() {
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                r#"<?xml version="1.0" ?><l  id="" number="1" total_levels="0" name="" cid="" cname="" best="" creation_date="" ></l>"#,
            ))
        });
        let level = level_ref(Namespace::Site, "99999999").unwrap();
        assert_eq!(
            site.fetch(&level).unwrap_err().to_string(),
            "level not found: level/99999999 \
             (https://game-sokoban.com/index.php?mode=level&lid=99999999)"
        );
        assert!(
            site.plan(&Target::Level(level), &ProgressBar::hidden())
                .unwrap_err()
                .to_string()
                .contains("level not found")
        );
    }

    #[test]
    fn an_empty_collection_names_its_path() {
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(200, wire_game_page("First steps", &[])))
        });
        let err = site
            .inspect(
                &CollectionRef {
                    path: "ucollection/502".into(),
                },
                &ProgressBar::hidden(),
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "collection not found: ucollection/502 \
             (https://game-sokoban.com/index.php?mode=ucollection&cid=502)"
        );
    }

    #[test]
    fn a_board_xsb_cannot_take_is_skipped_rather_than_fetched_again() {
        // two boxes, one goal: the site's own board, but no loader will take it
        let (_server, site) = mock(|_call, _target| {
            Action::Respond(Response::plain(
                200,
                wire_game_level(GameLevel {
                    id: 7,
                    name: "Level 7",
                    cid: 1,
                    cname: "classic",
                    rows: &["5w", "w,3f,w", "w,f,a,w", "5w"],
                    boxes: &[6, 7],
                    player: 8,
                    ..GameLevel::default()
                }),
            ))
        });
        match site
            .fetch(&level_ref(Namespace::Site, "7").unwrap())
            .unwrap()
        {
            Outcome::Skip(facts, skip) => {
                assert_eq!(skip.kind, SkipKind::Invalid);
                assert_eq!(
                    facts.id, "level/7",
                    "a skipped level still describes itself"
                );
            }
            Outcome::Level(..) => panic!("a board with a spare box must not be kept"),
        }
    }

    #[test]
    fn dates_are_utc_days() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(1_723_881_622), "2024-08-17");
        assert_eq!(date_of(1_217_934_641), "2008-08-05");
        assert_eq!(date_of(1_736_985_600), "2025-01-16");
    }

    #[test]
    fn canonical_paths_split_back_into_a_namespace_and_an_id() {
        assert_eq!(
            split_level("level/47697").unwrap(),
            (Namespace::Site, "47697")
        );
        assert_eq!(
            split_level("ulevel/4674").unwrap(),
            (Namespace::Submitted, "4674")
        );
        assert!(split_level("catalog/502").is_err());
        assert!(split_level("47697").is_err());
        assert_eq!(
            split_collection("ucollection/104").unwrap(),
            (Namespace::Submitted, "104")
        );
        assert!(split_collection("level/1").is_err());
    }
}
