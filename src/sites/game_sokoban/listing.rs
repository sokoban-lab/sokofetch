//! Read a game-sokoban.com collection page.
//!
//! One page holds at most eight `div.catalog-item1` cards — no board, only an
//! id and a name — inside the site's usual chrome (docs/api/game-sokoban.md
//! §3.3). The two namespaces render the same card, so the `mode` word in the
//! card's link is what tells which table the id belongs to; the caller knows
//! which namespace it asked for, so only the digits are read here.

/// One level as a collection page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The level id, unique within its namespace.
    pub id: u64,
    /// The card's caption: `level 01` on the curated side, the author's own
    /// name on uploads. May be empty.
    pub title: String,
}

/// One collection page: its name and the cards it shows.
#[derive(Debug, Default)]
pub struct Page {
    /// The collection's name, read from the breadcrumb.
    pub name: String,
    pub cards: Vec<Card>,
}

/// The page's name and cards, in document order.
pub fn parse(html: &str) -> Page {
    Page {
        name: name(html),
        cards: cards(html),
    }
}

/// The card marker. Splitting on it keeps the "most popular levels" strip out
/// of the result: that strip links to levels too, but never inside a card.
const CARD: &str = "<div class=\"catalog-item1\">";
/// How a card closes: its own div and the caption's.
const CARD_END: &str = "</div></div>";

fn cards(html: &str) -> Vec<Card> {
    let starts: Vec<usize> = html.match_indices(CARD).map(|(at, _)| at).collect();
    let mut cards = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let next = starts.get(n + 1).copied().unwrap_or(html.len());
        // A card ends with two closing divs; cutting there keeps whatever
        // follows it — the "most popular levels" strip, a footer — out of the
        // block, so a level link down there is never read as this card's.
        let end = html[start..next]
            .find(CARD_END)
            .map_or(next, |at| start + at + CARD_END.len());
        if let Some(card) = card(&html[start..end]) {
            cards.push(card);
        }
    }
    cards
}

/// One card block, or `None` when it carries no level link.
fn card(block: &str) -> Option<Card> {
    Some(Card {
        id: id(block)?,
        title: title(block),
    })
}

/// The level id in the card's link, `?mode=level&lid=47655` or its submitted
/// twin. The page writes the separator as `&amp;`; a link copied out of the
/// markup may carry a bare `&`, so both are accepted.
fn id(block: &str) -> Option<u64> {
    let at = block
        .find("mode=level&amp;lid=")
        .or_else(|| block.find("mode=ulevel&amp;lid="))
        .or_else(|| block.find("mode=level&lid="))
        .or_else(|| block.find("mode=ulevel&lid="))?;
    let rest = &block[at..];
    let start = rest.find("lid=")? + "lid=".len();
    let digits: String = rest[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The caption of the card, `div.top1`.
fn title(block: &str) -> String {
    let Some(at) = block.find("class=\"top1") else {
        return String::new();
    };
    let Some(open) = block[at..].find('>') else {
        return String::new();
    };
    let start = at + open + 1;
    let Some(end) = block[start..].find("</div>") else {
        return String::new();
    };
    text(&block[start..start + end])
}

/// The collection's name: the last crumb of the breadcrumb.
///
/// `Collections » First steps - Advanced` on the curated side and
/// `Submitted collections » 0906ab` on uploads — the uploader's name stands in
/// for the collection's, because that is all the site calls it.
fn name(html: &str) -> String {
    let Some(at) = html.find("<div class=\"breadcrumb\">") else {
        return String::new();
    };
    let start = at + "<div class=\"breadcrumb\">".len();
    let Some(end) = html[start..].find("</div>") else {
        return String::new();
    };
    let crumb = &html[start..start + end];
    // `&#0187;` is the site's `»`, written as a decimal reference.
    let tail = ["&#0187;", "&#187;", "&raquo;", "»"]
        .iter()
        .filter_map(|separator| crumb.rfind(separator).map(|at| at + separator.len()))
        .max()
        .map_or(crumb, |after| &crumb[after..]);
    text(&strip_tags(tail))
}

/// Everything between the tags, as text.
fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in html.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            other if !inside => out.push(other),
            _ => {}
        }
    }
    out
}

