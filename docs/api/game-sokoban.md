# game-sokoban.com — Level Data Profile

> Reverse-engineered + empirically measured data profile. Data source: `https://game-sokoban.com`  
> ⚠️ `robots.txt` allows ordinary agents but names several AI crawlers — and an agent called
> `sokoban-research` — as `Disallow: /`. See §8 before writing any code against this.

## 1. TL;DR

| Question                               | Answer                                                                    |
| -------------------------------------- | ------------------------------------------------------------------------- |
| Does a level page contain XSB text?    | **No.** The board is a run-length string inside an `<l>` XML element       |
| Where is the board?                    | `div#startLevel > l > r` on the play page, or bare at `?mode=getexactdata` |
| Encoding                               | one `<r>` per row, `{count}{type}` comma-separated, four cell types (§4)  |
| Boxes / player / goals                 | separate flat index lists `<b>` / `<mv>` / `<am>`                         |
| Losslessly convertible to XSB?         | **Yes, 100%** — classic Sokoban only, no mechanism tiles (§5)             |
| Auth / API key needed to read a level? | No                                                                        |
| Rendering                              | Server-side PHP, one `index.php` with a `mode=` switch; canvas game client |
| Official API                           | None — no JSON, no export, no bulk download, no level sitemap             |

Nothing here has to be degraded or excluded: there are four cell types, one box class, one
player, and no doors, ice, rails, magnets or portals. A level is a board plus a start state,
and both arrive in the same 1 KB response.

## 2. Two namespaces on one script

Every page is `https://game-sokoban.com/index.php?mode=…`. Collections come in two kinds, and
the site's own navigation says so — **Catalog** versus **Submitted Collections** — but the
markup of the two is identical and only the `mode` word tells them apart:

| Kind                                                 | Collection                | Level               | Listing                   | Size (2026-11-02)              |
| ---------------------------------------------------- | ------------------------- | ------------------- | ------------------------- | ------------------------------ |
| Site collections — admin-curated, **scored**         | `?mode=catalog&cid=N`     | `?mode=level&lid=N` | `?mode=catalogs&page=N`   | 278 collections, 45 440 levels |
| Submitted collections — player uploads, **unscored** | `?mode=ucollection&cid=N` | `?mode=ulevel&lid=N`| `?mode=ucollections&page=N` | 205 collections, 4 988 levels |

The two id spaces are **independent and overlapping**, so an id on its own is ambiguous:

```
?mode=level&lid=4674          -> "kevin311", collection 61 "Kevin Reilly"
?mode=ulevel&lid=4674         -> "001",      collection 498 "0906ab"
```

Both exist, both are level 4674, and they are different boards. A URL is only complete when it
carries the mode word as well as the id — which is why a fetcher must keep the two apart rather
than normalising to "site + id".

Nothing inside a collection page marks which kind it is: both render the same cards, the same
"most popular" strip and the same "best players" table. The mode word in the URL is the only
signal, and it is also the only thing that decides which table an id is looked up in. The
difference that matters to players — only the curated half counts toward the Champions ranking,
uploads do not — is nowhere in the markup.

## 3. Endpoints

### 3.1 `GET /index.php?mode=getexactdata&lid={id}` ✅ Verified — the real API

Returns the `<l>` element and nothing else: no HTML, no chrome, no script. This is the endpoint
the play page's own "next/previous" buttons use, and it is what a fetcher should read.

```xml
<?xml version="1.0" encoding="UTF-8" ?><l  id="47697" number="43" total_levels="45"
  name="level 43" cid="502" cname="First steps - Advanced" solution=""
  author="Jordi Domenech and others" best="ncrn8,1334,2187,233,344!Luggage,1334,…"
  creation_date="1723881622" tmark="582a61e19915e4378bc7993753649027" best_page="1"
  status="0" comments="0" ><r>20v</r><r>20v</r>…<b>106,143,153,…</b><am>89,90,91,…</am><mv>149</mv></l>
```

