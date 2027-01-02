//! Reading chess.com's four-player board (14x14, corners cut off, four coloured armies) from a frame.
//!
//! The board has its own flat art: grey squares (light 218 / dark 173), every piece a coloured fill
//! with a dark outline. So a piece is found as "pixels that differ from the square behind it", its
//! role from the outline's silhouette (matched against `fourp_shapes::SHAPES`, built from the start
//! position with the `fourp_shapes` example) and its owner from the fill colour.
//!
//! Cells use the same numbers as `fishy_engine::fourp` (0 empty, 1 off-board, 2 dead, else
//! `16 * (seat + 1) + role`) so the session can hand the array straight to the rules. Seat 0 is
//! the bottom of the screen; seats go clockwise (left, top, right).

use crate::capture::Frame;
use serde::{Deserialize, Serialize};

pub const N: usize = 14;
const MASK: usize = 16;

pub const EMPTY: u8 = 0;
pub const INVALID: u8 = 1;
pub const DEAD: u8 = 2;

const LIGHT: f32 = 218.0;
const DARK: f32 = 173.0;

/// Board colours in turn order, clockwise on screen: red moves first, then blue, yellow, green.
pub const COLOURS: [[f32; 3]; 4] = [
    [176.0, 69.0, 71.0],   // red
    [82.0, 131.0, 186.0],  // blue
    [185.0, 151.0, 62.0],  // yellow
    [94.0, 143.0, 101.0],  // green
];
pub const COLOUR_NAMES: [&str; 4] = ["red", "blue", "yellow", "green"];

/// Square region of the whole 14x14 grid in frame pixels.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Board4 {
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

impl Board4 {
    pub fn cell(&self) -> f32 {
        self.size / N as f32
    }
}

pub fn valid_cell(x: usize, y: usize) -> bool {
    !((x < 3 || x > 10) && (y < 3 || y > 10))
}

fn px(f: &Frame, x: i64, y: i64) -> [f32; 3] {
    let x = x.clamp(0, f.width as i64 - 1) as usize;
    let y = y.clamp(0, f.height as i64 - 1) as usize;
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i] as f32, f.rgba[i + 1] as f32, f.rgba[i + 2] as f32]
}

fn is_grey_square(c: [f32; 3]) -> bool {
    let spread = c.iter().cloned().fold(f32::MIN, f32::max) - c.iter().cloned().fold(f32::MAX, f32::min);
    spread < 6.0 && ((c[0] - LIGHT).abs() < 7.0 || (c[0] - DARK).abs() < 7.0)
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Find the 14x14 board: the grey squares span exactly the grid, and the four 3x3 corners hold none.
pub fn detect(f: &Frame) -> Option<Board4> {
    let (w, h) = (f.width as usize, f.height as usize);
    if w < 300 || h < 300 {
        return None;
    }
    let step = 2usize;
    // Counts of grey-square pixels per column / row, optionally only inside a window.
    let count = |x_range: (usize, usize), y_range: (usize, usize)| -> (Vec<u32>, Vec<u32>) {
        let mut cols = vec![0u32; w / step + 1];
        let mut rows = vec![0u32; h / step + 1];
        for y in (y_range.0..y_range.1.min(h)).step_by(step) {
            for x in (x_range.0..x_range.1.min(w)).step_by(step) {
                let i = (y * w + x) * 4;
                if is_grey_square([f.rgba[i] as f32, f.rgba[i + 1] as f32, f.rgba[i + 2] as f32]) {
                    cols[x / step] += 1;
                    rows[y / step] += 1;
                }
            }
        }
        (cols, rows)
    };
    // The longest run of lines holding at least `min` grey samples (stray text above or beside the
    // board, a browser title bar, must not stretch the board).
    let span = |v: &[u32], min: u32| -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        let mut start: Option<usize> = None;
        for i in 0..=v.len() {
            let on = i < v.len() && v[i] >= min;
            match (on, start) {
                (true, None) => start = Some(i),
                (false, Some(s0)) => {
                    let run = (s0 * step, i * step);
                    if best.is_none_or(|b| run.1 - run.0 > b.1 - b.0) {
                        best = Some(run);
                    }
                    start = None;
                }
                _ => {}
            }
        }
        best
    };
    let (cols, _) = count((0, w), (0, h));
    let (x0, x1) = span(&cols, 16)?;
    let (_, rows) = count((x0, x1), (0, h));
    let (y0, y1) = span(&rows, ((x1 - x0) / step / 12).max(8) as u32)?;
    let (cols, _) = count((0, w), (y0, y1));
    let (x0, x1) = span(&cols, ((y1 - y0) / step / 12).max(8) as u32)?;
    let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
    if bw < 280.0 || bh < 280.0 || (bw - bh).abs() > 0.04 * bw.max(bh) {
        return None;
    }
    let size = (bw + bh) / 2.0;
    let board = Board4 { x: x0 as f32, y: y0 as f32, size };
    verify(f, &board).then_some(board)
}

