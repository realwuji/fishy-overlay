//! Built-in search for positions Stockfish refuses.
//!
//! Current Stockfish rejects any position whose material could not arise from a real game
//! ("Too many pieces for WHITE"), which includes fun modes such as seven queens. Those
//! positions are still worth analysing, so a small alpha-beta search (material evaluation,
//! quiescence, MVV-LVA ordering) stands in. It is much weaker than Stockfish; it exists so the
//! arrows keep working, not to compete with it.

use crate::rules::{DROP_MOVE, Rules, on_rim, uci_of};
use crate::uci::{RawLine, Score};
use shakmaty::variant::VariantPosition;
use shakmaty::{Color, KnownOutcome, Move, Outcome, Position, Role};
use std::time::{Duration, Instant};

const INF: i32 = 1_000_000;
const MATE: i32 = 100_000;

/// Trap Door: from this move on Stockfish, which does not know the ring will drop, is replaced by
/// this search, which does.
const DROP_WATCH_MOVE: u32 = 8;
/// Plies before the drop over which pieces on the ring gradually lose their value.
const DROP_RAMP: i32 = 10;

/// Must the built-in search stand in for Stockfish here?
pub fn needs_fallback(rules: Rules, pos: &VariantPosition) -> bool {
    match rules {
        Rules::Chess => stockfish_rejects(pos),
        Rules::TrapDoor => pos.fullmoves().get() >= DROP_WATCH_MOVE || stockfish_rejects(pos),
        _ => true,
    }
}

/// Would Stockfish refuse this position? Each side may have at most eight pawns plus
/// promotions, and every promotion needs a pawn that is no longer on the board.
pub fn stockfish_rejects(pos: &VariantPosition) -> bool {
    // Stockfish has no drops, so Crazyhouse never goes to it.
    if matches!(pos, VariantPosition::Crazyhouse(_)) {
        return true;
    }
    let board = pos.board();
    [Color::White, Color::Black].into_iter().any(|c| {
        let side = board.by_color(c);
        let n = |r: Role| (board.by_role(r) & side).count() as i32;
        let extra = (n(Role::Queen) - 1).max(0)
            + (n(Role::Rook) - 2).max(0)
            + (n(Role::Bishop) - 2).max(0)
            + (n(Role::Knight) - 2).max(0);
        n(Role::Pawn) + extra > 8 || side.count() > 16
    })
}

fn value(r: Role) -> i32 {
    match r {
        Role::Pawn => 100,
        Role::Knight => 320,
        Role::Bishop => 330,
        Role::Rook => 500,
        Role::Queen => 900,
        Role::King => 0,
    }
}

fn evaluate(rules: Rules, pos: &VariantPosition) -> i32 {
    let board = pos.board();
    let mut score = 0;
    // Trap Door: how much of a ring piece's value is already gone, in percent.
    let doomed = if rules == Rules::TrapDoor && !rules.dropped(pos) {
        let moves = (DROP_MOVE - pos.fullmoves().get()) as i32;
        let plies = moves * 2 - i32::from(pos.turn() == Color::Black);
        (DROP_RAMP - plies).max(0) * 90 / DROP_RAMP
    } else {
        0
    };
    for (sq, piece) in board.clone() {
        let mut v = value(piece.role);
        // A little advancement and centrality so quiet positions still prefer something.
        let rank = if piece.color == Color::White { sq.rank() as i32 } else { 7 - sq.rank() as i32 };
        let centre = 3 - (sq.file() as i32 * 2 - 7).abs() / 2;
        v += match piece.role {
            Role::Pawn => rank * 6,
            Role::King => 0,
            _ => centre * 4,
        };
        if doomed > 0 && on_rim(sq) {
            v = if piece.role == Role::King { -6 * doomed } else { v * (100 - doomed) / 100 };
        }
        if rules == Rules::KingOfTheHill && piece.role == Role::King {
            let up = 3 - (sq.rank() as i32 * 2 - 7).abs() / 2;
            v += (centre + up) * 15;
        }
        score += if piece.color == Color::White { v } else { -v };
    }
    if let Some(pockets) = pos.pockets() {
        // A piece in hand can be dropped anywhere, which is worth a little less than having it
        // on the board only because it is not doing anything yet.
        for role in [Role::Pawn, Role::Knight, Role::Bishop, Role::Rook, Role::Queen] {
            let (w, b) = (i32::from(*pockets.white.get(role)), i32::from(*pockets.black.get(role)));
            score += (w - b) * (value(role) * 9 / 10);
        }
    }
    // In Giveaway having less is better.
    if rules == Rules::Giveaway {
        score = -score;
    }
    if pos.turn() == Color::White { score } else { -score }
}

