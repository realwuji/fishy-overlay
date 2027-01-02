//! Custom board mode: the user marks where the board is, and moves are followed from the starting
//! position by watching which squares change. No piece artwork is needed, so any board, any piece
//! set and any site works, as long as the game begins from the standard starting position.
//!
//! Each square is summarised by what differs from its own colour (the piece's silhouette) and how
//! light that is (white pieces against black ones). Comparing two settled frames gives the squares
//! that changed; the legal move (or short run of moves) that changes exactly those squares is the
//! one that was played.

use crate::capture::Frame;
use crate::detect::BoardRect;
use crate::recognize::Orientation;
use crate::tracker::TrackState;
use shakmaty::{
    CastlingMode, Chess, EnPassantMode, File, Move, Position, Rank, Role, Square, fen::Fen,
};

const GRID: usize = 8;
/// A pixel this far from its square's colour belongs to a piece.
const PIECE_DIST: f32 = 34.0;
/// Fraction of the square a piece must cover to count as standing on it.
const OCCUPIED: f32 = 0.16;
/// Mean change of a square's silhouette that means its content changed.
const CHANGED_SHAPE: f32 = 0.11;
/// Change of its lightness that means the other colour now stands there.
const CHANGED_LUM: f32 = 28.0;
/// Frames the board must stay the same before it is read (a piece sliding is not a position).
const SETTLE_FRAMES: u32 = 2;
/// Settled frames that cannot be explained before the position is reported lost.
const LOST_AFTER: u32 = 10;

#[derive(Clone, Copy)]
struct Feat {
    mask: [f32; GRID * GRID],
    coverage: f32,
    lum: f32,
}

type Feats = [Feat; 64];

/// Read all 64 squares, indexed by screen position (0 = top-left, row-major).
fn features(f: &Frame, r: &BoardRect) -> Feats {
    let c = r.size / 8.0;
    let empty = Feat { mask: [0.0; 64], coverage: 0.0, lum: 0.0 };
    let mut out = [empty; 64];
    for row in 0..8 {
        for col in 0..8 {
            out[row * 8 + col] = feat_of(f, r.x + col as f32 * c, r.y + row as f32 * c, c);
        }
    }
    out
}