/// Why `detect` accepted or refused a frame (for `fourp_check`).
pub fn detect_debug(f: &Frame) -> String {
    let (w, h) = (f.width as usize, f.height as usize);
    let mut cols = vec![0u32; w];
    let mut rows = vec![0u32; h];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            if is_grey_square([f.rgba[i] as f32, f.rgba[i + 1] as f32, f.rgba[i + 2] as f32]) {
                cols[x] += 1;
                rows[y] += 1;
            }
        }
    }
    let first = |v: &[u32], m: u32| v.iter().position(|&c| c >= m);
    let last = |v: &[u32], m: u32| v.iter().rposition(|&c| c >= m);
    format!(
        "grey cols {:?}..{:?} rows {:?}..{:?} (>=30px); any-grey cols {:?}..{:?} rows {:?}..{:?}",
        first(&cols, 30), last(&cols, 30), first(&rows, 30), last(&rows, 30),
        first(&cols, 1), last(&cols, 1), first(&rows, 1), last(&rows, 1)
    )
}

/// Grey squares in the middle of the edges and none in the cut corners.
pub fn verify(f: &Frame, b: &Board4) -> bool {
    let c = b.cell();
    // Share of a cell's pixels that satisfy `test`; cx, cy count cells from the board's top-left.
    let share = |cx: usize, cy: usize, test: &dyn Fn([f32; 3]) -> bool| -> f32 {
        let (mut hit, mut tot) = (0u32, 0u32);
        let (x0, y0) = (b.x + cx as f32 * c, b.y + cy as f32 * c);
        for j in 0..8 {
            for i in 0..8 {
                let (x, y) = (x0 + (i as f32 + 0.5) / 8.0 * c, y0 + (j as f32 + 0.5) / 8.0 * c);
                tot += 1;
                if test(px(f, x as i64, y as i64)) {
                    hit += 1;
                }
            }
        }
        hit as f32 / tot as f32
    };
    let grey_share = |cx: usize, cy: usize| share(cx, cy, &is_grey_square);
    // A square of the board: grey, or a highlighted (tinted) light square, or a piece.
    let bright_share = |cx: usize, cy: usize| share(cx, cy, &|c| c.iter().cloned().fold(f32::MAX, f32::min) > 110.0);
    for &(cx, cy) in &[(1, 1), (12, 1), (1, 12), (12, 12), (0, 0), (13, 13)] {
        if grey_share(cx, cy) > 0.15 {
            return false;
        }
    }
    // The middle of the board and the middle of each edge are bright squares (grey or highlighted).
    let mid = bright_share(6, 6) + bright_share(7, 7) + bright_share(6, 7) + bright_share(7, 6);
    let edges = bright_share(6, 1) + bright_share(1, 6) + bright_share(12, 7) + bright_share(7, 12);
    mid > 2.0 && edges > 1.6

}

/// The square's own colour: the median of its four corner patches.
fn background(f: &Frame, x0: f32, y0: f32, c: f32) -> [f32; 3] {
    let p = (c * 0.10).max(1.0);
    let mut means = Vec::with_capacity(4);
    for &(ox, oy) in &[(0.02, 0.02), (0.88, 0.02), (0.02, 0.88), (0.88, 0.88)] {
        let (mut s, mut n) = ([0.0f32; 3], 0.0);
        let (px0, py0) = (x0 + ox * c, y0 + oy * c);
        let mut j = 0.0;
        while j < p {
            let mut i = 0.0;
            while i < p {
                let v = px(f, (px0 + i) as i64, (py0 + j) as i64);
                for k in 0..3 {
                    s[k] += v[k];
                }
                n += 1.0;
                i += 1.0;
            }
            j += 1.0;
        }
        means.push([s[0] / n, s[1] / n, s[2] / n]);
    }
    let mut out = [0.0f32; 3];
    for k in 0..3 {
        let mut v: Vec<f32> = means.iter().map(|m| m[k]).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        out[k] = (v[1] + v[2]) / 2.0;
    }
    out
}