| Attribute       | Meaning                                                                 |
| --------------- | ----------------------------------------------------------------------- |
| `id`            | Level id, unique **within its namespace**                               |
| `number`        | 1-based position inside the collection                                  |
| `total_levels`  | Size of the collection                                                  |
| `name`          | Level name, as the author typed it                                      |
| `cid` / `cname` | Collection id and name                                                  |
| `author`        | Author string, free text (`""` for most submitted levels)               |
| `creation_date` | Unix seconds of publication                                             |
| `best`          | First page of the best-results list, `name,moves,playerid,countryid,pushes` separated by `!` — 12 entries; empty when nobody has solved the level |
| `best_page`     | Page count of that list (no way to ask for another page: `page=` is ignored) |
| `status`        | `0` for a visitor; `<moves>:<unixtime>` once *you* have solved it       |
| `solution`      | The visitor's own solution; `sol_arch` their archive ids. Both empty for guests |
| `tmark`         | Opaque fingerprint. It changes between requests — not a content hash    |
| `comments`      | Comment count                                                           |

`ulid={id}` reads the submitted namespace instead. Nothing else changes.

Two failure shapes, both HTTP 200:

- **Missing id** → an empty element: `<l id="" number="1" total_levels="0" name="" …></l>` with no
  rows. Check `id`, not the status code.
- **Missing or non-numeric id** → a zero-byte body.

### 3.2 `GET …&mode=getdata&lid={id}&action=next|previous` ✅ Verified — a cursor, not a bound

Returns the *neighbouring* level's `<l>` — the same payload, no listing page needed. One request
per level, so it saves nothing on volume, but it removes the need to know ids in advance.

> ⚠️ It walks the **whole site**, not the collection. `next` on the last level of collection 502
> returns level 1 of "First steps - Beginner"; `previous` on level 1 returns the last level of an
> unrelated collection. Stop at `number == total_levels`, and check that `cid` has not changed.

`ulid=` + `action=` works the same way for submitted levels.

### 3.3 `GET …?mode=catalog&cid={cid}&page={n}` ✅ Verified — the listing

The only way to enumerate a collection. Cards carry an id, a name and a thumbnail — no board:

```html
<div class="catalog-item1">
  <div class="top1 b-truncated">level 03</div>
  <a href="/index.php?mode=level&amp;lid=47657" class="preview">
    <img src="http://resources.game-sokoban.com/pics/thumb_47657.gif" width="171" height="136">
  </a>
  …
</div>
```

- **8 levels per page, fixed.** The pager offers a per-page `<select>` that posts `&q=N`, but as a
  guest the parameter is ignored (`q=200` and `q=5000` both return 8).
- Page count = `ceil(total_levels / 8)`; the last page is short. Collection 502 (45 levels) has 6
  pages, "Recreation" (1104) has 138.
- ⚠️ **A page past the last one is not empty.** `page=7` on collection 502 (6 pages) answers with
  page 1 again, pager and all — not with a blank page and not with 404. A walk that trusts the page
  number loops forever whenever the level count is a multiple of 8; one that stops when a page adds
  no new id does not.
- ⚠️ Parse `div.catalog-item1`, **not** `href="…lid={id}"`: the "MOST POPULAR LEVELS" strip lower
  down the same page links to levels again. On collection 502 there are 14 level links and 8 cards.
  (Same trap as Let's Logic's showcase strip.)
- `?mode=ucollection&cid={cid}` is the identical page for the submitted namespace.

### 3.4 `GET …?mode=level&lid={id}` ✅ Verified — the play page

The full page (≈15 KB) with the same `<l>` blob inside `<div id="startLevel" class="helper">`
(parsed as XML by the client, `display:none`). It adds a `<title>` of the form
`{collection} :: {level name}`, the best-results panel, a comments link and a published date — all
of it also in §3.1, or derivable from it. **Nothing here justifies the 15× cost.**

A missing level **302**s to `http://www.game-sokoban.com/notfound.html`; a missing submitted
collection does the same, a missing `catalog&cid=` does not (200, empty page).

### 3.5 `GET …?mode=level_info&ulid={id}&view={general|user}` ✅ Verified — a text view, and a trap

A popup (`show_details18` in `/js/functions22.js`) with `Level:`, `Collection:`, `Published:`,
`Created by:` and a `Code:` block that is the board **as text**:

