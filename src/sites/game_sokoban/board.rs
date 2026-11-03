//! Decode a game-sokoban.com board into XSB.
//!
//! The site has four cell types and nothing else (docs/api/game-sokoban.md
//! §4.1): `v` void, `w` wall, `f` floor, `a` floor with a goal. Boxes and the
//! player are not in the tile layer at all — they arrive as flat indices — so
//! the conversion is a four-entry table plus an overlay, and nothing about it
//! can be inexpressible.

use super::level::LevelData;
use crate::xsb;

/// A level's board as XSB, or the reason it is not one.
pub fn to_xsb(level: &LevelData) -> Result<String, String> {
    let (width, height) = level.size();
    if width == 0 || height == 0 {
        return Err("the level declares no size".into());
    }
    if let Some((row, cells)) = level
        .rows
        .iter()
        .enumerate()
        .find(|(_, cells)| cells.len() != width)
    {
        return Err(format!(
            "row {row} holds {} cells, but the first row holds {width}",
            cells.len()
        ));
    }
    let mut grid: Vec<Vec<char>> = level
        .rows
        .iter()
        .map(|row| row.iter().copied().map(tile).collect())
        .collect();

    for &index in &level.boxes {
        let (y, x) = cell(index, width, height)?;
        grid[y][x] = match grid[y][x] {
            '.' => '*',
            ' ' => '$',
            _ => return Err(format!("box {index} stands on a cell that is not floor")),
        };
    }
    let index = level.player.ok_or("the level names no player")?;
    let (y, x) = cell(index, width, height)?;
    grid[y][x] = match grid[y][x] {
        '.' => '+',
        ' ' => '@',
        _ => {
            return Err(format!(
                "the player at {index} stands on a cell that is not floor"
            ));
        }
    };

    let board = render(&grid, &level.rows)?;
    xsb::validate(&board)?;
    Ok(board)
}

/// The board's size without the padding: the bounding box of every cell that is
/// not void. `(0, 0)` for a level that holds no board.
pub fn size(level: &LevelData) -> (usize, usize) {
    match bounds(&level.rows) {
        Some((top, bottom, left, right)) => (right - left + 1, bottom - top + 1),
        None => (0, 0),
    }
}

/// One cell as the character XSB uses for it.
///
/// `v` becomes a wall: it is impassable in the game (the client only lets the
/// player step onto `f`/`fa`) but is drawn as background, so mapping it to a
/// space would open the board's edges and its interior holes (§5.2).
fn tile(cell: char) -> char {
    match cell {
        'v' | 'w' => '#',
        'f' => ' ',
        'a' => '.',
        // Unreachable: `level::parse` rejects anything else.
        _ => '#',
    }
}

/// A flat index as `(row, column)`, against the **row length** rather than the
/// canvas width the client pads the level to (§4.2).
fn cell(index: usize, width: usize, height: usize) -> Result<(usize, usize), String> {
    let (y, x) = (index / width, index % width);
    if y >= height {
        return Err(format!(
            "index {index} lies outside a {width}x{height} board"
        ));
    }
    Ok((y, x))
}