struct Search<'a> {
    rules: Rules,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
    nodes: u64,
    stopped: bool,
}

impl Search<'_> {
    fn check(&mut self) {
        self.nodes += 1;
        if self.nodes % 2048 == 0 && (Instant::now() >= self.deadline || (self.cancelled)()) {
            self.stopped = true;
        }
    }

    fn order(moves: &mut [Move]) {
        moves.sort_by_key(|m| {
            let victim = m.capture().map_or(0, value);
            let attacker = value(m.role());
            -(victim * 10 - attacker / 10 + if m.promotion().is_some() { 800 } else { 0 })
        });
    }

    fn quiesce(&mut self, pos: &VariantPosition, mut alpha: i32, beta: i32) -> i32 {
        self.check();
        if self.stopped {
            return 0;
        }
        let stand = evaluate(self.rules, pos);
        if self.rules == Rules::Giveaway {
            return stand; // captures are compulsory, so "capture or stand pat" means nothing
        }
        if stand >= beta {
            return stand;
        }
        alpha = alpha.max(stand);
        let mut moves: Vec<Move> = self
            .rules
            .legal_moves(pos)
            .into_iter()
            .filter(|m| m.is_capture() || m.is_promotion())
            .collect();
        Self::order(&mut moves);
        for m in moves {
            let mut next = pos.clone();
            self.rules.play(&mut next, m);
            let s = -self.quiesce(&next, -beta, -alpha);
            if self.stopped {
                return 0;
            }
            if s >= beta {
                return s;
            }
            alpha = alpha.max(s);
        }
        alpha
    }

    fn negamax(&mut self, pos: &VariantPosition, depth: i32, ply: i32, mut alpha: i32, beta: i32) -> i32 {
        self.check();
        if self.stopped {
            return 0;
        }
        let mut moves = self.rules.legal_moves(pos);
        if let Outcome::Known(end) = self.rules.outcome(pos) {
            return match end {
                KnownOutcome::Draw => 0,
                KnownOutcome::Decisive { winner } if winner == pos.turn() => MATE - ply,
                KnownOutcome::Decisive { .. } => -MATE + ply,
            };
        }
        if depth <= 0 {
            return self.quiesce(pos, alpha, beta);
        }
        Self::order(&mut moves);
        let mut best = -INF;
        for m in moves {
            let mut next = pos.clone();
            self.rules.play(&mut next, m);
            let s = -self.negamax(&next, depth - 1, ply + 1, -beta, -alpha);
            if self.stopped {
                return 0;
            }
            best = best.max(s);
            alpha = alpha.max(s);
            if alpha >= beta {
                break;
            }
        }
        best
    }
}

fn score_of(v: i32) -> Score {
    if v.abs() > MATE - 1000 {
        let plies = MATE - v.abs();
        let moves = (plies + 1) / 2;
        Score::Mate(if v > 0 { moves } else { -moves })
    } else {
        Score::Cp(v)
    }
}

