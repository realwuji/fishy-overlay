//! Crazyhouse pockets: the pieces each side holds, read from the strip left of the board.
//!
//! chess.com draws each pocket as a dark panel beside the board: one icon per piece type,
//! stacked, with a small count badge on types held more than once. The opponent's pocket hangs
//! from the top edge of the board, the player's from the bottom edge.
//!
//! The icons are the board's own artwork at roughly half size, so they are classified by the
//! board recogniser: each icon is resampled to board scale and laid on a light-square
//! background. Counts are not read from the badge digit (its font is not a piece set); a
//! badge only says "more than one", and the number follows from material: every piece is
//! either on the board or in a pocket, so the two pockets hold `32 - pieces on the board`.

use crate::capture::Frame;
use crate::detect::BoardRect;
use crate::recognize::{Orientation, Recognizer};

/// Pocket icons are drawn at about this fraction of the size of a piece on the board.
const ICON_SCALE: f32 = 0.52;
/// Colour distance from the panel background that counts as drawing.
const INK: f32 = 42.0;

type Rgb = [f32; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Blob {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    area: i32,
}

impl Blob {
    fn w(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> i32 {
        self.y1 - self.y0 + 1
    }
    fn cx(&self) -> f32 {
        (self.x0 + self.x1) as f32 / 2.0
    }
    fn cy(&self) -> f32 {
        (self.y0 + self.y1) as f32 / 2.0
    }
}

fn px(frame: &Frame, x: i32, y: i32) -> Rgb {
    let x = x.clamp(0, frame.width as i32 - 1) as usize;
    let y = y.clamp(0, frame.height as i32 - 1) as usize;
    let i = (y * frame.width as usize + x) * 4;
    [frame.rgba[i] as f32, frame.rgba[i + 1] as f32, frame.rgba[i + 2] as f32]
}

fn dist(a: Rgb, b: Rgb) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn median_colour(samples: &mut [Rgb]) -> Rgb {
    let mut out = [0.0; 3];
    for k in 0..3 {
        let mut v: Vec<f32> = samples.iter().map(|p| p[k]).collect();
        v.sort_by(f32::total_cmp);
        out[k] = v[v.len() / 2];
    }
    out
}

/// Connected components (8-neighbourhood) of `ink` in a `w` x `h` grid.
fn components(ink: &[bool], w: i32, h: i32) -> Vec<Blob> {
    let mut seen = vec![false; ink.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..ink.len() {
        if !ink[start] || seen[start] {
            continue;
        }
        let (sx, sy) = (start as i32 % w, start as i32 / w);
        let mut b = Blob { x0: sx, y0: sy, x1: sx, y1: sy, area: 0 };
        seen[start] = true;
        stack.push((sx, sy));
        while let Some((x, y)) = stack.pop() {
            b.area += 1;
            b.x0 = b.x0.min(x);
            b.x1 = b.x1.max(x);
            b.y0 = b.y0.min(y);
            b.y1 = b.y1.max(y);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    let ni = (ny * w + nx) as usize;
                    if ink[ni] && !seen[ni] {
                        seen[ni] = true;
                        stack.push((nx, ny));
                    }
                }
            }
        }
        out.push(b);
    }
    out
}

/// Merge blobs whose boxes touch or lie within `gap` pixels (a piece drawn in several parts).
fn merge(mut blobs: Vec<Blob>, gap: i32) -> Vec<Blob> {
    loop {
        let mut merged = false;
        'outer: for i in 0..blobs.len() {
            for j in i + 1..blobs.len() {
                let (a, b) = (blobs[i], blobs[j]);
                if a.x0 - gap <= b.x1 && b.x0 - gap <= a.x1 && a.y0 - gap <= b.y1 && b.y0 - gap <= a.y1 {
                    blobs[i] = Blob {
                        x0: a.x0.min(b.x0),
                        y0: a.y0.min(b.y0),
                        x1: a.x1.max(b.x1),
                        y1: a.y1.max(b.y1),
                        area: a.area + b.area,
                    };
                    blobs.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            return blobs;
        }
    }
}

/// Resample the part of the frame around (`cx`, `cy`) that is `side` pixels wide to `n` x `n`
/// cells, painting everything that is panel background with `paper`.
fn icon_patch(frame: &Frame, cx: f32, cy: f32, side: f32, panel: Rgb, paper: Rgb, n: usize) -> Vec<Rgb> {
    let mut out = Vec::with_capacity(n * n);
    let cell = side / n as f32;
    for j in 0..n {
        for i in 0..n {
            let x = cx - side / 2.0 + (i as f32 + 0.5) * cell;
            let y = cy - side / 2.0 + (j as f32 + 0.5) * cell;
            let mut sum = [0.0f32; 3];
            let mut k = 0.0;
            let steps = (cell.ceil() as i32).max(1);
            for sy in 0..steps {
                for sx in 0..steps {
                    let p = px(
                        frame,
                        (x - cell / 2.0 + (sx as f32 + 0.5) * cell / steps as f32) as i32,
                        (y - cell / 2.0 + (sy as f32 + 0.5) * cell / steps as f32) as i32,
                    );
                    for c in 0..3 {
                        sum[c] += p[c];
                    }
                    k += 1.0;
                }
            }
            let p = [sum[0] / k, sum[1] / k, sum[2] / k];
            // Blend towards the paper by how much of the pixel is panel.
            let d = dist(p, panel);
            let a = (d / INK).clamp(0.0, 1.0);
            out.push([
                paper[0] + (p[0] - paper[0]) * a,
                paper[1] + (p[1] - paper[1]) * a,
                paper[2] + (p[2] - paper[2]) * a,
            ]);
        }
    }
    out
}

/// One icon found in a pocket.
#[derive(Debug, Clone, PartialEq)]
pub struct PocketIcon {
    /// Owner is White.
    pub white: bool,
    /// Piece letter as on the board ('Q', 'n', ...).
    pub piece: char,
    /// How many are held: 1 without a badge, the badge digit with one (`None` when unreadable).
    pub count: Option<u8>,
}

/// Glyph templates (8 x 12 grey cells) for the digits 2..=9 in a bold sans-serif.
const DIGITS: [[u8; 96]; 8] = [
    [0, 15, 157, 243, 254, 207, 71, 0, 0, 188, 255, 255, 255, 255, 250, 58, 73, 255, 252, 95, 56, 214, 255, 175, 148, 255, 180, 0, 0, 99, 255, 217, 156, 228, 124, 0, 0, 110, 255, 207, 0, 0, 0, 0, 41, 229, 255, 128, 0, 0, 0, 84, 241, 255, 199, 7, 0, 1, 131, 254, 255, 169, 12, 0, 0, 143, 255, 252, 115, 0, 0, 0, 72, 254, 255, 110, 8, 8, 8, 7, 186, 255, 255, 255, 255, 255, 255, 238, 237, 255, 255, 255, 255, 255, 255, 239],
    [0, 28, 177, 249, 250, 188, 44, 0, 8, 214, 255, 255, 255, 255, 236, 26, 107, 255, 225, 43, 41, 212, 255, 124, 171, 255, 134, 0, 0, 138, 255, 142, 8, 13, 6, 15, 58, 224, 255, 80, 0, 0, 0, 189, 255, 255, 178, 0, 0, 0, 0, 109, 174, 251, 255, 124, 55, 55, 12, 0, 0, 126, 255, 228, 246, 255, 84, 0, 0, 91, 255, 243, 183, 255, 209, 29, 27, 203, 255, 193, 51, 247, 255, 255, 255, 255, 252, 67, 0, 55, 178, 230, 232, 182, 64, 0],
    [0, 0, 0, 0, 161, 240, 148, 0, 0, 0, 0, 77, 254, 255, 157, 0, 0, 0, 15, 228, 255, 255, 157, 0, 0, 0, 154, 255, 207, 255, 157, 0, 0, 66, 254, 177, 123, 255, 157, 0, 12, 221, 239, 26, 123, 255, 157, 0, 164, 255, 100, 0, 123, 255, 157, 0, 255, 252, 185, 185, 218, 255, 228, 185, 255, 255, 255, 255, 255, 255, 255, 255, 93, 93, 93, 93, 171, 255, 193, 92, 0, 0, 0, 0, 123, 255, 157, 0, 0, 0, 0, 0, 123, 255, 157, 0],
    [0, 144, 240, 240, 240, 240, 240, 98, 0, 191, 255, 255, 255, 255, 255, 105, 0, 231, 252, 42, 37, 37, 37, 15, 22, 254, 218, 10, 49, 28, 0, 0, 70, 255, 223, 236, 255, 254, 162, 4, 116, 255, 255, 198, 202, 255, 255, 113, 97, 161, 111, 0, 0, 159, 255, 207, 0, 0, 0, 0, 0, 67, 255, 244, 197, 202, 82, 0, 0, 90, 255, 231, 202, 255, 211, 28, 33, 214, 255, 163, 66, 250, 255, 255, 255, 255, 241, 37, 0, 61, 180, 230, 232, 175, 45, 0],
    [0, 2, 133, 239, 254, 212, 72, 0, 0, 141, 255, 252, 241, 255, 249, 46, 49, 252, 246, 52, 4, 176, 255, 154, 151, 255, 159, 0, 0, 22, 58, 42, 209, 255, 135, 191, 248, 217, 86, 0, 239, 255, 249, 238, 224, 255, 253, 81, 241, 255, 223, 16, 1, 178, 255, 195, 221, 255, 143, 0, 0, 85, 255, 233, 173, 255, 154, 0, 0, 89, 255, 222, 82, 255, 243, 58, 23, 207, 255, 160, 1, 192, 255, 255, 255, 255, 246, 41, 0, 14, 150, 225, 234, 185, 54, 0],
    [226, 240, 240, 240, 240, 240, 240, 240, 241, 255, 255, 255, 255, 255, 255, 255, 97, 103, 103, 103, 103, 208, 255, 199, 0, 0, 0, 0, 73, 253, 238, 27, 0, 0, 0, 10, 226, 255, 100, 0, 0, 0, 0, 111, 255, 217, 3, 0, 0, 0, 1, 219, 255, 110, 0, 0, 0, 0, 65, 255, 252, 23, 0, 0, 0, 0, 153, 255, 202, 0, 0, 0, 0, 0, 222, 255, 145, 0, 0, 0, 0, 20, 254, 255, 103, 0, 0, 0, 0, 57, 255, 255, 77, 0, 0, 0],
    [0, 40, 183, 249, 252, 197, 52, 0, 19, 232, 255, 247, 241, 255, 241, 31, 108, 255, 201, 15, 5, 176, 255, 130, 121, 255, 134, 0, 0, 112, 255, 143, 54, 253, 226, 65, 54, 211, 254, 70, 0, 146, 255, 255, 255, 255, 167, 1, 105, 255, 248, 148, 141, 244, 255, 131, 214, 255, 114, 0, 0, 98, 255, 237, 237, 255, 76, 0, 0, 52, 255, 254, 198, 255, 188, 8, 2, 160, 255, 219, 78, 253, 255, 237, 230, 255, 254, 94, 0, 71, 183, 231, 233, 187, 79, 0],
    [0, 40, 189, 252, 249, 175, 21, 0, 25, 232, 255, 255, 255, 255, 204, 4, 157, 255, 218, 41, 52, 230, 255, 96, 229, 255, 111, 0, 0, 129, 255, 175, 240, 255, 106, 0, 0, 118, 255, 215, 194, 255, 199, 9, 15, 208, 255, 234, 68, 252, 255, 240, 244, 251, 255, 232, 0, 83, 224, 255, 216, 132, 255, 208, 52, 70, 33, 7, 0, 138, 255, 154, 149, 255, 197, 6, 34, 239, 255, 62, 38, 245, 255, 232, 245, 255, 175, 0, 0, 59, 188, 235, 223, 140, 8, 0],
];


/// Read the badge digit inside the frame box (`x0`..=`x1`, `y0`..=`y1`).
fn read_digit(frame: &Frame, x0: i32, y0: i32, x1: i32, y1: i32) -> Option<u8> {
    let (w, h) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    if w < 3.0 || h < 5.0 || w > 2.0 * h {
        return None;
    }
    let mut cells = [0f32; 96];
    for j in 0..12 {
        for i in 0..8 {
            let xa = x0 + (w * i as f32 / 8.0) as i32;
            let xb = (x0 + (w * (i + 1) as f32 / 8.0) as i32).max(xa + 1);
            let ya = y0 + (h * j as f32 / 12.0) as i32;
            let yb = (y0 + (h * (j + 1) as f32 / 12.0) as i32).max(ya + 1);
            let (mut sum, mut n) = (0.0, 0.0);
            for y in ya..yb {
                for x in xa..xb {
                    let p = px(frame, x, y);
                    sum += (p[0] + p[1] + p[2]) / 3.0;
                    n += 1.0;
                }
            }
            cells[j * 8 + i] = sum / n;
        }
    }
    let norm = |v: &[f32]| -> Vec<f32> {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        let d: Vec<f32> = v.iter().map(|x| x - m).collect();
        let l = d.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
        d.iter().map(|x| x / l).collect()
    };
    let a = norm(&cells);
    let mut scored: Vec<(f32, u8)> = DIGITS
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let tv: Vec<f32> = t.iter().map(|&c| c as f32).collect();
            let b = norm(&tv);
            (a.iter().zip(&b).map(|(x, y)| x * y).sum::<f32>(), k as u8 + 2)
        })
        .collect();
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
    if std::env::var_os("FISHY_POCKET_DEBUG").is_some() {
        eprintln!("digit scores {:?}", &scored[..3]);
    }
    (scored[0].0 >= 0.6 && scored[0].0 - scored[1].0 >= 0.04).then_some(scored[0].1)
}