```
     ##### ####   
    ##   ###  #   
    #  #...   #   
#####$##.#.#  ####
#   # # ...# #   #
# $ #.  @  #*  $ #
```

It is the bounding box of the level, one character per cell, padded to a fixed width — genuine
XSB, `@`/`+`/`$`/`*` included. Tempting, because it needs no decoding. But:

- **`v` and `f` both render as a space.** Every void cell — the outside, and the holes 37 of 221
  sampled levels have inside the playfield — comes back as walkable floor (§5.2). The board you
  get is not the board that is played.
- `view=general` reads the official namespace and `view=user` the submitted one; the parameter is
  `ulid` either way, and `lid=` is silently ignored (zero-byte reply).

Use §3.1 and decode it. This endpoint is fine for a human eyeballing a level, not for a fetcher.

### 3.6 Endpoints observed but not needed

```
GET /index.php?mode=catalogs&page=N          All site collections, 10 per page, with totals
GET /index.php?mode=ucollections&page=N      All submitted collections, 10 per page
GET /index.php?mode=personal&p=N             A player: their submitted collection and levels
GET /author/{id}, /authors                   An author's collections, and the author index
GET /index.php?mode=country&cid=N            Leaderboard by country
GET /index.php?mode=champions                Player leaderboard
GET /index.php?mode=newcollections           Newest collections
GET /index.php?mode=popular | recommend | archive | hard_levels | sitemap
GET /index.php?mode=workshop                 The level editor (needs a session)
```

There is no download, no export and no archive of any kind, on any page.

## 4. The `<r>` board encoding

### 4.1 Rows

The board is a list of `<r>` elements, one per row, each a comma-separated run-length encoding:

```
<r>6v,5w,v,4w,4v</r>        six voids, five walls, one void, four walls, four voids
<r>5v,2w,3f,3w,2f,w,4v</r>  … a bare type with no count means one cell
```

| Token | Meaning                                                                 |
| ----- | ----------------------------------------------------------------------- |
| `v`   | **Void** — outside the playfield, or a hole in it. Not walkable, not drawn as wall |
| `w`   | Wall                                                                    |
| `f`   | Floor                                                                   |
| `a`   | Floor with a goal ("aim")                                               |

Those four are the entire alphabet: 221 sampled levels, 42 189 cells, nothing else. Every row has
the same length — the board's width — and there are `height` of them: zero ragged rows in the
sample. (The client calls that width `As` and takes it from the first row alone.)

The site's own parser (`/js5/egame_mz_2022_v3.2.min.js`) confirms the reading and adds nothing:
`"a"` becomes `"fa"`, `"v"` becomes `""`, and only `"f"`/`"fa"` are enterable when moving
(`if(K.AS[pos]=="f"||K.AS[pos]=="fa") return true; else return false;`).

### 4.2 Boxes, goals and the player

Three sibling elements hold the things that stand *on* the board:

```xml
<b>106,143,153,156,163,193,205,224,266,294,314</b>   boxes
<am>89,90,91,109,111,129,130,131,146,153,193</am>    goals
<mv>149</mv>                                         the player
```

Each is a **flat 0-based index**, row-major, in a grid whose width is the **row length**:

```
row = i / width      col = i % width
```

`<am>` is redundant — it lists exactly the cells the rows already mark `a` (221/221 identical).
`<b>` and `<mv>` are the only sources for boxes and the player; the tile layer never encodes them.
Cross-checks that hold in 221/221 levels: every box index lands on `f` or `a`, the player index
lands on `f` or `a`, `len(boxes) == count(a)`, and `am` matches the `a` cells.

> ⚠️ The width for this arithmetic is the **row length**, not the canvas width. The client pads
> every level into a fixed canvas (`G` ∈ {20, 25, 30, 35, 40, 45, 50} columns) and rescales
> indices with `rows*G + col`; 39 of 221 sampled levels are 19 wide and therefore sit in a 20-wide
> canvas. Decode against the row length and the padding never matters.

### 4.3 Worked example — level 47697, "First steps - Advanced" #43

```
<r>20v</r><r>20v</r><r>6v,5w,v,4w,4v</r><r>5v,2w,3f,3w,2f,w,4v</r>…
<b>106,143,153,156,163,193,205,224,266,294,314</b><am>89,…</am><mv>149</mv>
```

