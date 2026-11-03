# API notes

One file per level source. Each records how the site stores a board, what it takes to read
it, and what the site's own rules allow — so the fetcher never has to re-derive any of it.

| Source                               | Board on the site                        |
| ------------------------------------ | ---------------------------------------- |
| [sokobanonline.md](sokobanonline.md) | `design` string in a JSON REST API       |
| [letslogic.md](letslogic.md)         | `data-level-map` digit string in HTML    |
| [game-sokoban.md](game-sokoban.md)   | `<r>` run-length rows in an XML fragment |

The three are not equivalent. Sokoban Online's `modern` boards carry rails, ice, doors and
portals that XSB cannot express, so 392 of 459 sampled levels are skipped; Let's Logic only
has eight tile types and converts 1104 of 1104; game-sokoban has four (wall, floor, goal,
void) and converts 221 of 221.

What differs is the cost and the courtesy. Sokoban Online needs one request per level and asks
for a delay; Let's Logic embeds every board in its listing but puts the pages behind a
`robots.txt` whitelist that excludes them (see §8 of its note); game-sokoban allows the pages
but bans a dozen named crawlers — including an agent called `sokoban-research` — and needs one
request per level, with a bare-XML endpoint that costs 1 KB instead of the page's 15 KB (see §3.1
and §8 of its note).

Two of the three also overlap in content: game-sokoban's site collections largely mirror Let's
Logic's, collection for collection and board for board ([game-sokoban.md](game-sokoban.md) §9).
Its submitted collections — player uploads, unscored, and the only place unsolved levels turn up —
have no counterpart anywhere.

Sokoban Online, Let's Logic and game-sokoban are implemented, in `src/sites/sokobanonline/`,
`src/sites/letslogic/` and `src/sites/game_sokoban/`. All three are addressed by **page URL
only**: no site claims a path without a host, so `src/sites/mod.rs` picks a site by matching the
host and no two can want the same input. game-sokoban needs the URL most — its ids mean different
levels in its two collections and only the URL carries the `mode` word that says which one (see
§2 of its note).

## Implementing another site

`src/sites/mod.rs` holds the `Site` trait and the site-neutral data model; `src/main.rs` never
mentions a host, a URL shape, or a board encoding. Adding a site means adding
`src/sites/<name>/` with an `impl Site`, converting its board to XSB and handing it to
`xsb::validate`, registering it in `sites::all`, and writing the note above — in that order.