/// Join the rows, cropped to the cells that are not void.
///
/// Rows are **not** right-trimmed: a level without an outer wall puts floor on
/// the last column, so the spaces at the end of a row are cells, not padding
/// (§5.3).
fn render(grid: &[Vec<char>], rows: &[Vec<char>]) -> Result<String, String> {
    let Some((top, bottom, left, right)) = bounds(rows) else {
        return Err("the level holds no board".into());
    };
    Ok(grid[top..=bottom]
        .iter()
        .map(|row| row[left..=right].iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The smallest box that holds every cell which is not void.
fn bounds(rows: &[Vec<char>]) -> Option<(usize, usize, usize, usize)> {
    let (mut top, mut bottom, mut left, mut right) = (usize::MAX, 0, usize::MAX, 0);
    for (y, row) in rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            if *cell == 'v' {
                continue;
            }
            top = top.min(y);
            bottom = bottom.max(y);
            left = left.min(x);
            right = right.max(x);
        }
    }
    (top != usize::MAX).then_some((top, bottom, left, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(rows: &[&str], boxes: &[usize], player: usize) -> LevelData {
        LevelData {
            id: "1".into(),
            number: 1,
            total: 1,
            name: "level".into(),
            collection_id: "1".into(),
            collection_name: "classic".into(),
            author: String::new(),
            record: None,
            created: None,
            rows: rows
                .iter()
                .map(|row| {
                    let mut cells = Vec::new();
                    for token in row.split(',') {
                        let tile = token.chars().next_back().unwrap();
                        let count: usize = token[..token.len() - 1].parse().unwrap_or(1);
                        cells.extend(std::iter::repeat_n(tile, count));
                    }
                    cells
                })
                .collect(),
            boxes: boxes.to_vec(),
            aims: Vec::new(),
            player: Some(player),
        }
    }

    #[test]
    fn the_four_cells_become_xsb() {
        // 6w / w,4f,w / w,f,2a,f,w / 6w — one box on a goal, one on floor, the
        // player beside them, one goal still free.
        let rows = ["6w", "w,4f,w", "w,f,2a,f,w", "6w"];
        let board = to_xsb(&level(&rows, &[7, 14], 13)).unwrap();
        assert_eq!(board, "######\n#$   #\n#@*. #\n######");
        assert_eq!(size(&level(&rows, &[7, 14], 13)), (6, 4));
    }

    #[test]
    fn void_is_cropped_away_and_drawn_as_wall() {
        // The level sits in a 9x5 canvas: void above and below, void either
        // side. Trimming the bounding box is what makes it a board.
        let rows = ["9v", "2v,5w,2v", "2v,w,f,a,f,w,2v", "2v,5w,2v", "9v"];
        let board = to_xsb(&level(&rows, &[22], 21)).unwrap();
        assert_eq!(board, "#####\n#@* #\n#####");
        assert_eq!(size(&level(&rows, &[22], 21)), (5, 3));
    }

    #[test]
    fn an_interior_void_is_a_wall_and_floor_keeps_its_trailing_spaces() {
        // A one-cell hole at row 1, column 3, with floor on three sides — the
        // shape of level 474 (§5.2). As floor it would be a cell to stand in;
        // as a wall it is not. The right-hand column is floor, which is why
        // rows are never right-trimmed (§5.3).
        let board = to_xsb(&level(
            &["v,5w,v", "v,w,f,v,f,f,v", "v,w,a,f,f,f,v", "v,5w,v"],
            &[16],
            17,
        ))
        .unwrap();
        assert_eq!(
            board.lines().collect::<Vec<_>>(),
            ["#####", "# #  ", "#*@  ", "#####"]
        );
    }

    #[test]
    fn indices_use_the_row_length_not_a_padded_canvas() {
        // 19 cells wide, as 39 of the 221 sampled levels are: index 59 is row
        // 3, column 2 — not row 2 of a 20-wide canvas (§4.2).
        let rows = ["19v", "19w", "19w", "w,2f,a,14f,w", "19w", "19v"];
        let board = to_xsb(&level(&rows, &[59], 58)).unwrap();
        let line = board.lines().nth(2).expect("the level's own row");
        assert_eq!(line, format!("#@$.{}#", " ".repeat(14)));
        assert_eq!(line.chars().count(), 19);
        assert_eq!(size(&level(&rows, &[59], 58)), (19, 4));
    }

    #[test]
    fn a_box_on_a_void_cell_is_rejected() {
        let err = to_xsb(&level(&["3w", "w,2f", "3w"], &[0], 4)).unwrap_err();
        assert!(err.contains("not floor"), "{err}");
    }

    #[test]
    fn a_level_without_a_player_is_rejected() {
        let mut level = level(&["3w", "w,2f", "3w"], &[], 4);
        level.player = None;
        assert!(to_xsb(&level).unwrap_err().contains("no player"));
    }

    #[test]
    fn a_ragged_board_is_rejected() {
        let err = to_xsb(&level(&["4w", "3w", "4w"], &[], 5)).unwrap_err();
        assert!(err.contains("row 1 holds 3 cells"), "{err}");
    }

    #[test]
    fn an_index_past_the_last_row_is_rejected() {
        let err = to_xsb(&level(&["3w", "w,f,w", "3w"], &[], 99)).unwrap_err();
        assert!(err.contains("outside"), "{err}");
    }

    #[test]
    fn a_board_xsb_cannot_take_is_rejected_by_the_shared_check() {
        // two boxes, one goal
        let err = to_xsb(&level(&["5w", "w,3f,w", "w,f,a,f,w", "5w"], &[6, 7], 8)).unwrap_err();
        assert!(err.contains("XSB parser rejected"), "{err}");
    }
}
