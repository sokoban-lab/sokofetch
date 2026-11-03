//! Read the `<l>` element game-sokoban.com answers with.
//!
//! `?mode=getexactdata&lid=…` returns one XML element and nothing else: the
//! level's facts as attributes, its board as one `<r>` per row, and the things
//! standing on the board as flat index lists (docs/api/game-sokoban.md §3.1,
//! §4). This module turns that text into a [`LevelData`] and leaves the
//! conversion to XSB to [`super::board`].

/// The site's best known solution: the first entry of the `best` list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub moves: u64,
    /// Empty on many levels — the field is there, the number is not.
    pub pushes: Option<u64>,
}

/// One level as the site stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelData {
    pub id: String,
    /// 1-based position inside the collection.
    pub number: u64,
    /// The collection's size, as the site counts it.
    pub total: u64,
    /// The author's own name for the level; `level 43` on most curated ones.
    pub name: String,
    pub collection_id: String,
    pub collection_name: String,
    /// Free text, and empty on most uploads.
    pub author: String,
    pub record: Option<Record>,
    /// Unix seconds of publication.
    pub created: Option<i64>,
    /// The board, one row of `v`/`w`/`f`/`a` cells per element.
    pub rows: Vec<Vec<char>>,
    /// Flat 0-based indices into `rows`, row-major, width = the row length.
    pub boxes: Vec<usize>,
    /// The same for the goal cells. Redundant — every `a` cell is listed — so
    /// nothing is built from it, but it is kept for the checks that compare it
    /// with the tile layer.
    pub aims: Vec<usize>,
    /// The player's index, when the site reports one.
    pub player: Option<usize>,
}

impl LevelData {
    /// The declared board, as `(width, height)` of the padded canvas.
    pub fn size(&self) -> (usize, usize) {
        (self.rows.first().map_or(0, Vec::len), self.rows.len())
    }
}

/// Parse one reply. `Ok(None)` is the site's way of saying the level is not
/// there: the element comes back with every attribute empty, and a non-numeric
/// id answers with a zero-byte body (§3.1).
pub fn parse(body: &str) -> Result<Option<LevelData>, String> {
    let body = body.trim();
    if body.is_empty() {
        return Ok(None);
    }
    let open = body.find("<l").ok_or("the reply holds no <l> element")?;
    let tag_end = body[open..]
        .find('>')
        .map(|end| end + open)
        .ok_or("the <l> element is not closed")?;
    let attributes = attributes(&body[open + "<l".len()..tag_end]);
    let attr = |name: &str| {
        attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map_or("", |(_, value)| *value)
    };
    let id = attr("id").trim();
    if id.is_empty() {
        return Ok(None);
    }
    let inner = &body[tag_end + 1..];
    let rows: Vec<Vec<char>> = elements(inner, "r").map(expand).collect::<Result<_, _>>()?;
    if rows.is_empty() {
        return Err(format!("level {id} holds no rows"));
    }
    let created = attr("creation_date").trim().parse().ok();
    Ok(Some(LevelData {
        id: id.to_owned(),
        number: attr("number").trim().parse().unwrap_or(0),
        total: attr("total_levels").trim().parse().unwrap_or(0),
        name: text(attr("name")),
        collection_id: attr("cid").trim().to_owned(),
        collection_name: text(attr("cname")),
        author: text(attr("author")),
        record: record(attr("best")),
        created,
        rows,
        boxes: numbers(inner, "b")?,
        aims: numbers(inner, "am")?,
        player: numbers(inner, "mv")?.first().copied(),
    }))
}

/// The `name="value"` pairs of one tag, in order.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let bytes = tag.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let name_start = at;
        while at < bytes.len() && bytes[at] != b'=' && !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let name = &tag[name_start..at];
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] != b'=' {
            // Not an attribute after all; the next iteration starts past it.
            continue;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() {
            break;
        }
        let quote = bytes[at];
        if quote != b'"' && quote != b'\'' {
            // Unquoted value: up to the next blank.
            let start = at;
            while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            out.push((name, &tag[start..at]));
            continue;
        }
        at += 1;
        let start = at;
        while at < bytes.len() && bytes[at] != quote {
            at += 1;
        }
        out.push((name, &tag[start..at]));
        at += 1;
    }
    out
}

/// The bodies of every `<tag>…</tag>` in `inner`, in order.
fn elements<'a>(inner: &'a str, tag: &str) -> impl Iterator<Item = &'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut rest = inner;
    std::iter::from_fn(move || {
        let start = rest.find(&open)? + open.len();
        let end = rest[start..].find(&close)? + start;
        let body = &rest[start..end];
        rest = &rest[end + close.len()..];
        Some(body)
    })
}

/// The first `<tag>…</tag>` body, when there is one.
fn element<'a>(inner: &'a str, tag: &str) -> Option<&'a str> {
    elements(inner, tag).next()
}

/// One row of run-length tokens: `6v,5w,v,4w,4v` is six voids, five walls, one
/// void, four walls and four voids. A bare type is one cell.
fn expand(row: &str) -> Result<Vec<char>, String> {
    let mut cells = Vec::new();
    for token in row.split(',') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let tile = token
            .chars()
            .next_back()
            .ok_or_else(|| format!("empty run in row {row:?}"))?;
        let count = &token[..token.len() - tile.len_utf8()];
        let count: usize = if count.is_empty() {
            1
        } else {
            count
                .parse()
                .map_err(|_| format!("{count:?} is not a run length in row {row:?}"))?
        };
        if !matches!(tile, 'v' | 'w' | 'f' | 'a') {
            return Err(format!("unknown cell {tile:?} in row {row:?}"));
        }
        if count == 0 || count > 512 {
            return Err(format!("a run of {count} cells in row {row:?}"));
        }
        cells.extend(std::iter::repeat_n(tile, count));
    }
    if cells.is_empty() {
        return Err(format!("row {row:?} holds no cells"));
    }
    Ok(cells)
}