/// What is in one cell: its silhouette on a 16x16 grid, the fill colour and the square's background.
pub struct CellLook {
    pub mask: [f32; MASK * MASK],
    pub coverage: f32,
    pub fill: Option<[f32; 3]>,
    pub bg: [f32; 3],
}

pub fn look(f: &Frame, b: &Board4, col: usize, row_from_bottom: usize) -> CellLook {
    let c = b.cell();
    let (x0, y0) = (b.x + col as f32 * c, b.y + (N - 1 - row_from_bottom) as f32 * c);
    let bg = background(f, x0, y0, c);
    let mut acc = [0.0f32; MASK * MASK];
    let mut cnt = [0.0f32; MASK * MASK];
    let (lo, hi) = (0.06f32, 0.94f32);
    let n = ((hi - lo) * c).floor().max(8.0) as usize;
    let mut fills: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut piece_px = 0usize;
    for j in 0..n {
        for i in 0..n {
            let fx = lo + (hi - lo) * (i as f32 + 0.5) / n as f32;
            let fy = lo + (hi - lo) * (j as f32 + 0.5) / n as f32;
            let v = px(f, (x0 + fx * c) as i64, (y0 + fy * c) as i64);
            let on = dist(v, bg) > 38.0;
            let (mi, mj) = (
                (((fx - lo) / (hi - lo)) * MASK as f32) as usize,
                (((fy - lo) / (hi - lo)) * MASK as f32) as usize,
            );
            let k = mj.min(MASK - 1) * MASK + mi.min(MASK - 1);
            cnt[k] += 1.0;
            if on {
                acc[k] += 1.0;
                piece_px += 1;
                let lum = 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2];
                if lum > 70.0 {
                    for q in 0..3 {
                        fills[q].push(v[q]);
                    }
                }
            }
        }
    }
    let mut mask = [0.0f32; MASK * MASK];
    for k in 0..MASK * MASK {
        if cnt[k] > 0.0 {
            mask[k] = acc[k] / cnt[k];
        }
    }
    let coverage = piece_px as f32 / (n * n) as f32;
    let fill = if fills[0].len() >= 12 {
        let med = |v: &mut Vec<f32>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[v.len() / 2]
        };
        Some([med(&mut fills[0]), med(&mut fills[1]), med(&mut fills[2])])
    } else {
        None
    };
    CellLook { mask, coverage, fill, bg }
}

fn ncc(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..a.len() {
        let (x, y) = (a[i] - ma, b[i] - mb);
        num += x * y;
        da += x * x;
        db += y * y;
    }
    if da < 1e-6 || db < 1e-6 {
        0.0
    } else {
        num / (da.sqrt() * db.sqrt())
    }
}

/// Role 1..=6 (pawn, knight, bishop, rook, queen, king) and the match strength.
pub fn classify_shape(mask: &[f32; MASK * MASK]) -> Option<(u8, f32)> {
    let mut best = (0u8, -1.0f32);
    let mut second = -1.0f32;
    for (r, shape) in crate::fourp_shapes::SHAPES.iter().enumerate() {
        let t: Vec<f32> = shape.iter().map(|&v| v as f32 / 255.0).collect();
        let s = ncc(mask, &t);
        if s > best.1 {
            second = best.1;
            best = (r as u8 + 1, s);
        } else if s > second {
            second = s;
        }
    }
    (best.1 >= 0.62 && best.1 - second >= 0.015).then_some(best)
}

/// Which army a fill colour belongs to (index into `COLOURS`), or `None` for grey (dead) or unknown.
pub fn classify_colour(fill: [f32; 3]) -> Option<usize> {
    let mut best = (0usize, f32::MAX);
    for (i, c) in COLOURS.iter().enumerate() {
        let d = dist(fill, *c);
        if d < best.1 {
            best = (i, d);
        }
    }
    (best.1 < 60.0).then_some(best.0)
}

fn is_grey_fill(fill: [f32; 3]) -> bool {
    let mx = fill.iter().cloned().fold(f32::MIN, f32::max);
    let mn = fill.iter().cloned().fold(f32::MAX, f32::min);
    mx - mn < 22.0
}

