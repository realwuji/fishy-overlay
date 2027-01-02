//! Trap Door chess on chess.com: when does the outer ring drop, and has it dropped?
//!
//! Beside the board a panel counts down ("Board shrinks! 4 moves left"). The number is twelve
//! minus the moves White has made *in the position shown* (it follows when one steps back through
//! the game). From 3 on it is red, and instead of 0 it says "Next move". After the drop the panel
//! is gone, the board stays where it was, and its outer ring is a dark pit.

use crate::{
    capture::Frame,
    detect::{BoardRect, d2, inner_colours, patch},
};
use std::sync::OnceLock;

/// What the screen says about the drop in one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrapSigns {
    /// The number on the panel (0 = "Next move"), if it can be read.
    pub moves_left: Option<u32>,
    /// Is the outer ring still there? `None`: cannot tell.
    pub ring: Option<bool>,
}

pub fn read_trap_signs(frame: &Frame, rect: &BoardRect) -> TrapSigns {
    TrapSigns { moves_left: moves_left(frame, rect), ring: ring_present(frame, rect) }
}

/// Grid of the number shapes, stretched to their bounding box.
const W: usize = 24;
const H: usize = 20;

struct Shape {
    /// Width / height.
    aspect: f32,
    alpha: Vec<f32>,
}

/// The numbers 1 to 12 (coverage 0-9 per cell).
fn shapes() -> &'static [Shape] {
    static S: OnceLock<Vec<Shape>> = OnceLock::new();
    S.get_or_init(|| {
        include_str!("builtin/trapdoor-count.txt")
            .lines()
            .filter_map(|l| {
                let (a, cells) = l.split_once(' ')?;
                let alpha = cells.bytes().map(|b| f32::from(b - b'0') / 9.0).collect();
                Some(Shape { aspect: a.parse().ok()?, alpha })
            })
            .collect()
    })
}

struct Blob {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

/// Connected groups of cells above one half.
fn blobs(ink: &[f32], w: usize, h: usize) -> Vec<Blob> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if seen[start] || ink[start] <= 0.5 {
            continue;
        }
        seen[start] = true;
        let mut b = Blob { x0: w, y0: h, x1: 0, y1: 0 };
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            b = Blob { x0: b.x0.min(x), y0: b.y0.min(y), x1: b.x1.max(x + 1), y1: b.y1.max(y + 1) };
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < w && ny < h && !seen[ny * w + nx] && ink[ny * w + nx] > 0.5 {
                    seen[ny * w + nx] = true;
                    stack.push(ny * w + nx);
                }
            }
        }
        out.push(b);
    }
    out
}