/// Collapse the whitespace a page is full of and resolve the entities it writes
/// into names.
fn text(raw: &str) -> String {
    let joined = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    decode(&joined)
}

/// Resolve the character references a name may carry, named or numeric. A `&`
/// that names nothing stays as it is.
fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let decoded = after.find(';').and_then(|end| {
            let entity = &after[1..end];
            let ch = match entity {
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "lt" => Some('<'),
                "gt" => Some('>'),
                _ => reference(entity),
            }?;
            Some((ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `#187` or `#xBB` as the character it names.
fn reference(entity: &str) -> Option<char> {
    let digits = entity.strip_prefix('#')?;
    let code = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => digits.parse().ok()?,
    };
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A curated card, as the site renders it: the caption in `div.top1` and
    /// the id in the preview link.
    const CURATED: &str = "<div class=\"catalog-item1\"><div class=\"top1 b-truncated\">level 01</div><a href=\"/index.php?mode=level&amp;lid=47655\" class=\"preview\"><img src=\"http://resources.game-sokoban.com/pics/thumb_47655.gif\" width=\"171\" height=\"136\" alt=\"preview\"></a><div class=\"bottom1 i-clearfix\"><img src=\"http://resources.game-sokoban.com/images/star10.gif\" class=\"star1\"></div></div>";

    /// An uploaded card: a bare `div.top1` with a `title`, and `ulevel` link.
    const SUBMITTED: &str = "<div class=\"catalog-item1\"><div class=\"top1\" title=\"001\" >001</div><a href=\"/index.php?mode=ulevel&amp;lid=4674\"><img src=\"http://resources.game-sokoban.com/pics/u_thumb_4674.gif\" width=\"171\" height=\"136\" alt=\"preview\" title=\"001\"></a><div class=\"bottom1 i-clearfix\"></div></div>";

    #[test]
    fn a_card_carries_its_id_and_caption() {
        let page = parse(CURATED);
        assert_eq!(page.cards.len(), 1);
        assert_eq!(page.cards[0].id, 47655);
        assert_eq!(page.cards[0].title, "level 01");

        let page = parse(SUBMITTED);
        assert_eq!(page.cards[0].id, 4674);
        assert_eq!(page.cards[0].title, "001");
    }

    #[test]
    fn a_page_yields_its_cards_in_order() {
        let html = format!("{CURATED}{SUBMITTED}");
        let ids: Vec<u64> = parse(&html).cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [47655, 4674]);
    }

    #[test]
    fn the_popular_strip_is_not_a_card() {
        // The strip lower down the page links to levels again; only the cards
        // count (docs/api/game-sokoban.md §3.3).
        let html = format!(
            "{CURATED}<div class=\"most-popular\"><a href=\"/index.php?mode=level&amp;lid=999\">hot</a></div>"
        );
        let ids: Vec<u64> = parse(&html).cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [47655]);
    }

    #[test]
    fn a_card_without_a_level_link_is_not_a_card() {
        assert!(
            parse("<div class=\"catalog-item1\"><div class=\"top1\">x</div></div>")
                .cards
                .is_empty()
        );
        assert!(
            parse("<html><body>nothing here</body></html>")
                .cards
                .is_empty()
        );
    }

    #[test]
    fn the_collection_name_is_the_last_crumb() {
        let html = "<div class=\"breadcrumb\"><a href=\"/index.php?mode=catalogs\">Collections</a> &#0187; First steps - Advanced</div>";
        assert_eq!(parse(html).name, "First steps - Advanced");

        let html = "<div class=\"breadcrumb\"><a href='/index.php?mode=ucollections' >Submitted collections </a>&#0187; <a href=\"/index.php?mode=personal&amp;p=687\">A1master</a></div>";
        assert_eq!(parse(html).name, "A1master");

        assert_eq!(parse("<html></html>").name, "");
    }

    #[test]
    fn entities_in_names_are_resolved() {
        assert_eq!(text("Sokoban &amp; S&#246;hne"), "Sokoban & Söhne");
        assert_eq!(decode("&#187;x"), "»x");
        assert_eq!(decode("a &unknown; b"), "a &unknown; b");
        assert_eq!(text("  level   01 "), "level 01");
    }
}