/// The player to move: the lit clock. chess.com dims the clocks of everyone else. The four clocks sit
/// in the cut corners: bottom-right is the bottom player, then clockwise (bottom-left, top-left,
/// top-right).
pub fn clock_to_move(f: &Frame, b: &Board4) -> Option<usize> {
    let c = b.cell();
    // (x, y) in cells from the board's top-left, at the left edge of each clock box.
    let spots = [(11.16f32, 11.42f32), (0.66, 11.42), (0.66, 2.58), (11.16, 2.58)];
    let mut level = [0.0f32; 4];
    for (seat, (cx, cy)) in spots.iter().enumerate() {
        let (x0, y0) = (b.x + cx * c, b.y + cy * c);
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        let span = (c * 0.05).max(1.0);
        let mut j = -span;
        while j <= span {
            let mut i = -span;
            while i <= span {
                let v = px(f, (x0 + i) as i64, (y0 + j) as i64);
                sum += v.iter().cloned().fold(0.0, f32::max);
                n += 1.0;
                i += 1.0;
            }
            j += 1.0;
        }
        level[seat] = sum / n;
    }
    // Every clock must be a coloured box (not page background) to count.
    if level.iter().any(|&l| l < 60.0) {
        return None;
    }
    let (best, top) = level.iter().enumerate().fold((0, 0.0f32), |a, (i, &l)| if l > a.1 { (i, l) } else { a });
    let second = level.iter().enumerate().filter(|(i, _)| *i != best).map(|(_, &l)| l).fold(0.0, f32::max);
    (top - second >= 18.0).then_some(best)
}

/// A reading of the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Read4 {
    /// 196 cells, `y * 14 + x` with y counted from the bottom; encoding as in the module docs.
    pub cells: Vec<u8>,
    /// Seat (0 = bottom) of the army that moves first: red.
    pub red_seat: usize,
    /// Seat of the player whose squares are highlighted (the last mover), if any.
    pub last_mover: Option<usize>,
    /// Highlighted squares `y * 14 + x`.
    pub highlighted: Vec<usize>,
    /// Pieces found, and how many of them could not be named.
    pub pieces: usize,
    pub unknown: usize,
    /// Colour index of the bottom army.
    pub bottom_colour: usize,
    /// Seat whose clock is lit (the player to move), when one stands out from the others.
    pub to_move: Option<usize>,
}