/// Iterative deepening to `max_depth` (or until `budget` runs out). After every finished depth
/// `report(depth, lines)` is called with up to `multi_pv` lines, best first. Returns when done
/// or when `cancelled()` turns true.
pub fn search(
    rules: Rules,
    pos: &VariantPosition,
    multi_pv: usize,
    max_depth: u32,
    budget: Duration,
    cancelled: &dyn Fn() -> bool,
    mut report: impl FnMut(u32, Vec<RawLine>),
) {
    let start = Instant::now();
    let mut s = Search { rules, deadline: start + budget, cancelled, nodes: 0, stopped: false };
    let mut root = rules.legal_moves(pos);
    Search::order(&mut root);
    for depth in 1..=max_depth.max(1) {
        let mut scored: Vec<(Move, i32)> = Vec::new();
        for m in &root {
            let mut next = pos.clone();
            rules.play(&mut next, m.clone());
            // Full window per root move so every line carries a true score.
            let v = -s.negamax(&next, depth as i32 - 1, 1, -INF, INF);
            if s.stopped {
                return;
            }
            scored.push((m.clone(), v));
        }
        scored.sort_by_key(|(_, v)| -*v);
        let elapsed = start.elapsed().as_secs_f64().max(0.001);
        let nps = (s.nodes as f64 / elapsed) as u64;
        let lines = scored
            .iter()
            .take(multi_pv.max(1))
            .enumerate()
            .map(|(i, (m, v))| RawLine {
                multipv: i as u32 + 1,
                depth,
                seldepth: depth,
                score: score_of(*v),
                nodes: s.nodes,
                nps,
                pv: vec![uci_of(m)],
                wdl: None,
            })
            .collect();
        report(depth, lines);
        // Keep the best move first so the next depth starts with it.
        root = scored.into_iter().map(|(m, _)| m).collect();
        if Instant::now() >= s.deadline {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(fen: &str) -> VariantPosition {
        crate::uci::parse_position(fen).unwrap().1
    }

    #[test]
    fn rejects_what_stockfish_rejects() {
        assert!(stockfish_rejects(&pos("qqqqkqqq/pppppppp/8/8/8/8/PPPPPPPP/QQQQKQQQ w - - 0 1")));
        assert!(stockfish_rejects(&pos("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNQ w - - 0 1")));
        assert!(!stockfish_rejects(&pos("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w - - 0 1")));
        assert!(!stockfish_rejects(&pos("4k3/8/8/8/8/8/8/QQQQKQQQ w - - 0 1")));
    }

    #[test]
    fn takes_a_hanging_queen_and_finds_mate() {
        let p = pos("4k3/8/8/3q4/8/8/8/3QK3 w - - 0 1");
        let mut best = None;
        search(Rules::split("").0, &p, 1, 4, Duration::from_secs(5), &|| false, |_, l| best = Some(l));
        assert_eq!(best.unwrap()[0].pv[0], "d1d5");
        let p = pos("6k1/5ppp/8/8/8/8/8/R3K3 w - - 0 1");
        let mut best = None;
        search(Rules::split("").0, &p, 1, 4, Duration::from_secs(5), &|| false, |_, l| best = Some(l));
        let l = best.unwrap();
        assert_eq!(l[0].pv[0], "a1a8");
        assert_eq!(l[0].score, Score::Mate(1));
    }

    #[test]
    fn crazyhouse_drops_are_searched() {
        // White to move, a queen in hand: the drop Q@d7 is mate.
        let p = pos("3k4/8/3K4/8/8/8/8/8[Q] w - - 0 1");
        assert!(stockfish_rejects(&p));
        let mut best = None;
        search(Rules::split("").0, &p, 1, 3, Duration::from_secs(5), &|| false, |_, l| best = Some(l));
        let l = best.unwrap();
        assert!(l[0].pv[0].contains('@'), "{:?}", l[0].pv);
        assert_eq!(l[0].score, Score::Mate(1));
    }

    #[test]
    fn analyses_a_seven_queen_start() {
        let p = pos("qqqqkqqq/pppppppp/8/8/8/8/PPPPPPPP/QQQQKQQQ w - - 0 1");
        let mut got = Vec::new();
        search(Rules::split("").0, &p, 3, 4, Duration::from_secs(5), &|| false, |_, l| got = l);
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn trap_door_king_leaves_the_ring_in_time() {
        // Black's 12th move comes next, then the ring falls: White's king has to step off g1 now.
        let r = Rules::TrapDoor;
        let p = r.parse("r6r/pppqkpbp/2np1np1/4p3/4P3/2NP1NP1/PPPQ1P1P/R5KR w - - 0 12").unwrap();
        assert!(needs_fallback(r, &p));
        let mut best = None;
        search(r, &p, 1, 3, Duration::from_secs(5), &|| false, |_, l| best = Some(l));
        let m = r.find_move(&p, &best.unwrap()[0].pv[0]).unwrap();
        let mut q = p.clone();
        r.play(&mut q, m);
        let king = q.board().king_of(Color::White).unwrap();
        assert!(!on_rim(king), "king left on {king}");
    }
}