/// A comma-separated index list such as `<b>106,143,153</b>`.
fn numbers(inner: &str, tag: &str) -> Result<Vec<usize>, String> {
    let Some(body) = element(inner, tag) else {
        return Ok(Vec::new());
    };
    body.split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            part.trim()
                .parse()
                .map_err(|_| format!("<{tag}> holds {part:?}, which is not an index"))
        })
        .collect()
}

/// The first entry of the `best` attribute: `name,moves,player,country,pushes`
/// with the entries separated by `!`. Empty when nobody has solved the level.
fn record(best: &str) -> Option<Record> {
    let mut fields = best.split('!').next()?.split(',');
    fields.next()?; // the solver's name
    let moves = fields.next()?.trim().parse().ok()?;
    fields.next()?; // player id
    fields.next()?; // country id
    let pushes = fields.next().and_then(|field| field.trim().parse().ok());
    Some(Record { moves, pushes })
}

/// Resolve the handful of references that turn up in names; the site writes
/// names as raw UTF-8 otherwise.
fn text(raw: &str) -> String {
    raw.trim()
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real reply for level 47697, cut down to four rows: the two empty
    /// ones above the board, two of its rows, and one below.
    const REPLY: &str = r#"<?xml version="1.0" encoding="UTF-8" ?><l  id="47697" number="43" total_levels="45" name="level 43" cid="502" cname="First steps - Advanced" solution="" author="Jordi Domenech and others" best="ncrn8,1334,2187,233,344!Luggage,1334,3717,89,344!" creation_date="1723881622" tmark="582a" best_page="1" status="0" comments="0" ><r>6v,5w,v,4w,4v</r><r>5v,2w,3f,3w,2f,w,4v</r><r>5v,w,2f,w,3a,3f,w,4v</r><r>20v</r><b>106,143</b><am>89,90</am><mv>149</mv></l>"#;

    #[test]
    fn the_element_becomes_a_level() {
        let level = parse(REPLY).unwrap().expect("a level");
        assert_eq!(level.id, "47697");
        assert_eq!(level.number, 43);
        assert_eq!(level.total, 45);
        assert_eq!(level.name, "level 43");
        assert_eq!(level.collection_id, "502");
        assert_eq!(level.collection_name, "First steps - Advanced");
        assert_eq!(level.author, "Jordi Domenech and others");
        assert_eq!(
            level.record,
            Some(Record {
                moves: 1334,
                pushes: Some(344)
            })
        );
        assert_eq!(level.created, Some(1723881622));
        assert_eq!(level.size(), (20, 4));
        assert_eq!(level.boxes, [106, 143]);
        assert_eq!(level.aims, [89, 90]);
        assert_eq!(level.player, Some(149));
        // the rows are expanded: one cell per character
        assert_eq!(level.rows[0].len(), 20);
        assert_eq!(
            level.rows[0].iter().filter(|&&cell| cell == 'v').count(),
            11
        );
        assert_eq!(level.rows[2].iter().filter(|&&cell| cell == 'a').count(), 3);
    }

    #[test]
    fn a_missing_level_is_an_empty_element() {
        let reply = r#"<?xml version="1.0" ?><l  id="" number="1" total_levels="0" name="" cid="" cname="" best="" creation_date="" ></l>"#;
        assert_eq!(parse(reply).unwrap(), None);
        assert_eq!(parse("").unwrap(), None);
        assert_eq!(parse("   \n").unwrap(), None);
    }

    #[test]
    fn a_record_without_pushes_keeps_its_moves() {
        // the site leaves the field empty on many levels
        assert_eq!(
            record("ivan,282,50,263,"),
            Some(Record {
                moves: 282,
                pushes: None
            })
        );
        assert_eq!(record(""), None);
        assert_eq!(
            record("anonymous,9,0,,"),
            Some(Record {
                moves: 9,
                pushes: None
            })
        );
    }

    #[test]
    fn runs_of_one_are_written_as_a_bare_type() {
        assert_eq!(expand("v,5w,14v").unwrap().len(), 20);
        assert_eq!(expand("3f").unwrap(), vec!['f'; 3]);
    }

    #[test]
    fn unknown_cells_and_bad_runs_are_rejected() {
        assert!(expand("3x").unwrap_err().contains("unknown cell"));
        assert!(expand("0f").unwrap_err().contains("run of 0"));
        assert!(expand("af").unwrap_err().contains("not a run length"));
        assert!(expand(",,").unwrap_err().contains("no cells"));
    }

    #[test]
    fn a_reply_without_rows_is_an_error() {
        let reply = r#"<l id="1" name="x"></l>"#;
        assert!(parse(reply).unwrap_err().contains("holds no rows"));
    }

    #[test]
    fn names_keep_their_non_ascii_text() {
        let reply =
            r#"<l id="1" name="La valse misère" cid="2" cname="цветок" best=""><r>3w</r></l>"#;
        let level = parse(reply).unwrap().unwrap();
        assert_eq!(level.name, "La valse misère");
        assert_eq!(level.collection_name, "цветок");
    }

    #[test]
    fn attributes_are_read_without_their_quotes() {
        let attrs = attributes(r#" id="7" name="a b" best="x,y"  status='0' >"#);
        assert_eq!(
            attrs,
            [
                ("id", "7"),
                ("name", "a b"),
                ("best", "x,y"),
                ("status", "0")
            ]
        );
    }
}