/// Read every square.
pub fn read(f: &Frame, b: &Board4) -> Read4 {
    // First pass: shape, colour and highlight for each valid cell.
    struct Raw {
        role: u8,
        colour: Option<usize>,
        grey: bool,
    }
    let mut raw: Vec<Option<Raw>> = (0..N * N).map(|_| None).collect();
    let mut highlighted = Vec::new();
    let mut tint: Vec<usize> = Vec::new();
    let mut pieces = 0usize;
    let mut unknown = 0usize;
    let mut empty = vec![false; N * N];
    for y in 0..N {
        for x in 0..N {
            if !valid_cell(x, y) {
                continue;
            }
            let l = look(f, b, x, y);
            let i = y * N + x;
            if !is_grey_square(l.bg)
                && dist(l.bg, [LIGHT; 3]) > 12.0
                && dist(l.bg, [DARK; 3]) > 12.0
                && l.bg.iter().cloned().fold(f32::MAX, f32::min) > 110.0
            {
                highlighted.push(i);
                // Which army's tint is it? Mix each colour into the light square and compare.
                let mut best = (0usize, f32::MAX);
                for (k, c) in COLOURS.iter().enumerate() {
                    let mixed = [
                        LIGHT * 0.45 + c[0] * 0.55,
                        LIGHT * 0.45 + c[1] * 0.55,
                        LIGHT * 0.45 + c[2] * 0.55,
                    ];
                    let mixed_dark = [
                        DARK * 0.45 + c[0] * 0.55,
                        DARK * 0.45 + c[1] * 0.55,
                        DARK * 0.45 + c[2] * 0.55,
                    ];
                    let d = dist(l.bg, mixed).min(dist(l.bg, mixed_dark));
                    if d < best.1 {
                        best = (k, d);
                    }
                }
                if best.1 < 60.0 {
                    tint.push(best.0);
                }
            }
            if l.coverage < 0.05 {
                empty[i] = true;
                continue;
            }
            pieces += 1;
            let Some((role, _)) = classify_shape(&l.mask) else {
                unknown += 1;
                continue;
            };
            let (colour, grey) = match l.fill {
                Some(c) if is_grey_fill(c) => (None, true),
                Some(c) => (classify_colour(c), false),
                None => (None, false),
            };
            if colour.is_none() && !grey {
                unknown += 1;
                continue;
            }
            raw[i] = Some(Raw { role, colour, grey });
        }
    }

    // Which army sits at the bottom? Try the four rotations and keep the one that agrees best
    // with "each side's three outer lines are mostly its own army".
    let zone = |x: usize, y: usize| -> Option<usize> {
        if (3..=10).contains(&x) && y <= 2 {
            Some(0)
        } else if x <= 2 && (3..=10).contains(&y) {
            Some(1)
        } else if (3..=10).contains(&x) && y >= 11 {
            Some(2)
        } else if x >= 11 && (3..=10).contains(&y) {
            Some(3)
        } else {
            None
        }
    };
    let mut score = [0i32; 4];
    for y in 0..N {
        for x in 0..N {
            let (Some(z), Some(r)) = (zone(x, y), raw[y * N + x].as_ref()) else { continue };
            let Some(c) = r.colour else { continue };
            for rot in 0..4 {
                // Army at the bottom is colour `rot`; the zone `z` then holds colour (rot + z) % 4.
                if (rot + z) % 4 == c {
                    score[rot] += 1;
                }
            }
        }
    }
    let bottom_colour = (0..4).max_by_key(|&r| score[r]).unwrap_or(0);
    let seat_of_colour = |c: usize| (c + 4 - bottom_colour) % 4;

    let mut cells = vec![INVALID; N * N];
    for y in 0..N {
        for x in 0..N {
            if !valid_cell(x, y) {
                continue;
            }
            let i = y * N + x;
            cells[i] = match &raw[i] {
                _ if empty[i] => EMPTY,
                None => EMPTY,
                Some(r) if r.grey => DEAD,
                Some(r) => 16 * (seat_of_colour(r.colour.unwrap()) as u8 + 1) + r.role,
            };
        }
    }
    // A player who resigned, timed out or was mated has every piece turned grey except the king,
    // which stays in colour. A colour with only its king left while grey pieces litter the board
    // is out of the game: count its king as dead too.
    let grey = cells.iter().filter(|&&c| c == DEAD).count();
    if grey >= 6 {
        for seat in 0..4u8 {
            let mine: Vec<usize> = (0..N * N).filter(|&i| cells[i] >= 16 && cells[i] / 16 == seat + 1).collect();
            if mine.len() == 1 && cells[mine[0]] % 16 == 6 {
                cells[mine[0]] = DEAD;
            }
        }
    }
    let last_mover = {
        let mut counts = [0usize; 4];
        for &t in &tint {
            counts[t] += 1;
        }
        let (c, n) = counts.iter().enumerate().max_by_key(|(_, n)| **n).map(|(c, n)| (c, *n)).unwrap();
        (n > 0).then(|| seat_of_colour(c))
    };
    Read4 {
        cells,
        red_seat: seat_of_colour(0),
        last_mover,
        highlighted,
        pieces,
        unknown,
        bottom_colour,
        to_move: clock_to_move(f, b),
    }
}

/// `read` of every piece's silhouette by position, for building the shape table.
pub fn shape_samples(f: &Frame, b: &Board4) -> Vec<(u8, [f32; MASK * MASK])> {
    // Start-position layout per side, see `fishy_engine::fourp::Position::start`.
    let back = [4u8, 2, 3, 5, 6, 3, 2, 4]; // rook knight bishop queen king bishop knight rook (bottom)
    let back_side = [4u8, 2, 3, 6, 5, 3, 2, 4];
    let mut out = Vec::new();
    for k in 0..8usize {
        let a = 3 + k;
        for (x, y, role) in [
            (a, 0, back[k]),
            (a, 1, 1),
            (a, 13, back_side[k]),
            (a, 12, 1),
            (0, a, back_side[k]),
            (1, a, 1),
            (13, a, back[k]),
            (12, a, 1),
        ] {
            out.push((role, look(f, b, x, y).mask));
        }
    }
    out
}

pub fn mask_len() -> usize {
    MASK * MASK
}