/// The number on the "Board shrinks!" panel left of the board; 0 for "Next move".
pub fn moves_left(frame: &Frame, rect: &BoardRect) -> Option<u32> {
    let s = rect.size;
    // The panel's column, from above its icon to below its number.
    let x0 = (rect.x - 0.135 * s).max(0.0) as usize;
    let x1 = (rect.x - 0.006 * s).max(0.0).min(frame.width as f32) as usize;
    let y0 = (rect.y + 0.42 * s).max(0.0) as usize;
    let y1 = (rect.y + 0.62 * s).max(0.0).min(frame.height as f32) as usize;
    if s < 160.0 || x1 < x0 + 16 || y1 < y0 + 16 || frame.rgba.len() < (frame.width * frame.height * 4) as usize {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let at = |x: usize, y: usize| {
        let i = ((y0 + y) * frame.width as usize + x0 + x) * 4;
        [frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]].map(f32::from)
    };
    // The violet trap door icon proves that this is the panel and says where its number is.
    let (mut n, mut left, mut right, mut bottom) = (0usize, w, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = at(x, y);
            if b > 170.0 && b > r + 70.0 && b > g + 70.0 {
                n += 1;
                left = left.min(x);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    let icon = (right.saturating_sub(left)) as f32 / s;
    if (n as f32) < 0.0003 * s * s || !(0.045..0.095).contains(&icon) {
        return None;
    }
    // White and red figures are both strong in red; the panel and the icon are not.
    let ink: Vec<f32> =
        (0..w * h).map(|i| if i / w <= bottom { 0.0 } else { ((at(i % w, i / w)[0] - 45.0) / 185.0).clamp(0.0, 1.0) }).collect();
    let centre = (left + right) as f32 / 2.0;
    let mut tall = Blob { x0: w, y0: h, x1: 0, y1: 0 };
    let mut letters = 0;
    for b in blobs(&ink, w, h) {
        let (bh, mid) = ((b.y1 - b.y0) as f32 / s, (b.x0 + b.x1) as f32 / 2.0);
        let low = (b.y0 - bottom) as f32 / s;
        if (mid - centre).abs() > 0.05 * s || low > 0.07 {
            continue;
        }
        if (0.029..0.046).contains(&bh) {
            tall = Blob { x0: tall.x0.min(b.x0), y0: tall.y0.min(b.y0), x1: tall.x1.max(b.x1), y1: tall.y1.max(b.y1) };
        } else if (0.013..0.029).contains(&bh) && low < 0.045 && at((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2)[1] < 150.0 {
            letters += 1; // "Next"
        }
    }
    if tall.x1 <= tall.x0 {
        return (letters >= 3).then_some(0);
    }
    // Compare the figure with every number, both stretched to the same grid.
    let (bw, bh) = ((tall.x1 - tall.x0) as f32, (tall.y1 - tall.y0) as f32);
    let sample = |x: f32, y: f32| ink[(y as usize).min(h - 1) * w + (x as usize).min(w - 1)];
    let mut cells = vec![0.0; W * H];
    for (i, c) in cells.iter_mut().enumerate() {
        for k in 0..16 {
            let (dx, dy) = (((k % 4) as f32 + 0.5) / 4.0, ((k / 4) as f32 + 0.5) / 4.0);
            *c += sample(
                tall.x0 as f32 + ((i % W) as f32 + dx) * bw / W as f32,
                tall.y0 as f32 + ((i / W) as f32 + dy) * bh / H as f32,
            ) / 16.0;
        }
    }
    let mut ranked: Vec<(f32, u32)> = shapes()
        .iter()
        .zip(1..)
        .map(|(t, n)| {
            let off: f32 = t.alpha.iter().zip(&cells).map(|(a, b)| (a - b).abs()).sum::<f32>() / (W * H) as f32;
            (off + 0.5 * (t.aspect / (bw / bh)).ln().abs(), n)
        })
        .collect();
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    (ranked[0].0 < 0.2 && ranked[1].0 > ranked[0].0 + 0.05).then_some(ranked[0].1)
}

/// Do the light squares of the outer ring look like the light squares inside it?
fn ring_present(frame: &Frame, rect: &BoardRect) -> Option<bool> {
    let (light, _, tol) = inner_colours(frame, rect)?;
    let s = rect.size / 8.0;
    let (mut hit, mut all) = (0, 0);
    for i in 0..64usize {
        let (r, c) = (i / 8, i % 8);
        if (1..7).contains(&r) && (1..7).contains(&c) || (r + c) % 2 == 1 {
            continue;
        }
        for (dx, dy) in [(0.14, 0.14), (0.86, 0.14), (0.14, 0.86), (0.86, 0.86)] {
            if let Some(p) = patch(frame, rect.x + (c as f32 + dx) * s, rect.y + (r as f32 + dy) * s, 1) {
                all += 1;
                hit += usize::from(d2(p, light) <= tol * tol);
            }
        }
    }
    if all < 40 {
        None
    } else if hit * 10 >= all * 6 {
        Some(true)
    } else {
        (hit * 8 <= all).then_some(false)
    }
}

/// Find the board when its outer ring has already dropped: six by six marble squares in a dark
/// pit. The result is the whole board, ring included, like before the drop.
pub fn detect_dropped_board(frame: &Frame) -> Option<BoardRect> {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    if frame.rgba.len() < fw * fh * 4 || fw < 200 || fh < 200 {
        return None;
    }
    let step = fw.max(fh).div_ceil(1800);
    let (w, h) = (fw / step, fh / step);
    let lit: Vec<bool> = (0..w * h)
        .map(|i| {
            let j = ((i / w) * step * fw + (i % w) * step) * 4;
            let c = &frame.rgba[j..j + 3];
            let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            lo > 185 && hi - lo < 24
        })
        .collect();
    // Light squares touch at their corners: a thin edge comes off so that each is its own blob.
    let ink: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let inside = x > 0 && y > 0 && x + 1 < w && y + 1 < h;
            if inside && lit[i] && lit[i - 1] && lit[i + 1] && lit[i - w] && lit[i + w] { 1.0 } else { 0.0 }
        })
        .collect();
    let squares: Vec<(f32, f32, f32)> = blobs(&ink, w, h)
        .iter()
        .filter_map(|b| {
            let (bw, bh) = ((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
            (bw >= 12.0 && (bw - bh).abs() <= 0.06 * bw + 2.0)
                .then(|| ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0, (bw + bh) / 2.0 + 2.0))
        })
        .collect();
    // Any square can name the grid; most of the others must then lie on it.
    for &(ax, ay, side) in &squares {
        let cells: Vec<(f32, f32, f32, f32)> = squares
            .iter()
            .filter(|q| (q.2 - side).abs() <= 0.06 * side + 1.0)
            .filter_map(|&(x, y, _)| {
                let (c, r) = ((x - ax) / side, (y - ay) / side);
                let on = (c - c.round()).abs() < 0.15 && (r - r.round()).abs() < 0.15;
                let fits = c.abs() < 5.5 && r.abs() < 5.5 && (c.round() + r.round()) as i32 % 2 == 0;
                (on && fits).then_some((c.round(), r.round(), x, y))
            })
            .collect();
        if cells.len() < 10 {
            continue;
        }
        let span = |f: fn(&(f32, f32, f32, f32)) -> f32| {
            let v = cells.iter().map(f);
            (v.clone().fold(f32::MAX, f32::min), v.fold(f32::MIN, f32::max))
        };
        let ((c0, c1), (r0, r1)) = (span(|q| q.0), span(|q| q.1));
        if c1 - c0 != 5.0 || r1 - r0 != 5.0 {
            continue;
        }
        // Least squares: one side length, both origins.
        let n = cells.len() as f32;
        let mean = |f: fn(&(f32, f32, f32, f32)) -> f32| cells.iter().map(f).sum::<f32>() / n;
        let (mc, mr, mx, my) = (mean(|q| q.0), mean(|q| q.1), mean(|q| q.2), mean(|q| q.3));
        let (mut num, mut den) = (0.0, 0.0);
        for (c, r, x, y) in &cells {
            num += (c - mc) * (x - mx) + (r - mr) * (y - my);
            den += (c - mc).powi(2) + (r - mr).powi(2);
        }
        let s = num / den;
        let k = step as f32;
        let rect = BoardRect {
            x: (mx + (c0 - mc - 1.5) * s) * k,
            y: (my + (r0 - mr - 1.5) * s) * k,
            size: 8.0 * s * k,
        };
        if ring_present(frame, &rect) == Some(false) {
            return Some(rect);
        }
    }
    None
}