fn px(f: &Frame, x: f32, y: f32) -> [f32; 3] {
    let x = (x as i64).clamp(0, f.width as i64 - 1) as usize;
    let y = (y as i64).clamp(0, f.height as i64 - 1) as usize;
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i] as f32, f.rgba[i + 1] as f32, f.rgba[i + 2] as f32]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The square's own colour: the median of its four corner patches (pieces rarely reach them).
fn background(f: &Frame, x0: f32, y0: f32, c: f32) -> [f32; 3] {
    let p = (c * 0.10).max(1.0);
    let mut means: Vec<[f32; 3]> = Vec::with_capacity(4);
    for &(ox, oy) in &[(0.03, 0.03), (0.87, 0.03), (0.03, 0.87), (0.87, 0.87)] {
        let (mut s, mut n) = ([0.0f32; 3], 0.0);
        let mut j = 0.0;
        while j < p {
            let mut i = 0.0;
            while i < p {
                let v = px(f, x0 + ox * c + i, y0 + oy * c + j);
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

fn feat_of(f: &Frame, x0: f32, y0: f32, c: f32) -> Feat {
    let bg = background(f, x0, y0, c);
    let n = ((0.84 * c).floor() as usize).clamp(8, 96);
    let mut acc = [0.0f32; GRID * GRID];
    let mut cnt = [0.0f32; GRID * GRID];
    let (mut on, mut lum_sum) = (0usize, 0.0f32);
    for j in 0..n {
        for i in 0..n {
            let (fx, fy) = (0.08 + 0.84 * (i as f32 + 0.5) / n as f32, 0.08 + 0.84 * (j as f32 + 0.5) / n as f32);
            let v = px(f, x0 + fx * c, y0 + fy * c);
            let k = ((fy * GRID as f32) as usize).min(GRID - 1) * GRID + ((fx * GRID as f32) as usize).min(GRID - 1);
            cnt[k] += 1.0;
            if dist(v, bg) > PIECE_DIST {
                acc[k] += 1.0;
                on += 1;
                lum_sum += 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2];
            }
        }
    }
    let mut mask = [0.0f32; GRID * GRID];
    for k in 0..GRID * GRID {
        if cnt[k] > 0.0 {
            mask[k] = acc[k] / cnt[k];
        }
    }
    Feat { mask, coverage: on as f32 / (n * n) as f32, lum: if on > 0 { lum_sum / on as f32 } else { 0.0 } }
}

impl Feat {
    fn occupied(&self) -> bool {
        self.coverage >= OCCUPIED
    }

    /// Does this square hold something different from `other`?
    fn differs(&self, other: &Feat) -> bool {
        if self.occupied() != other.occupied() {
            return true;
        }
        if !self.occupied() {
            return false;
        }
        let shape: f32 = self.mask.iter().zip(other.mask.iter()).map(|(a, b)| (a - b).abs()).sum::<f32>() / (GRID * GRID) as f32;
        shape > CHANGED_SHAPE || (self.lum - other.lum).abs() > CHANGED_LUM
    }
}

/// Chess square for a screen square (row 0 is the top of the screen).
fn square_at(screen: usize, o: Orientation) -> Square {
    let (row, col) = (screen / 8, screen % 8);
    match o {
        Orientation::White => Square::from_coords(File::new(col as u32), Rank::new(7 - row as u32)),
        Orientation::Black => Square::from_coords(File::new(7 - col as u32), Rank::new(row as u32)),
    }
}

#[cfg(test)]
fn screen_of(sq: Square, o: Orientation) -> usize {
    let (file, rank) = (u32::from(sq.file()) as usize, u32::from(sq.rank()) as usize);
    match o {
        Orientation::White => (7 - rank) * 8 + file,
        Orientation::Black => rank * 8 + (7 - file),
    }
}

/// The squares that hold a different piece (or none) in `b` than in `a`.
fn squares_changed(a: &Chess, b: &Chess) -> u64 {
    let mut bits = 0u64;
    for i in 0..64u32 {
        let sq = Square::new(i);
        if a.board().piece_at(sq) != b.board().piece_at(sq) {
            bits |= 1 << i;
        }
    }
    bits
}

fn fen_of(pos: &Chess) -> String {
    Fen::from_position(pos, EnPassantMode::Legal).to_string()
}

fn uci_of(m: &Move) -> String {
    m.to_uci(CastlingMode::Standard).to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomOut {
    pub fen: Option<String>,
    pub last_move: Option<String>,
    pub state: TrackState,
    pub orientation: Option<Orientation>,
    /// Something the user should know (waiting for the start position, lost the game...).
    pub note: Option<String>,
}

pub struct CustomTracker {
    pos: Option<Chess>,
    orientation: Option<Orientation>,
    /// What the board looked like when the current position was settled.
    base: Option<Feats>,
    /// The previous frame and how many frames in a row it has stayed the same.
    prev: Option<(Feats, u32)>,
    last_move: Option<String>,
    unexplained: u32,
    fresh_start: u32,
    lost: bool,
}

impl Default for CustomTracker {
    fn default() -> Self {
        CustomTracker::new()
    }
}

impl CustomTracker {
    pub fn new() -> CustomTracker {
        CustomTracker { pos: None, orientation: None, base: None, prev: None, last_move: None, unexplained: 0, fresh_start: 0, lost: false }
    }

    pub fn reset(&mut self) {
        *self = CustomTracker::new();
    }

    pub fn position(&self) -> Option<&Chess> {
        self.pos.as_ref()
    }

    pub fn orientation(&self) -> Option<Orientation> {
        self.orientation
    }

    fn out(&self, note: Option<&str>) -> CustomOut {
        CustomOut {
            fen: self.pos.as_ref().map(fen_of),
            last_move: self.last_move.clone(),
            state: match (&self.pos, self.lost) {
                (Some(_), false) => TrackState::Tracking,
                (Some(_), true) => TrackState::Lost,
                (None, _) => TrackState::NeedsCalibration,
            },
            orientation: self.orientation,
            note: note.map(String::from),
        }
    }

    /// Feed one frame. `forced` is the orientation the user set (None = work it out at the start).
    pub fn update(&mut self, f: &Frame, rect: &BoardRect, forced: Option<Orientation>) -> CustomOut {
        let feats = features(f, rect);
        // Wait for the picture to hold still: a piece in flight or an arrow being drawn is not a move.
        let same = self.prev.as_ref().is_some_and(|(p, _)| frames_match(p, &feats));
        let settled = match (&self.prev, same) {
            (Some((_, n)), true) => n + 1,
            _ => 1,
        };
        self.prev = Some((feats, settled));
        if settled < SETTLE_FRAMES {
            return self.out(None);
        }
        if let Some(o) = forced {
            if self.orientation != Some(o) && self.pos.is_none() {
                self.orientation = Some(o);
            }
        }
        if self.pos.is_none() {
            return self.try_start(&feats, forced);
        }
        self.follow(&feats, forced)
    }

    fn try_start(&mut self, feats: &Feats, forced: Option<Orientation>) -> CustomOut {
        if !is_start_pattern(feats) {
            return self.out(Some("Waiting for the starting position: set the pieces up at the start of a game, or begin a new game."));
        }
        let o = forced.or_else(|| orientation_from_colours(feats));
        let Some(o) = o else {
            return self.out(Some("Cannot tell which colour is at the bottom. Choose White or Black in the orientation setting."));
        };
        self.orientation = Some(o);
        self.pos = Some(Chess::default());
        self.base = Some(*feats);
        self.last_move = None;
        self.unexplained = 0;
        self.lost = false;
        self.out(Some("Tracking from the starting position."))
    }

    fn follow(&mut self, feats: &Feats, forced: Option<Orientation>) -> CustomOut {
        let (Some(pos), Some(base), Some(o)) = (self.pos.clone(), self.base, self.orientation) else {
            return self.out(None);
        };
        let mut changed = 0u64;
        for i in 0..64 {
            if feats[i].differs(&base[i]) {
                changed |= 1 << u32::from(square_at(i, o));
            }
        }
        if changed == 0 {
            self.unexplained = 0;
            self.fresh_start = 0;
            self.lost = false;
            return self.out(None);
        }
        if let Some((next, m)) = explain(&pos, changed) {
            self.pos = Some(next);
            self.base = Some(*feats);
            self.last_move = Some(m);
            self.unexplained = 0;
            self.fresh_start = 0;
            self.lost = false;
            return self.out(None);
        }
        // A new game on the same board: the start pattern is back while we think the game goes on.
        if is_start_pattern(feats) {
            self.fresh_start += 1;
            if self.fresh_start >= 3 {
                self.pos = None;
                self.fresh_start = 0;
                return self.try_start(feats, forced);
            }
        } else {
            self.fresh_start = 0;
        }
        self.unexplained += 1;
        if self.unexplained >= LOST_AFTER {
            self.lost = true;
            return self.out(Some("Lost the game: a move could not be followed. It picks up again if the board returns to the tracked position, or start a new game."));
        }
        self.out(None)
    }
}

fn frames_match(a: &Feats, b: &Feats) -> bool {
    (0..64).all(|i| !a[i].differs(&b[i]))
}

/// All 32 pieces on the outer two rows on both sides and nothing in the middle four.
fn is_start_pattern(feats: &Feats) -> bool {
    (0..64).all(|i| {
        let row = i / 8;
        feats[i].occupied() == (row <= 1 || row >= 6)
    })
}

/// Light pieces are White's: whichever side of the board is lighter is White, if clearly so.
fn orientation_from_colours(feats: &Feats) -> Option<Orientation> {
    let mean = |rows: std::ops::Range<usize>| -> f32 {
        let v: Vec<f32> = rows.flat_map(|r| (0..8).map(move |c| r * 8 + c)).map(|i| feats[i].lum).collect();
        v.iter().sum::<f32>() / v.len() as f32
    };
    let (top, bottom) = (mean(0..2), mean(6..8));
    if (bottom - top).abs() < 18.0 {
        None
    } else if bottom > top {
        Some(Orientation::White)
    } else {
        Some(Orientation::Black)
    }
}

/// The move, or short run of moves, that changes exactly the squares in `changed` (chess square bits).
fn explain(pos: &Chess, changed: u64) -> Option<(Chess, String)> {
    type Best = Option<(u32, usize, Chess, String)>;
    fn consider(best: &mut Best, score: u32, plies: usize, next: Chess, text: String) {
        if score <= 1 && best.as_ref().is_none_or(|b| (score, plies) < (b.0, b.1)) {
            *best = Some((score, plies, next, text));
        }
    }
    let mut best: Best = None;
    let moves = ordered(pos);
    for m in &moves {
        let mut a = pos.clone();
        a.play_unchecked(m.clone());
        let score = (changed ^ squares_changed(pos, &a)).count_ones();
        consider(&mut best, score, 1, a, uci_of(m));
    }
    if best.as_ref().is_some_and(|b| b.0 == 0) {
        return best.map(|b| (b.2, b.3));
    }
    // Two or three moves between settled frames (a fast reply, a skipped frame).
    for m1 in &moves {
        let mut a = pos.clone();
        a.play_unchecked(m1.clone());
        for m2 in &ordered(&a) {
            let mut b = a.clone();
            b.play_unchecked(m2.clone());
            let score = (changed ^ squares_changed(pos, &b)).count_ones();
            consider(&mut best, score, 2, b.clone(), uci_of(m2));
            if changed.count_ones() >= 5 {
                for m3 in &ordered(&b) {
                    let mut c = b.clone();
                    c.play_unchecked(m3.clone());
                    let score = (changed ^ squares_changed(pos, &c)).count_ones();
                    consider(&mut best, score, 3, c, uci_of(m3));
                }
            }
        }
    }
    best.map(|b| (b.2, b.3))
}

/// Legal moves with queen promotions before the under-promotions (they look the same on screen).
fn ordered(pos: &Chess) -> Vec<Move> {
    let mut v: Vec<Move> = pos.legal_moves().into_iter().collect();
    v.sort_by_key(|m| match m.promotion() {
        Some(Role::Queen) | None => 0,
        Some(_) => 1,
    });
    v
}

/// Where the user's marked square ends up in frame pixels.
pub fn rect_from_norm(x: f32, y: f32, size: f32, frame_w: u32, frame_h: u32) -> Option<BoardRect> {
    let (w, h) = (frame_w as f32, frame_h as f32);
    let r = BoardRect { x: x * w, y: y * h, size: size * w };
    (r.size >= 96.0 && r.x >= 0.0 && r.y >= 0.0 && r.x + r.size <= w + 2.0 && r.y + r.size <= h + 2.0).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shakmaty::Color;

    /// Draw a board the way any site might: two square colours, flat discs for pieces, a tinted
    /// square for the last move, and a dot on an empty square (a legal-move hint).
    fn render(pos: &Chess, o: Orientation, tint: &[usize], dot: Option<usize>) -> (Frame, BoardRect) {
        let (w, h, size) = (700usize, 620usize, 480.0f32);
        let mut rgba = vec![40u8; w * h * 4];
        let (bx, by) = (90.0f32, 70.0f32);
        let c = size / 8.0;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                rgba[i + 3] = 255;
                let (fx, fy) = ((x as f32 - bx) / c, (y as f32 - by) / c);
                if fx < 0.0 || fy < 0.0 || fx >= 8.0 || fy >= 8.0 {
                    continue;
                }
                let (col, row) = (fx as usize, fy as usize);
                let light = (col + row) % 2 == 0;
                let mut bg = if light { [226u8, 214, 180] } else { [150, 120, 90] };
                if tint.contains(&(row * 8 + col)) {
                    bg = [205, 210, 90];
                }
                let (lx, ly) = (fx - col as f32 - 0.5, fy - row as f32 - 0.5);
                let d = (lx * lx + ly * ly).sqrt();
                let mut px = bg;
                let sq = square_at(row * 8 + col, o);
                if let Some(p) = pos.board().piece_at(sq) {
                    let r = match p.role {
                        Role::Pawn => 0.26,
                        Role::King | Role::Queen => 0.38,
                        _ => 0.32,
                    };
                    if d < r {
                        px = if p.color == Color::White { [245, 245, 245] } else { [35, 35, 38] };
                        if d > r - 0.05 {
                            px = if p.color == Color::White { [60, 60, 60] } else { [190, 190, 190] };
                        }
                    }
                } else if dot == Some(row * 8 + col) && d < 0.12 {
                    px = [120, 150, 120];
                }
                rgba[i..i + 3].copy_from_slice(&px);
            }
        }
        (Frame { width: w as u32, height: h as u32, rgba, origin_x: 0, origin_y: 0, scale: 1.0 }, BoardRect { x: bx, y: by, size })
    }

    /// Play `uci` moves, feeding the tracker two identical frames after each (settled).
    fn play(t: &mut CustomTracker, pos: &mut Chess, o: Orientation, ucis: &[&str], forced: Option<Orientation>) -> CustomOut {
        let mut out = None;
        for u in ucis {
            let m = shakmaty::uci::UciMove::from_ascii(u.as_bytes()).unwrap().to_move(pos).unwrap();
            let from = screen_of(m.from().unwrap(), o);
            let to = screen_of(m.to(), o);
            pos.play_unchecked(m);
            let (f, r) = render(pos, o, &[from, to], None);
            for _ in 0..3 {
                out = Some(t.update(&f, &r, forced));
            }
        }
        out.unwrap()
    }

    fn start(t: &mut CustomTracker, o: Orientation, forced: Option<Orientation>) -> Chess {
        let pos = Chess::default();
        let (f, r) = render(&pos, o, &[], None);
        for _ in 0..3 {
            t.update(&f, &r, forced);
        }
        pos
    }

    #[test]
    fn follows_a_game_from_the_start_position() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        assert_eq!(t.orientation(), Some(Orientation::White));
        let out = play(&mut t, &mut pos, Orientation::White, &["e2e4", "e7e5", "g1f3", "b8c6", "f1b5", "a7a6"], None);
        assert_eq!(out.state, TrackState::Tracking);
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()));
        assert_eq!(out.last_move.as_deref(), Some("a7a6"));
    }

    #[test]
    fn works_with_black_at_the_bottom() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::Black, None);
        assert_eq!(t.orientation(), Some(Orientation::Black), "darker pieces at the top means Black is at the bottom");
        let out = play(&mut t, &mut pos, Orientation::Black, &["d2d4", "d7d5", "c2c4", "e7e6"], None);
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()));
    }

    #[test]
    fn captures_castling_en_passant_and_promotion() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        // Captures (each side takes), castling, en passant, then a promotion.
        let game = ["e2e4", "d7d5", "e4d5", "g8f6", "f1c4", "e7e6", "g1f3", "f8e7", "e1g1", "e8g8", "d5e6", "f7e6", "f3e5", "g8h8", "d2d4", "f6e4", "c1e3", "h7h5", "b1c3", "e4c3", "b2c3", "b7b5", "c4b5", "c8d7", "b5d7", "d8d7", "d4d5", "e6d5"];
        let out = play(&mut t, &mut pos, Orientation::White, &game, None);
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()), "{:?}", out.note);
    }

    #[test]
    fn promotion_by_capture() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        let out = play(&mut t, &mut pos, Orientation::White, &["a2a4", "b7b5", "a4b5", "a7a6", "b5a6", "b8c6", "a6a7", "a8b8", "a7b8q"], None);
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()), "{:?}", out.note);
    }

    #[test]
    fn two_moves_between_frames_are_caught_up() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        for u in ["e2e4", "e7e5"] {
            let m = shakmaty::uci::UciMove::from_ascii(u.as_bytes()).unwrap().to_move(&pos).unwrap();
            pos.play_unchecked(m);
        }
        let (f, r) = render(&pos, Orientation::White, &[], None);
        let mut out = None;
        for _ in 0..3 {
            out = Some(t.update(&f, &r, None));
        }
        assert_eq!(out.unwrap().fen.as_deref(), Some(fen_of(&pos).as_str()));
    }

    #[test]
    fn a_move_hint_dot_or_tint_is_not_a_move() {
        let mut t = CustomTracker::new();
        let pos = start(&mut t, Orientation::White, None);
        let before = t.update(&render(&pos, Orientation::White, &[], None).0, &render(&pos, Orientation::White, &[], None).1, None);
        // A dot on an empty square and a tinted square: nothing moved.
        let (f, r) = render(&pos, Orientation::White, &[20, 28], Some(36));
        for _ in 0..4 {
            t.update(&f, &r, None);
        }
        let after = t.update(&f, &r, None);
        assert_eq!(before.fen, after.fen);
        assert_eq!(after.state, TrackState::Tracking);
    }

    #[test]
    fn a_half_finished_move_waits_for_the_picture_to_settle() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        let after = {
            let mut p = pos.clone();
            let m = shakmaty::uci::UciMove::from_ascii(b"e2e4").unwrap().to_move(&p).unwrap();
            p.play_unchecked(m);
            p
        };
        // Piece lifted (neither square shows it): a single frame of that must not be read.
        let lifted: Chess = "rnbqkbnr/pppppppp/8/8/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 1"
            .parse::<Fen>()
            .unwrap()
            .into_position(CastlingMode::Standard)
            .unwrap();
        let (f1, r) = render(&lifted, Orientation::White, &[], None);
        let out = t.update(&f1, &r, None);
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()));
        let (f2, _) = render(&after, Orientation::White, &[], None);
        let mut out = out;
        for _ in 0..3 {
            out = t.update(&f2, &r, None);
        }
        pos = after;
        assert_eq!(out.fen.as_deref(), Some(fen_of(&pos).as_str()));
    }

    #[test]
    fn does_not_start_from_the_middle_of_a_game() {
        let mut t = CustomTracker::new();
        let mut pos = Chess::default();
        for u in ["e2e4", "e7e5"] {
            let m = shakmaty::uci::UciMove::from_ascii(u.as_bytes()).unwrap().to_move(&pos).unwrap();
            pos.play_unchecked(m);
        }
        let (f, r) = render(&pos, Orientation::White, &[], None);
        let mut out = None;
        for _ in 0..4 {
            out = Some(t.update(&f, &r, None));
        }
        let out = out.unwrap();
        assert_eq!(out.state, TrackState::NeedsCalibration);
        assert!(out.note.unwrap().contains("starting position"));
    }

    #[test]
    fn a_new_game_on_the_same_board_starts_over() {
        let mut t = CustomTracker::new();
        let mut pos = start(&mut t, Orientation::White, None);
        play(&mut t, &mut pos, Orientation::White, &["e2e4", "e7e5"], None);
        let fresh = Chess::default();
        let (f, r) = render(&fresh, Orientation::White, &[], None);
        let mut out = None;
        for _ in 0..8 {
            out = Some(t.update(&f, &r, None));
        }
        assert_eq!(out.unwrap().fen.as_deref(), Some(fen_of(&fresh).as_str()));
    }

    #[test]
    fn the_marked_square_is_checked() {
        assert!(rect_from_norm(0.1, 0.1, 0.5, 1000, 800).is_some());
        assert!(rect_from_norm(0.7, 0.1, 0.5, 1000, 800).is_none(), "runs off the right edge");
        assert!(rect_from_norm(0.1, 0.1, 0.05, 1000, 800).is_none(), "too small");
    }
}