20 rows × 20 cells, the level occupying rows 2–17, columns 1–18. Decoded (`v`→` `, `w`→`#`,
`f`→`-`, `a`→`.`):

```
      ##### ####
     ##---###--#
     #--#...---#
 #####-##.#.#--####
 #---#-#-...#-#---#
 #---#.-----#.----#
 #---#-####---##-##
 #---#-#--###.-#-#
 ###---####----#-#
  ##-###--#--#-#-#
  #--#----##-#-#-#
  #----#-----#-#-#
  ###----###-----#
    ###--# ###-#-#
      ####   #---#
             #####
```

11 boxes, 11 goals, one player. The site's own best result for it is 1334 moves / 344 pushes —
`ncrn8,1334,2187,233,344` in the `best` attribute (§3.1).

## 5. Converting to XSB

### 5.1 Mapping

```python
TILE = {'w': '#', 'f': ' ', 'a': '.', 'v': '#'}     # v: see §5.2
```

Then overlay, at each flat index: a box on `a` → `*`, a box elsewhere → `$`, the player on `a` →
`+`, the player elsewhere → `@`. Trim to the bounding box of non-void cells and emit all rows at
the same width.

Four tile types make this the whole story: no other tile exists, no box type exists, no level is
two-player, and no level hides a mechanism behind a token. Unlike Sokoban Online's `modern` format
there is nothing to detect, degrade or exclude.

### 5.2 `v` is not floor

`v` is impassable — the engine only lets the player step onto `f`/`fa` — but it is *drawn* as
background, so it reads as "empty". Mapping it to `' '` silently changes the game:

- **Open boundaries.** 57 of 221 sampled levels have a walkable cell on the bounding-box border,
  i.e. the playfield is bounded by void rather than by wall — exactly the "levels without an outer
  wall" the site is known for. With `v`→`' '` the player and the boxes can walk out of the board
  and back in anywhere.
- **Holes.** 37 of 221 levels have void cells inside the playfield that are not reachable from the
  border — enclosed holes. With `v`→`' '` each becomes a floor cell, and a box can be pushed into
  it.

Mapping `v`→`'#'` closes both cases and preserves playability exactly, at the cost of drawing a
wall where the game draws background. It also rebuilds the implicit boundary that open levels rely
on, so they load as closed boards — which is what most XSB readers assume.

Level 474 ("3 to shift", A1master) is the compact case — six cells wide, two one-cell holes. The
first sits at row 1, column 1, walled in on all four sides by floor and goal cells:

```
ffffvv
fvffff
aaafvf
vvffff
```

Converted, `v`→`'#'`, with the player `@` and the three boxes `**$` overlaid:

```
    ##
 #  @ 
.**$# 
##    
```

Row 1 is floor-then-void: `space` `#` `space` `space` `@` `space`. Map that void to a space
instead and the row becomes six cells of floor and the hole at (1,1) becomes a cell the player may
stand in — which the game refuses. Here it happens to shorten nothing, but the board is no longer
the board, and "happens to" is not a property to build on.

> The popup in §3.5 renders that same level with both holes as spaces — a board the game never had.
> In the sample the two renderings never produced a *different optimal move count* (the extra cells
> are never on a shorter path), so the difference is topological rather than numeric; the engine
> source is what settles it.

### 5.3 Do not trim trailing spaces

Open levels put floor on the last column of the bounding box, so a row can end in spaces that are
real floor (`##    ` above is `wall, wall, floor ×4`). Right-trimming rows — which most editors and
many XSB writers do — deletes floor. Emit every row at full width, and pad with `#` if a consumer
insists on stripping whitespace.

### 5.4 Proof that the decode is right

Two independent checks, in the style of the Let's Logic note:

1. **Optimal solution.** BFS over `(player, boxes)` on the converted board, compared with the
   site's own `best` record. Of the levels small enough to solve exhaustively (≤5 boxes,
   ≤140 cells — 36 of the 221), 19 have a solution and **17 of them reproduce the site's move count
   exactly**: 47655 → 43, 47661 → 121, 39729 → 21, 39736 → 196, 2981 → 5, 4674 → 9, 459 → 59,
   474 → 40, … The other 17 exceeded the search budget, and the remaining 2 are the stale records
   below.
