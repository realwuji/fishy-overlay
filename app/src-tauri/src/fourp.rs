//! Four-player chess (chess.com free-for-all) in the session: follow the game from what the
//! screen shows, and analyse it with the built-in four-player search.
//!
//! Stockfish plays two-sided chess only, so this mode has its own rules and search
//! (`fishy_engine::fourp`). The search is shallow by comparison; it is a helper, not an oracle.

use crate::model::EVT_ANALYSIS;
use fishy_engine::fourp::{self as rules, Line, Move, Position};
use fishy_engine::{AnalysisFrame, CandidateMove, MoveClass, TacticTag, classify_loss};
use fishy_vision::fourp::{Read4, N};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// How many frames an unexplained board has to stay the same before it is taken as the truth
/// (after a missed move, a misread piece or joining mid-game).
const RESYNC_FRAMES: u32 = 4;
/// Longest run of moves that can have happened between two frames.
const MAX_MISSED_PLIES: usize = 3;

pub struct Tracker {
    pos: Option<Position>,
    last_move: Option<String>,
    pending: Option<(Vec<u8>, u32)>,
    /// Colour index of the army at the bottom, from the latest reading.
    bottom_colour: usize,
}

pub struct Followed {
    /// Position changed (new moves, or adopted): analyse it.
    pub changed: bool,
    pub tracking: bool,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker { pos: None, last_move: None, pending: None, bottom_colour: 1 }
    }

    pub fn reset(&mut self) {
        *self = Tracker::new();
    }

    pub fn position(&self) -> Option<&Position> {
        self.pos.as_ref()
    }

    /// Who moves next, in words.
    pub fn mover_label(&self) -> Option<String> {
        let pos = self.pos.as_ref()?;
        if pos.turn == 0 {
            return Some("Your move".into());
        }
        let name = fishy_vision::fourp::COLOUR_NAMES[(self.bottom_colour + pos.turn) % 4];
        let mut c = name.chars();
        let first = c.next()?.to_uppercase().collect::<String>();
        Some(format!("{first}{} to move", c.as_str()))
    }

    pub fn last_move(&self) -> Option<&str> {
        self.last_move.as_deref()
    }

    /// Feed one reading of the screen.
    pub fn update(&mut self, r: &Read4) -> Followed {
        self.bottom_colour = r.bottom_colour;
        // A piece that could not be named makes the whole reading untrustworthy.
        if r.unknown > 0 || r.cells.len() != N * N {
            return Followed { changed: false, tracking: self.pos.is_some() };
        }
        let Some(pos) = self.pos.as_mut() else {
            return match adopt(r) {
                Some(p) => {
                    self.pos = Some(p);
                    self.pending = None;
                    Followed { changed: true, tracking: true }
                }
                None => Followed { changed: false, tracking: false },
            };
        };
        // Armies that were taken out of the game turn grey on screen.
        let mut changed = kill_grey(pos, &r.cells);
        if pos.cells.as_slice() == r.cells.as_slice() {
            self.pending = None;
            return Followed { changed, tracking: true };
        }
        if let Some((next, last)) = explain(pos, &r.cells) {
            *pos = next;
            self.last_move = Some(last.uci());
            self.pending = None;
            return Followed { changed: true, tracking: true };
        }
        // Not explainable: wait for the same reading repeatedly, then trust the screen.
        let same = self.pending.as_ref().is_some_and(|(c, _)| c.as_slice() == r.cells.as_slice());
        let count = if same { self.pending.as_ref().map_or(0, |p| p.1) + 1 } else { 1 };
        self.pending = Some((r.cells.clone(), count));
        if count >= RESYNC_FRAMES
            && let Some(p) = adopt(r)
        {
            self.pos = Some(p);
            self.last_move = None;
            self.pending = None;
            changed = true;
        }
        Followed { changed, tracking: true }
    }
}