/// Find and classify the icons in the strip left of the board. `None` when the board has no
/// room on its left (no pocket can be seen).
pub fn read_icons(
    frame: &Frame,
    rect: &BoardRect,
    orientation: Orientation,
    recognizer: &Recognizer,
) -> Option<Vec<PocketIcon>> {
    let sq = rect.size / 8.0;
    let x1 = (rect.x - 0.02 * sq) as i32;
    let x0 = ((rect.x - 0.95 * sq) as i32).max(0);
    if x1 - x0 < (0.5 * sq) as i32 {
        return None;
    }
    let (y0, y1) = (rect.y as i32, (rect.y + rect.size) as i32);
    let (w, h) = (x1 - x0, y1 - y0);
    if w < 8 || h < 8 {
        return None;
    }
    // Panel background: the commonest colour of the strip, taken as the median of a sparse grid.
    let mut samples: Vec<Rgb> = Vec::new();
    for y in (y0..y1).step_by(4) {
        for x in (x0..x1).step_by(4) {
            samples.push(px(frame, x, y));
        }
    }
    let panel = median_colour(&mut samples);
    // Only a dark panel is a pocket: this keeps a light page from being read as drawings.
    if panel.iter().sum::<f32>() / 3.0 > 90.0 {
        return None;
    }
    let mut ink = vec![false; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            ink[(y * w + x) as usize] = dist(px(frame, x0 + x, y0 + y), panel) > INK;
        }
    }
    let min_area = ((0.0004 * sq * sq) as i32).max(6);
    let all: Vec<Blob> = components(&ink, w, h).into_iter().filter(|b| b.area >= min_area).collect();
    // Icons: tall shapes, with the parts of one piece joined. A count digit may touch the piece,
    // so each shape is shrunk by one pixel to find the piece's body; ink beyond the body at its
    // lower right is the digit.
    let seeds: Vec<Blob> = all.iter().copied().filter(|b| b.h() as f32 >= 0.2 * sq).collect();
    let shapes: Vec<Blob> = merge(seeds, ((0.03 * sq) as i32).max(1))
        .into_iter()
        .filter(|b| b.h() as f32 >= 0.28 * sq && b.w() as f32 >= 0.2 * sq)
        .collect();
    let at = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && ink[(y * w + x) as usize];
    let solid = |x: i32, y: i32| (-1..=1).all(|dy| (-1..=1).all(|dx| at(x + dx, y + dy)));
    // (body box, count)
    let mut icons: Vec<(Blob, Option<u8>)> = Vec::new();
    for s in &shapes {
        let mut body: Option<Blob> = None;
        for y in s.y0..=s.y1 {
            for x in s.x0..=s.x1 {
                if solid(x, y) {
                    let b = body.get_or_insert(Blob { x0: x, y0: y, x1: x, y1: y, area: 0 });
                    b.x0 = b.x0.min(x);
                    b.x1 = b.x1.max(x);
                    b.y0 = b.y0.min(y);
                    b.y1 = b.y1.max(y);
                }
            }
        }
        let Some(body) = body else { continue };
        // The body is the biggest solid part; digit strokes are thinner than three pixels.
        let body = Blob { x0: body.x0 - 1, y0: body.y0 - 1, x1: body.x1 + 1, y1: body.y1 + 1, area: s.area };
        let mid = (body.y0 + body.y1) / 2;
        let mut stray = 0;
        let mut digit: Option<Blob> = None;
        for y in mid..=s.y1 {
            for x in (body.x1 + 1)..=s.x1 {
                if at(x, y) {
                    stray += 1;
                    let d = digit.get_or_insert(Blob { x0: x, y0: y, x1: x, y1: y, area: 0 });
                    d.x0 = d.x0.min(x);
                    d.x1 = d.x1.max(x);
                    d.y0 = d.y0.min(y);
                    d.y1 = d.y1.max(y);
                }
            }
        }
        let count = match digit {
            Some(d) if stray as f32 >= 0.003 * sq * sq => read_digit(frame, x0 + d.x0, y0 + d.y0, x0 + d.x1, y0 + d.y1),
            _ => Some(1),
        };
        icons.push((body, count));
    }
    if std::env::var_os("FISHY_POCKET_DEBUG").is_some() {
        eprintln!("panel {panel:?} sq {sq} strip {x0}..{x1} shapes {shapes:?} icons {icons:?}");
    }
    if icons.is_empty() {
        return Some(Vec::new());
    }
    // Light square colour (a corner of the board, which has no piece).
    let paper = px(frame, (rect.x + 0.05 * sq) as i32, (rect.y + 0.05 * sq) as i32);
    let mid = (y0 + y1) as f32 / 2.0;
    let top_is_white = orientation == Orientation::Black;
    let mut out = Vec::new();
    for (ic, count) in &icons {
        let white = if ic.cy() + y0 as f32 > mid { !top_is_white } else { top_is_white };
        let patch = icon_patch(frame, ic.cx() + x0 as f32, ic.cy() + y0 as f32, ICON_SCALE * sq, panel, paper, 32);
        let (ch, _) = recognizer.classify_icon(&patch);
        let ok = ch.is_ascii_alphabetic() && !ch.eq_ignore_ascii_case(&'k') && ch.is_ascii_uppercase() == white;
        if !ok {
            return None;
        }
        out.push(PocketIcon { white, piece: ch, count: *count });
    }
    Some(out)
}

/// Pocket contents as FEN pocket letters ("QBBp"). `None` when a count cannot be read.
pub fn pocket_letters(icons: &[PocketIcon]) -> Option<String> {
    let mut s = String::new();
    for ic in icons {
        for _ in 0..ic.count? {
            s.push(ic.piece);
        }
    }
    Some(s)
}

/// Pockets as FEN letters, read from the screen (`Some("")` is "both empty").
pub fn read_pockets(
    frame: &Frame,
    rect: &BoardRect,
    orientation: Orientation,
    recognizer: &Recognizer,
) -> Option<String> {
    let icons = read_icons(frame, rect, orientation, recognizer)?;
    pocket_letters(&icons)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(piece: char, count: Option<u8>) -> PocketIcon {
        PocketIcon { white: piece.is_ascii_uppercase(), piece, count }
    }

    #[test]
    fn letters_repeat_by_count() {
        assert_eq!(pocket_letters(&[icon('B', Some(3)), icon('P', Some(1))]).as_deref(), Some("BBBP"));
        assert_eq!(pocket_letters(&[]).as_deref(), Some(""));
        assert_eq!(pocket_letters(&[icon('B', None)]), None);
    }
}