2. **Whole sample.** All 221 levels decode with exactly one player, `len(boxes) == count(a)`,
   every index on a legal cell, no ragged rows, and only four distinct cell types — 221/221, zero
   rejections.

Two levels where BFS disagrees with `best` are **stale records, not decode errors**:

- **364** ("Sasquatch X :: level 004") — both boxes start already on goals, so BFS says 0 moves.
  The site's best says 3, from before the level was edited.
- **573** ("test level for me", Albin) — the top entry is a single guest score of 3 moves, while
  the eleven human entries below it all say 4, and 4 is what BFS finds (the player cannot reach
  the push position in 3). The record predates an edit.

So `best` is a useful oracle but not gospel, especially on small submitted collections.

## 6. Bulk access and cost

There is no bulk path. A collection costs one listing request per 8 levels **plus one per level**:

| Route                     | Requests for 1104 levels | Bytes                          |
| ------------------------- | ------------------------ | ------------------------------ |
| `?mode=catalog` listing   | 138                      | 138 × ~47 KB                   |
| `?mode=getexactdata`      | 1104                     | 1104 × ~1 KB (median 970 B)    |
| `?mode=level` play pages  | 1104                     | 1104 × ~15 KB                  |
| `?mode=level_info` popup  | 1104                     | 1104 × ~1.6 KB, lossy (§3.5)   |