/// Mark the pieces of any army the screen shows grey as dead; returns true when anything changed.
fn kill_grey(pos: &mut Position, screen: &[u8]) -> bool {
    let mut changed = false;
    for i in 0..N * N {
        if screen[i] == rules::DEAD && rules::seat_of(pos.cells[i]).is_some() {
            pos.cells[i] = rules::DEAD;
            changed = true;
        }
    }
    if changed {
        let mut t = pos.turn;
        for _ in 0..4 {
            if pos.alive(t) {
                break;
            }
            t = (t + 1) % 4;
        }
        pos.turn = t;
    }
    changed
}

fn diff(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

/// The position after the (up to three) moves that turn `pos` into `screen`, and the last of them.
fn explain(pos: &Position, screen: &[u8]) -> Option<(Position, Move)> {
    fn go(p: &Position, screen: &[u8], left: usize, last: Option<Move>) -> Option<(Position, Move)> {
        if left == 0 {
            return None;
        }
        for m in p.legal_moves() {
            let next = p.play(m);
            let d = diff(&next.cells, screen);
            if d == 0 {
                return Some((next, m));
            }
            // Every further move can still fix at most two squares.
            if left > 1 && d <= 2 * (left - 1) {
                if let Some(r) = go(&next, screen, left - 1, Some(m)) {
                    return Some(r);
                }
            }
        }
        let _ = last;
        None
    }
    go(pos, screen, MAX_MISSED_PLIES, None)
}

/// Take the screen as the game: the start position (red moves first), or a mid-game position when
/// the last mover's highlight says whose turn is next.
fn adopt(r: &Read4) -> Option<Position> {
    let mut cells = [rules::INVALID; N * N];
    for (i, c) in r.cells.iter().enumerate() {
        cells[i] = *c;
    }
    let kings = (0..4).filter(|&s| cells.contains(&rules::piece(s, rules::KING))).count();
    if kings < 2 {
        return None;
    }
    let start = Position::start();
    let is_start = cells.iter().zip(start.cells.iter()).all(|(a, b)| a == b);
    let mut pos = Position { cells, turn: r.red_seat };
    if is_start {
        return Some(pos);
    }
    let last = r.last_mover?;
    let mut t = (last + 1) % 4;
    for _ in 0..4 {
        if pos.alive(t) {
            break;
        }
        t = (t + 1) % 4;
    }
    pos.turn = t;
    Some(pos)
}

// ------------------------------------------------------------------- analysis

/// Runs the four-player search in the background and publishes analysis frames.
pub struct Analyser {
    app: AppHandle,
    generation: Arc<AtomicU64>,
    last_ts: Arc<AtomicU64>,
    start: Instant,
    depth: Arc<AtomicU64>,
    done: Arc<AtomicU64>,
}

impl Analyser {
    pub fn new(app: AppHandle) -> Analyser {
        Analyser {
            app,
            generation: Arc::new(AtomicU64::new(0)),
            last_ts: Arc::new(AtomicU64::new(0)),
            start: Instant::now(),
            depth: Arc::new(AtomicU64::new(0)),
            done: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// (depth reached, finished) for the position being analysed.
    pub fn progress(&self) -> (u32, bool) {
        (self.depth.load(Ordering::Relaxed) as u32, self.done.load(Ordering::Relaxed) == 1)
    }

    pub fn start(&self, pos: &Position, label: Option<String>, think: Duration, max_depth: u32, lines: usize) {
        let gen_now = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.depth.store(0, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        let (app, generation, last_ts, depth_cell, done_cell, start) = (
            self.app.clone(),
            Arc::clone(&self.generation),
            Arc::clone(&self.last_ts),
            Arc::clone(&self.depth),
            Arc::clone(&self.done),
            self.start,
        );
        let pos = pos.clone();
        let label = label.clone();
        std::thread::spawn(move || {
            let cancelled = || generation.load(Ordering::SeqCst) != gen_now;
            let mut last_depth = 0u32;
            let mut last_lines: Vec<Line> = Vec::new();
            let emit = |lines_now: &[Line], depth: u32, thinking: bool| {
                let wall = start.elapsed().as_millis() as u64;
                let ts = last_ts
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |l| Some(l.max(wall) + 1))
                    .map(|l| l.max(wall) + 1)
                    .unwrap_or(wall);
                let mut frame = build_frame(&pos, lines_now, depth, thinking, ts, lines);
                frame.side_label = label.clone();
                let _ = app.emit(EVT_ANALYSIS, &frame);
            };
            rules::search(&pos, max_depth, think, &cancelled, |d, found| {
                if cancelled() {
                    return;
                }
                last_depth = d;
                depth_cell.store(d as u64, Ordering::Relaxed);
                emit(&found, d, d < max_depth);
                last_lines = found;
            });
            if !cancelled() {
                if !last_lines.is_empty() {
                    emit(&last_lines, last_depth, false);
                }
                done_cell.store(1, Ordering::Relaxed);
            }
        });
    }
}

const ROLE_LETTER: [&str; 7] = ["", "", "N", "B", "R", "Q", "K"];
const ROLE_NAME: [&str; 7] = ["", "pawn", "knight", "bishop", "rook", "queen", "king"];

fn win_pct(points_cp: i32) -> f64 {
    50.0 + 50.0 * (points_cp as f64 / 700.0).tanh()
}

fn san_of(pos: &Position, l: &Line) -> String {
    let from = l.mv.from as usize;
    let role = rules::role_of(pos.cells[from]) as usize;
    let mut s = String::from(ROLE_LETTER[role]);
    if l.capture {
        if role == rules::PAWN as usize {
            s.push((b'a' + (from % N) as u8) as char);
        }
        s.push('x');
    }
    s.push_str(&rules::square_name(l.mv.to as usize));
    if l.mv.promotion {
        s.push_str("=Q");
    }
    if l.mate {
        s.push('#');
    } else if l.check {
        s.push('+');
    }
    s
}

fn explain_line(pos: &Position, l: &Line) -> Option<String> {
    let target = pos.cells[l.mv.to as usize];
    if l.mate {
        return Some("Checkmates another player.".into());
    }
    if let Some(seat) = rules::seat_of(target) {
        let _ = seat;
        let name = ROLE_NAME[rules::role_of(target) as usize];
        return Some(format!("Takes a {name}."));
    }
    if target == rules::DEAD {
        return Some("Takes a dead piece.".into());
    }
    if l.mv.promotion {
        return Some("Promotes to a queen.".into());
    }
    l.check.then(|| "Gives check.".to_string())
}

/// Turn the search lines into the frame the overlay draws. Scores are given from the point of
/// view of the player at the bottom (the overlay's "white"): positive is good for them.
fn build_frame(pos: &Position, lines: &[Line], depth: u32, thinking: bool, ts: u64, keep: usize) -> AnalysisFrame {
    let sign = if pos.turn == 0 { 1 } else { -1 };
    let best = lines.first().map(|l| l.score).unwrap_or(0);
    let best_win = win_pct(best);
    let candidates: Vec<CandidateMove> = lines
        .iter()
        .take(keep.max(1))
        .enumerate()
        .map(|(i, l)| {
            let loss = (best_win - win_pct(l.score)).max(0.0);
            let uci = l.mv.uci();
            let san = san_of(pos, l);
            let mut tags = Vec::new();
            if l.capture {
                tags.push(TacticTag::Capture);
            }
            if l.mate {
                tags.push(TacticTag::Mate);
            } else if l.check {
                tags.push(TacticTag::Check);
            }
            if l.mv.promotion {
                tags.push(TacticTag::Promotion);
            }
            CandidateMove {
                rank: i as u32 + 1,
                uci: uci.clone(),
                san: san.clone(),
                from: rules::square_name(l.mv.from as usize),
                to: rules::square_name(l.mv.to as usize),
                score_cp: Some(sign * l.score),
                mate: None,
                win_pct: 50.0 + sign as f64 * (win_pct(l.score) - 50.0),
                loss_pct: loss,
                cls: if i == 0 { MoveClass::Best } else { classify_loss(loss) },
                tags,
                pv_uci: vec![uci],
                pv_san: vec![san],
                depth: l.depth,
                explanation: explain_line(pos, l),
            }
        })
        .collect();
    AnalysisFrame {
        fen: rules::to_text(pos),
        side_to_move: if pos.turn == 0 { "w" } else { "b" }.into(),
        depth,
        nps: 0,
        eval_cp: Some(sign * best),
        mate: None,
        win_pct: 50.0 + sign as f64 * (best_win - 50.0),
        candidates,
        thinking,
        ts,
        wdl: None,
        target_depth: None,
        grid: Some(N as u32),
        side_label: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_of(p: &Position, last_mover: Option<usize>) -> Read4 {
        Read4 {
            cells: p.cells.to_vec(),
            red_seat: 3,
            last_mover,
            highlighted: vec![],
            pieces: 64,
            unknown: 0,
            bottom_colour: 1,
        }
    }

    #[test]
    fn follows_moves_from_the_start() {
        let mut t = Tracker::new();
        let start = Position::start();
        let f = t.update(&read_of(&start, None));
        assert!(f.changed && f.tracking);
        // Red (seat 3) moves first in chess.com's four-player chess.
        assert_eq!(t.position().unwrap().turn, 3);
        let m = t.position().unwrap().legal_moves().into_iter().find(|m| m.uci() == "m8k8").unwrap();
        let after = t.position().unwrap().play(m);
        let f = t.update(&read_of(&after, Some(3)));
        assert!(f.changed);
        assert_eq!(t.last_move(), Some("m8k8"));
        assert_eq!(t.position().unwrap().turn, 0, "blue, at the bottom, is next");
    }

    #[test]
    fn catches_up_when_several_moves_happened_between_frames() {
        let mut t = Tracker::new();
        let mut p = Position::start();
        p.turn = 3;
        t.update(&read_of(&p, None));
        let mut q = p.clone();
        for uci in ["m8k8", "d2d4", "b7d7"] {
            let m = q.legal_moves().into_iter().find(|m| m.uci() == uci).expect(uci);
            q = q.play(m);
        }
        let f = t.update(&read_of(&q, Some(1)));
        assert!(f.changed);
        assert_eq!(t.position().unwrap().cells, q.cells);
        assert_eq!(t.position().unwrap().turn, q.turn);
    }

    #[test]
    fn a_misread_is_ignored_until_it_persists() {
        let mut t = Tracker::new();
        let mut p = Position::start();
        p.turn = 3;
        t.update(&read_of(&p, None));
        let mut bad = p.clone();
        bad.cells[rules::idx(7, 6)] = rules::piece(1, rules::QUEEN); // a piece out of nowhere
        for _ in 0..RESYNC_FRAMES - 1 {
            t.update(&read_of(&bad, Some(3)));
            assert_eq!(t.position().unwrap().cells, p.cells);
        }
        t.update(&read_of(&bad, Some(3)));
        assert_eq!(t.position().unwrap().cells, bad.cells, "a stable reading wins in the end");
    }

    #[test]
    fn joins_mid_game_by_the_highlight() {
        let mut p = Position::start();
        p.turn = 3;
        for uci in ["m8k8", "d2d4"] {
            let m = p.legal_moves().into_iter().find(|m| m.uci() == uci).expect(uci);
            p = p.play(m);
        }
        let mut t = Tracker::new();
        assert!(!t.update(&read_of(&p, None)).tracking, "no highlight: cannot tell whose turn it is");
        let f = t.update(&read_of(&p, Some(0)));
        assert!(f.tracking);
        assert_eq!(t.position().unwrap().turn, 1, "left follows the bottom player");
    }

    #[test]
    fn frames_carry_the_grid_and_scores_from_the_bottom_seat() {
        let mut p = Position::start();
        p.turn = 0;
        let line = Line { mv: p.legal_moves()[0], score: 120, depth: 3, check: false, capture: false, mate: false };
        let f = build_frame(&p, &[line], 3, true, 7, 5);
        assert_eq!(f.grid, Some(14));
        assert_eq!(f.side_to_move, "w");
        assert_eq!(f.candidates[0].score_cp, Some(120));
        p.turn = 1;
        let line = Line { mv: p.legal_moves()[0], score: 120, depth: 3, check: false, capture: false, mate: false };
        let f = build_frame(&p, &[line], 3, true, 8, 5);
        assert_eq!(f.side_to_move, "b");
        assert_eq!(f.candidates[0].score_cp, Some(-120));
    }
}