Roughly 1.1 MB per thousand levels through `getexactdata` — about 1.5 % of what the play pages
would cost. There is no `items=` knob on the listing (Let's Logic has one; this site does not),
and no way to ask for several levels at once.

Server behaviour worth knowing: gzip is on (`Vary: Accept-Encoding`), every response carries
`Cache-Control: no-store` (so nothing is cacheable and every fetch is a full round trip), a fresh
`PHPSESSID` is issued on each request, and `mode=getexactdata` returns `text/html` even though the
body is an XML fragment — do not trust `Content-Type`, and decode as UTF-8 (names are not ASCII:
`цветок`, `La valse misère`). No rate-limit headers and no `Crawl-delay` were observed.

**TLS is broken.** The host presents a **self-signed** certificate (issuer equals subject,
`CN=game-sokoban.com`) issued 2021-11-26 and **expired 2022-11-26**, so verified HTTPS cannot
reach the site at all. Plain `http://` answers the same bytes and does not redirect. The fetcher
keeps `https://` — the scheme a user pastes and the one its output records — and turns certificate
verification off for this host's client alone; every other site's client verifies as usual. No
request this tool makes carries a credential and all of the content is public.

## 7. Data profile

Sample: **221 levels from 12 collections** — five site collections (502 "First steps - Advanced" 45,
379 "Recreation" 32, 46 "Spiros sets" 24, 96 "Bugs 1005" 16, 1 "classic" 41 = 158 levels) and seven
submitted ones (104 "A1master" 50, 147 "Albin" 4, 300 "Alexey" 3, 498 "0906ab" 3, 463 "12346" 1,
351 "A.Player" 1, 508 "AA8888" 1 = 63 levels).

- **Alphabet**: `f` 17 052, `w` 15 176, `v` 6 876, `a` 3 085 (bounding-box cells only). Four types,
  no exceptions.
- **Sizes**: bounding box 5×2 … 49×30, median 14×12 (area 10–900 cells). The largest level in the
  sample is 109 boxes.
- **Boxes**: 1–109 per level, median 10, 3 085 in total — exactly the number of goals.
- **Open boundaries** (no outer wall): 57/221 — but **45 of 63 submitted levels (71 %) against 12 of
  158 site levels (8 %)**, and 40 of those 45 are one uploader's collection ("A1master"). On the
  curated side it is already rare; on the upload side it is still the norm.
- **Interior holes**: 37/221 contain void cells unreachable from the border.
- **Void next to floor**: 47/221 — the levels where the `v`→`' '` mistake is visible.
- **Publication dates**: 2008-08-04 → 2025-01-16 (`creation_date`).
- **Unsolved levels**: 4/221 have an empty `best` — all four in submitted collections
  (12346 "shehs", A1master "Atlas 02 fill the bottle (MINI variant)" 45 boxes, "almost Kevin
  Reilly II :: Kevin 955", "Liquid"). None of the 158 sampled site-collection levels lacked a
  solver. This is the split the site is known for: the curated half is cleaned, the uploads are not.
- **Id shape**: within a collection ids are usually contiguous (502 → 47655–47699) but the space is
  shared with every other collection, so they are not enumerable.
- **Names**: `level 43` (site, numbered position), `kevin311` (site, author's own series), free text
  on uploads (`test level for me`, `Sokoban X :: level 004`, Cyrillic titles).

## 8. Compliance

```
User-agent: *
#Disallow: /pics
Disallow: /pics2
Disallow: /pics3
Disallow: /includes
Disallow: /images
Disallow: /img
Disallow: /?mode=guestbook
Disallow: /?mode=login
Disallow: /?mode=join
Disallow: /?mode=personal
Disallow: /?mode=last_activity

User-agent: Amazonbot
Disallow: /
# …then the same two lines, one pair per agent, for:
# bingbot, petalbot, Scrapy, ClaudeBot, GPTBot, Barkrowler, Amzn-SearchBot, msnbot,
# sokoban-research, Baiduspider, YandexBot
```

This is a **blacklist**, not a whitelist — the opposite of Let's Logic. `/index.php?mode=level`,
`?mode=catalog` and `?mode=getexactdata` are all allowed for `*`; what is blocked is the picture
directories and the account pages (`login`, `join`, `personal`, `guestbook`, `last_activity`), none
of which a fetcher needs.

The second block is the part to read carefully. Twelve crawlers are banned outright, and the list is
not generic: besides the usual search and AI bots it names **`sokoban-research`** — an agent that
exists only to harvest sokoban levels. The operator has clearly thought about this specific use and
said no to at least one such agent by name. `ClaudeBot` and `GPTBot` are on the same list.

### What the fetcher does about it

`src/sites/game_sokoban/` reads the site. The decision to fetch a page is the user's and the tool
is a one-off personal archiver rather than a crawler, exactly as for Let's Logic. What it does with
that:

- **No discovery.** Nothing is enumerated or walked: a fetch reads the collection the user names,
  through its listing pages, and stops. No `/catalogs` crawl, no id sweep, no `/authors` pass.
- **One request at a time**, with `--delay` between them (1 s by default), a timeout, and
  `Retry-After` honoured on 429.
- **The cheapest endpoint that is lossless.** `getexactdata` rather than the play page: ~1 KB
  instead of ~15 KB per level, and the same board.
- **Page URLs only.** A collection or level is addressed by the URL it appears in, never by a bare
  id: `?mode=level&lid=4674` and `?mode=ulevel&lid=4674` are different levels (§2), so the mode
  word has to travel with the id. The tool's canonical paths carry it (`level/47697`,
  `ulevel/4674`, `catalog/502`, `ucollection/498`), which is also what `--resume` reads back.
- **A page past the last one is not empty.** The site answers it with the first page again (§3.3),
  so the listing walk ends on a page that adds no new id rather than on an empty one.
- **The warning stays in the README** — in the header and here, not buried in code — because the
  one thing this `robots.txt` says loudly is that someone already tried this at scale and was told
  no.

Level copyrights belong to their authors; do not redistribute.

## 9. The same levels as Let's Logic

The site collections are largely a mirror of Let's Logic, and collection 379 "Recreation" is the
proof: 1104 levels there, 1104 in [Let's Logic collection 632](letslogic.md) §7, and the boards are
identical. Level 1 of 379 (`lid=39705`) decodes to the same walls, boxes, goals and player as Let's
Logic's `88461`, cell for cell.

Consequence for a fetcher: the two sources overlap heavily, so a collection from one can be
deduplicated against the other. The formats differ — Let's Logic stores digits in HTML attributes,
this site stores an RLE XML fragment — but both are plain classic Sokoban, and both convert to XSB
with nothing lost. Submitted collections are the part with no Let's Logic counterpart, and the part
that carries the unsolved and stale levels.
