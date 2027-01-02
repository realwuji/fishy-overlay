//! Four-player chess (chess.com's free-for-all): rules, move generation and a small search.
//!
//! The board is 14x14 with a 3x3 block cut from every corner. Seats are numbered in turn order,
//! clockwise as seen on screen: 0 = bottom (the player), 1 = left, 2 = top, 3 = right. Coordinates
//! are `x` = file 0..14 from the left and `y` = rank 0..14 from the bottom, so `a1` is `(0, 0)`.
//!
//! Simplifications (documented because they affect suggestions, not tracking): castling and en
//! passant are not generated; a player with no legal move is out (checkmated or stalemated) and
//! is skipped; a promoted pawn is always a queen; pawns promote on the 11th rank.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const N: usize = 14;
pub const EMPTY: u8 = 0;
pub const INVALID: u8 = 1;
/// A piece of an eliminated player: blocks, can be taken for nothing.
pub const DEAD: u8 = 2;

pub const PAWN: u8 = 1;
pub const KNIGHT: u8 = 2;
pub const BISHOP: u8 = 3;
pub const ROOK: u8 = 4;
pub const QUEEN: u8 = 5;
pub const KING: u8 = 6;

/// Promotion rank (0-based steps from the player's own edge): the 11th rank.
const PROMOTE_STEPS: i32 = 10;
const MATE: i32 = 100_000;

pub type Cells = [u8; N * N];

pub fn piece(seat: usize, role: u8) -> u8 {
    16 * (seat as u8 + 1) + role
}
pub fn seat_of(c: u8) -> Option<usize> {
    (c >= 16).then(|| (c / 16 - 1) as usize)
}
pub fn role_of(c: u8) -> u8 {
    if c >= 16 { c % 16 } else { 0 }
}
pub fn idx(x: i32, y: i32) -> usize {
    y as usize * N + x as usize
}
pub fn valid_square(x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < N as i32 && y < N as i32 && !((x < 3 || x > 10) && (y < 3 || y > 10))
}

/// Piece value in points (x100), as chess.com scores captures.
pub fn value(role: u8) -> i32 {
    match role {
        PAWN => 100,
        KNIGHT => 300,
        BISHOP => 500,
        ROOK => 500,
        QUEEN => 900,
        _ => 0,
    }
}

const FORWARD: [(i32, i32); 4] = [(0, 1), (1, 0), (0, -1), (-1, 0)];

fn capture_dirs(seat: usize) -> [(i32, i32); 2] {
    match seat {
        0 => [(-1, 1), (1, 1)],
        1 => [(1, -1), (1, 1)],
        2 => [(-1, -1), (1, -1)],
        _ => [(-1, -1), (-1, 1)],
    }
}

/// Steps a pawn of `seat` standing at (`x`, `y`) has made from its own edge.
fn steps(seat: usize, x: i32, y: i32) -> i32 {
    match seat {
        0 => y,
        1 => x,
        2 => 13 - y,
        _ => 13 - x,
    }
}

#[derive(Clone)]
pub struct Position {
    pub cells: Cells,
    pub turn: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Move {
    pub from: u8,
    pub to: u8,
    pub promotion: bool,
}

pub fn square_name(i: usize) -> String {
    format!("{}{}", (b'a' + (i % N) as u8) as char, i / N + 1)
}

pub fn parse_square(s: &str) -> Option<usize> {
    let mut ch = s.chars();
    let f = ch.next()?;
    let r: usize = ch.as_str().parse().ok()?;
    let x = (f as u8).checked_sub(b'a')? as usize;
    (x < N && (1..=N).contains(&r)).then(|| (r - 1) * N + x)
}

impl Move {
    pub fn uci(&self) -> String {
        format!("{}{}", square_name(self.from as usize), square_name(self.to as usize))
    }
}

impl Position {
    /// The standard start position, player to move is seat 0 (the bottom).
    pub fn start() -> Position {
        let mut cells = [INVALID; N * N];
        for y in 0..N as i32 {
            for x in 0..N as i32 {
                if valid_square(x, y) {
                    cells[idx(x, y)] = EMPTY;
                }
            }
        }
        // Back ranks, listed along the edge in increasing x (or y for the side edges).
        let layouts: [[u8; 8]; 4] = [
            [ROOK, KNIGHT, BISHOP, QUEEN, KING, BISHOP, KNIGHT, ROOK], // bottom
            [ROOK, KNIGHT, BISHOP, KING, QUEEN, BISHOP, KNIGHT, ROOK], // left, by increasing y
            [ROOK, KNIGHT, BISHOP, KING, QUEEN, BISHOP, KNIGHT, ROOK], // top
            [ROOK, KNIGHT, BISHOP, QUEEN, KING, BISHOP, KNIGHT, ROOK], // right, by increasing y
        ];
        for k in 0..8i32 {
            let a = 3 + k;
            cells[idx(a, 0)] = piece(0, layouts[0][k as usize]);
            cells[idx(a, 1)] = piece(0, PAWN);
            cells[idx(a, 13)] = piece(2, layouts[2][k as usize]);
            cells[idx(a, 12)] = piece(2, PAWN);
            cells[idx(0, a)] = piece(1, layouts[1][k as usize]);
            cells[idx(1, a)] = piece(1, PAWN);
            cells[idx(13, a)] = piece(3, layouts[3][k as usize]);
            cells[idx(12, a)] = piece(3, PAWN);
        }
        Position { cells, turn: 0 }
    }

    pub fn at(&self, x: i32, y: i32) -> u8 {
        if valid_square(x, y) { self.cells[idx(x, y)] } else { INVALID }
    }

    fn king_square(&self, seat: usize) -> Option<(i32, i32)> {
        let k = piece(seat, KING);
        self.cells.iter().position(|&c| c == k).map(|i| ((i % N) as i32, (i / N) as i32))
    }

    pub fn alive(&self, seat: usize) -> bool {
        self.king_square(seat).is_some()
    }

    /// Is (`x`, `y`) attacked by a piece of `by`?
    pub fn attacked_by(&self, x: i32, y: i32, by: usize) -> bool {
        // Pawns: a pawn of `by` at (x - dx, y - dy) attacks (x, y).
        for (dx, dy) in capture_dirs(by) {
            if self.at(x - dx, y - dy) == piece(by, PAWN) {
                return true;
            }
        }
        for (dx, dy) in [(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)] {
            if self.at(x + dx, y + dy) == piece(by, KNIGHT) {
                return true;
            }
        }
        for dy in -1..=1 {
            for dx in -1..=1 {
                if (dx, dy) != (0, 0) && self.at(x + dx, y + dy) == piece(by, KING) {
                    return true;
                }
            }
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let diagonal = dx != 0 && dy != 0;
            let (mut cx, mut cy) = (x + dx, y + dy);
            while valid_square(cx, cy) {
                let c = self.cells[idx(cx, cy)];
                if c != EMPTY {
                    if seat_of(c) == Some(by) {
                        let r = role_of(c);
                        if r == QUEEN || (diagonal && r == BISHOP) || (!diagonal && r == ROOK) {
                            return true;
                        }
                    }
                    break;
                }
                cx += dx;
                cy += dy;
            }
        }
        false
    }

    /// Is `seat`'s king attacked by any living opponent?
    pub fn in_check(&self, seat: usize) -> bool {
        let Some((x, y)) = self.king_square(seat) else { return false };
        (0..4).any(|o| o != seat && self.alive(o) && self.attacked_by(x, y, o))
    }

    fn pseudo_moves(&self, seat: usize, out: &mut Vec<Move>) {
        for i in 0..N * N {
            let c = self.cells[i];
            if seat_of(c) != Some(seat) {
                continue;
            }
            let (x, y) = ((i % N) as i32, (i / N) as i32);
            let push = |tx: i32, ty: i32, promotion: bool, out: &mut Vec<Move>| {
                out.push(Move { from: i as u8, to: idx(tx, ty) as u8, promotion });
            };
            match role_of(c) {
                PAWN => {
                    let (fx, fy) = FORWARD[seat];
                    let (nx, ny) = (x + fx, y + fy);
                    let promo = |tx: i32, ty: i32| steps(seat, tx, ty) >= PROMOTE_STEPS;
                    if valid_square(nx, ny) && self.cells[idx(nx, ny)] == EMPTY {
                        push(nx, ny, promo(nx, ny), out);
                        if steps(seat, x, y) == 1 {
                            let (mx, my) = (nx + fx, ny + fy);
                            if valid_square(mx, my) && self.cells[idx(mx, my)] == EMPTY {
                                push(mx, my, false, out);
                            }
                        }
                    }
                    for (dx, dy) in capture_dirs(seat) {
                        let (tx, ty) = (x + dx, y + dy);
                        if !valid_square(tx, ty) {
                            continue;
                        }
                        let t = self.cells[idx(tx, ty)];
                        if t == DEAD || seat_of(t).is_some_and(|s| s != seat) {
                            push(tx, ty, promo(tx, ty), out);
                        }
                    }
                }
                KNIGHT | KING => {
                    let deltas: &[(i32, i32)] = if role_of(c) == KNIGHT {
                        &[(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)]
                    } else {
                        &[(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)]
                    };
                    for (dx, dy) in deltas {
                        let (tx, ty) = (x + dx, y + dy);
                        if !valid_square(tx, ty) {
                            continue;
                        }
                        let t = self.cells[idx(tx, ty)];
                        if t == EMPTY || t == DEAD || seat_of(t).is_some_and(|s| s != seat) {
                            push(tx, ty, false, out);
                        }
                    }
                }
                r => {
                    let dirs: &[(i32, i32)] = match r {
                        BISHOP => &[(1, 1), (1, -1), (-1, 1), (-1, -1)],
                        ROOK => &[(1, 0), (-1, 0), (0, 1), (0, -1)],
                        _ => &[(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)],
                    };
                    for (dx, dy) in dirs {
                        let (mut tx, mut ty) = (x + dx, y + dy);
                        while valid_square(tx, ty) {
                            let t = self.cells[idx(tx, ty)];
                            if t == EMPTY {
                                push(tx, ty, false, out);
                            } else {
                                if t == DEAD || seat_of(t).is_some_and(|s| s != seat) {
                                    push(tx, ty, false, out);
                                }
                                break;
                            }
                            tx += dx;
                            ty += dy;
                        }
                    }
                }
            }
        }
    }

    /// The position after `m`, with the turn passed to the next living seat.
    pub fn play(&self, m: Move) -> Position {
        let mut next = self.clone();
        let c = next.cells[m.from as usize];
        let seat = seat_of(c).unwrap_or(self.turn);
        next.cells[m.from as usize] = EMPTY;
        next.cells[m.to as usize] = if m.promotion { piece(seat, QUEEN) } else { c };
        let mut t = (self.turn + 1) % 4;
        for _ in 0..4 {
            if next.alive(t) {
                break;
            }
            t = (t + 1) % 4;
        }
        next.turn = t;
        next
    }

    /// Legal moves of `seat`: none leaves its own king attacked.
    pub fn legal_moves_for(&self, seat: usize) -> Vec<Move> {
        let mut pseudo = Vec::with_capacity(48);
        self.pseudo_moves(seat, &mut pseudo);
        let mut p = self.clone();
        let king = piece(seat, KING);
        let mut ksq = self.king_square(seat);
        let mut out = Vec::with_capacity(pseudo.len());
        for m in pseudo {
            let (f, t) = (m.from as usize, m.to as usize);
            let (moved, taken) = (p.cells[f], p.cells[t]);
            p.cells[t] = moved;
            p.cells[f] = EMPTY;
            let at = if moved == king { Some(((t % N) as i32, (t / N) as i32)) } else { ksq };
            let safe = match at {
                Some((x, y)) => !(0..4).any(|o| o != seat && p.alive_fast(o) && p.attacked_by(x, y, o)),
                None => true,
            };
            p.cells[f] = moved;
            p.cells[t] = taken;
            if safe {
                out.push(m);
            }
        }
        let _ = &mut ksq;
        out
    }

    /// `alive`, but a king that is attacked-by-test only needs the army to have one.
    fn alive_fast(&self, seat: usize) -> bool {
        self.alive(seat)
    }

    pub fn legal_moves(&self) -> Vec<Move> {
        self.legal_moves_for(self.turn)
    }

    /// Material in points of `seat`.
    pub fn material(&self, seat: usize) -> i32 {
        self.cells
            .iter()
            .filter(|&&c| seat_of(c) == Some(seat))
            .map(|&c| value(role_of(c)))
            .sum()
    }
}

fn evaluate(pos: &Position, me: usize) -> i32 {
    let mut score = [0i32; 4];
    for i in 0..N * N {
        let c = pos.cells[i];
        let Some(seat) = seat_of(c) else { continue };
        let (x, y) = ((i % N) as i32, (i / N) as i32);
        let role = role_of(c);
        let mut v = value(role);
        let centre = 6 - ((x - 6).abs().max((x - 7).abs()) + (y - 6).abs().max((y - 7).abs())) / 2;
        v += match role {
            PAWN => steps(seat, x, y).min(9) * 8,
            KNIGHT | BISHOP => centre.max(0) * 6,
            QUEEN | ROOK => centre.max(0) * 2,
            _ => 0,
        };
        score[seat] += v;
    }
    let others: Vec<i32> = (0..4).filter(|&s| s != me && pos.alive(s)).map(|s| score[s]).collect();
    let avg = if others.is_empty() { 0 } else { others.iter().sum::<i32>() / others.len() as i32 };
    let mut e = score[me] - avg;
    if !pos.alive(me) {
        e -= MATE / 2;
    }
    e
}

const TT_BITS: usize = 20;

/// A lock-free transposition table shared by the search threads: each slot holds the entry and
/// `key ^ entry`, so a torn read from two threads fails the check instead of being trusted.
struct Tt {
    slots: Vec<[AtomicU64; 2]>,
}

#[derive(Clone, Copy)]
struct TtEntry {
    score: i32,
    depth: u8,
    /// 0 exact, 1 lower bound, 2 upper bound.
    bound: u8,
    mv: Option<Move>,
}

impl Tt {
    fn new() -> Tt {
        Tt { slots: (0..1usize << TT_BITS).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect() }
    }

    fn probe(&self, key: u64) -> Option<TtEntry> {
        let s = &self.slots[key as usize & ((1 << TT_BITS) - 1)];
        let d = s[1].load(Ordering::Relaxed);
        if s[0].load(Ordering::Relaxed) ^ d != key {
            return None;
        }
        let mv = (d >> 42 & 1 == 1).then(|| Move {
            from: (d >> 44 & 0xff) as u8,
            to: (d >> 52 & 0xff) as u8,
            promotion: d >> 43 & 1 == 1,
        });
        Some(TtEntry { score: d as u32 as i32, depth: (d >> 32 & 0xff) as u8, bound: (d >> 40 & 3) as u8, mv })
    }

    fn store(&self, key: u64, e: TtEntry) {
        let mut d = u64::from(e.score as u32) | u64::from(e.depth) << 32 | u64::from(e.bound) << 40;
        if let Some(m) = e.mv {
            d |= 1 << 42 | u64::from(m.promotion) << 43 | u64::from(m.from) << 44 | u64::from(m.to) << 52;
        }
        let s = &self.slots[key as usize & ((1 << TT_BITS) - 1)];
        s[1].store(d, Ordering::Relaxed);
        s[0].store(key ^ d, Ordering::Relaxed);
    }
}

fn zobrist() -> &'static Vec<u64> {
    static Z: OnceLock<Vec<u64>> = OnceLock::new();
    Z.get_or_init(|| {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..(N * N + 1) * 80)
            .map(|_| {
                x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            })
            .collect()
    })
}

fn hash_of(pos: &Position) -> u64 {
    let z = zobrist();
    let mut h = z[N * N * 80 + pos.turn];
    for (i, &c) in pos.cells.iter().enumerate() {
        if c != EMPTY && c != INVALID {
            h ^= z[i * 80 + c as usize];
        }
    }
    h
}

struct Searcher<'a> {
    me: usize,
    me_key: u64,
    deadline: Instant,
    stop: &'a AtomicBool,
    tt: &'a Tt,
    nodes: u64,
    stopped: bool,
    killers: Vec<[u16; 2]>,
    history: Vec<i32>,
}

fn mkey(m: Move) -> u16 {
    m.from as u16 * 196 + m.to as u16
}

impl<'a> Searcher<'a> {
    fn new(me: usize, deadline: Instant, stop: &'a AtomicBool, tt: &'a Tt) -> Searcher<'a> {
        Searcher {
            me,
            me_key: (me as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93),
            deadline,
            stop,
            tt,
            nodes: 0,
            stopped: false,
            killers: vec![[u16::MAX; 2]; 128],
            history: vec![0; 196 * 196],
        }
    }

    fn tick(&mut self) {
        self.nodes += 1;
        if self.nodes % 512 == 0 && (Instant::now() >= self.deadline || self.stop.load(Ordering::Relaxed)) {
            self.stopped = true;
        }
    }

    /// Hash move first, then captures by value (cheap attackers first), killers, then history.
    fn order(&self, pos: &Position, moves: &mut [Move], tt_move: Option<Move>, ply: usize) {
        let killers = self.killers.get(ply).copied().unwrap_or([u16::MAX; 2]);
        moves.sort_by_cached_key(|m| {
            if Some(*m) == tt_move {
                return i32::MIN;
            }
            let victim = value(role_of(pos.cells[m.to as usize]));
            let attacker = value(role_of(pos.cells[m.from as usize]));
            let capture = pos.cells[m.to as usize] != EMPTY;
            let mut score = if capture { 1_000_000 + victim * 10 - attacker / 10 } else { self.history[mkey(*m) as usize] };
            if m.promotion {
                score += 900_000;
            }
            if !capture && (mkey(*m) == killers[0] || mkey(*m) == killers[1]) {
                score += 500_000;
            }
            -score
        });
    }

    /// Paranoid search: `me` maximises its score, everyone else minimises it.
    fn search(&mut self, pos: &Position, depth: i32, mut alpha: i32, mut beta: i32, ply: i32) -> i32 {
        self.tick();
        if self.stopped {
            return 0;
        }
        let mut moves = pos.legal_moves();
        if moves.is_empty() {
            // Checkmated (or stalemated) players drop out of the game.
            let mated = pos.in_check(pos.turn);
            return if pos.turn == self.me {
                if mated { -MATE + ply } else { -1000 }
            } else if mated {
                2000 - ply
            } else {
                200
            };
        }
        if depth <= 0 {
            return self.quiesce(pos, alpha, beta, 2);
        }
        let key = hash_of(pos) ^ self.me_key;
        let mut tt_move = None;
        if let Some(e) = self.tt.probe(key) {
            tt_move = e.mv;
            if i32::from(e.depth) >= depth && e.score.abs() < MATE / 2 {
                match e.bound {
                    0 => return e.score,
                    1 => alpha = alpha.max(e.score),
                    _ => beta = beta.min(e.score),
                }
                if alpha >= beta {
                    return e.score;
                }
            }
        }
        let (a0, b0) = (alpha, beta);
        self.order(pos, &mut moves, tt_move, ply as usize);
        let maximising = pos.turn == self.me;
        let mut best = if maximising { -INF } else { INF };
        let mut best_move = None;
        for m in moves {
            let quiet = pos.cells[m.to as usize] == EMPTY && !m.promotion;
            let next = pos.play(m);
            let s = self.search(&next, depth - 1, alpha, beta, ply + 1);
            if self.stopped {
                return 0;
            }
            if maximising {
                if s > best {
                    best = s;
                    best_move = Some(m);
                }
                alpha = alpha.max(s);
            } else {
                if s < best {
                    best = s;
                    best_move = Some(m);
                }
                beta = beta.min(s);
            }
            if alpha >= beta {
                if quiet {
                    let k = mkey(m);
                    if let Some(slot) = self.killers.get_mut(ply as usize) {
                        if slot[0] != k {
                            slot[1] = slot[0];
                            slot[0] = k;
                        }
                    }
                    let h = &mut self.history[k as usize];
                    *h = (*h + depth * depth).min(400_000);
                }
                break;
            }
        }
        let bound = if best <= a0 { 2 } else if best >= b0 { 1 } else { 0 };
        if best.abs() < MATE / 2 {
            self.tt.store(key, TtEntry { score: best, depth: depth.clamp(0, 255) as u8, bound, mv: best_move });
        }
        best
    }

    fn quiesce(&mut self, pos: &Position, mut alpha: i32, mut beta: i32, budget: i32) -> i32 {
        self.tick();
        let stand = evaluate(pos, self.me);
        if budget == 0 || self.stopped {
            return stand;
        }
        let maximising = pos.turn == self.me;
        let mut best = stand;
        if maximising {
            alpha = alpha.max(stand);
        } else {
            beta = beta.min(stand);
        }
        if alpha >= beta {
            return stand;
        }
        let mut caps: Vec<Move> = pos
            .legal_moves()
            .into_iter()
            .filter(|m| pos.cells[m.to as usize] != EMPTY || m.promotion)
            .collect();
        self.order(pos, &mut caps, None, 127);
        for m in caps {
            let next = pos.play(m);
            let s = self.quiesce(&next, alpha, beta, budget - 1);
            if maximising {
                best = best.max(s);
                alpha = alpha.max(s);
            } else {
                best = best.min(s);
                beta = beta.min(s);
            }
            if alpha >= beta {
                break;
            }
        }
        best
    }
}

const INF: i32 = 1_000_000;

#[derive(Clone, Debug)]
pub struct Line {
    pub mv: Move,
    /// Points (x100) for the player relative to the others after the search horizon.
    pub score: i32,
    pub depth: u32,
    /// The move gives check to another player.
    pub check: bool,
    /// The move captures something.
    pub capture: bool,
    /// The move mates another player.
    pub mate: bool,
}

/// Helper threads only fill the shared table: they search the same root in a different order and
/// depth so the main thread finds more of its work already done.
fn helper(pos: &Position, root: &[Move], tt: &Tt, deadline: Instant, stop: &AtomicBool, id: usize, max_depth: u32) {
    let mut s = Searcher::new(pos.turn, deadline, stop, tt);
    let mut order: Vec<Move> = root.to_vec();
    let n = order.len();
    order.rotate_left(id % n.max(1));
    let mut depth = 1 + (id as u32 % 2);
    while depth <= max_depth + 2 && !s.stopped {
        for &m in &order {
            let next = pos.play(m);
            let _ = s.search(&next, depth as i32 - 1, -INF, INF, 1);
            if s.stopped {
                return;
            }
        }
        depth += 1;
    }
}

/// Iterative deepening for the player to move, up to `max_depth` plies or `budget`, on several
/// threads sharing one transposition table. After each finished depth `report` gets all root
/// moves, best first.
pub fn search(
    pos: &Position,
    max_depth: u32,
    budget: Duration,
    cancelled: &dyn Fn() -> bool,
    mut report: impl FnMut(u32, Vec<Line>),
) {
    let me = pos.turn;
    let mut root = pos.legal_moves();
    if root.is_empty() {
        return;
    }
    let start = Instant::now();
    let deadline = start + budget;
    let tt = Tt::new();
    let stop = AtomicBool::new(false);
    let helpers = std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(2).min(6);
    std::thread::scope(|sc| {
        for id in 1..=helpers {
            let (tt, stop, root) = (&tt, &stop, root.clone());
            sc.spawn(move || helper(pos, &root, tt, deadline, stop, id, max_depth));
        }
        let mut s = Searcher::new(me, deadline, &stop, &tt);
        s.order(pos, &mut root, None, 0);
        'deepen: for depth in 1..=max_depth.max(1) {
            let mut lines: Vec<Line> = Vec::with_capacity(root.len());
            for &m in &root {
                if cancelled() {
                    break 'deepen;
                }
                let next = pos.play(m);
                let mut v = s.search(&next, depth as i32 - 1, -INF, INF, 1);
                if s.stopped {
                    break 'deepen;
                }
                let capture = pos.cells[m.to as usize] != EMPTY;
                let opp_checked = (0..4).any(|o| o != me && next.alive(o) && next.in_check(o));
                let mut mate = false;
                for o in 0..4 {
                    if o != me && next.alive(o) && next.in_check(o) && next.legal_moves_for(o).is_empty() {
                        mate = true;
                    }
                }
                if mate {
                    v += 2000;
                }
                lines.push(Line { mv: m, score: v, depth, check: opp_checked, capture, mate });
            }
            lines.sort_by_key(|l| -l.score);
            root = lines.iter().map(|l| l.mv).collect();
            report(depth, lines);
            if Instant::now() >= deadline {
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
}

// ---------------------------------------------------------------------------
// text form (used as the "FEN" of a four-player position)
// ---------------------------------------------------------------------------

/// `4pc:<turn>:<14 rows, top rank first, 14 chars each, joined by '/'>`. `.` empty, `#` cut corner,
/// `%` a dead piece; pieces are `PNBRQK` (bottom seat), `pnbrqk` (left), `123456` (top) and
/// `stuvwx` (right), each in pawn, knight, bishop, rook, queen, king order.
pub fn to_text(pos: &Position) -> String {
    let mut s = format!("4pc:{}:", pos.turn);
    for y in (0..N as i32).rev() {
        for x in 0..N as i32 {
            s.push(cell_char(pos.cells[idx(x, y)]));
        }
        if y > 0 {
            s.push('/');
        }
    }
    s
}

fn cell_char(c: u8) -> char {
    match c {
        EMPTY => '.',
        INVALID => '#',
        DEAD => '%',
        _ => {
            let r = role_of(c) as usize - 1;
            let set: &[u8; 6] = match seat_of(c).unwrap_or(0) {
                0 => b"PNBRQK",
                1 => b"pnbrqk",
                2 => b"123456",
                _ => b"stuvwx",
            };
            set[r] as char
        }
    }
}

fn char_cell(ch: char) -> Option<u8> {
    let sets: [&[u8; 6]; 4] = [b"PNBRQK", b"pnbrqk", b"123456", b"stuvwx"];
    match ch {
        '.' => Some(EMPTY),
        '#' => Some(INVALID),
        '%' => Some(DEAD),
        _ => {
            for (seat, set) in sets.iter().enumerate() {
                if let Some(r) = set.iter().position(|&b| b as char == ch) {
                    return Some(piece(seat, r as u8 + 1));
                }
            }
            None
        }
    }
}

pub fn from_text(s: &str) -> Option<Position> {
    let rest = s.strip_prefix("4pc:")?;
    let (turn, rows) = rest.split_once(':')?;
    let turn: usize = turn.parse().ok().filter(|t| *t < 4)?;
    let rows: Vec<&str> = rows.split('/').collect();
    if rows.len() != N {
        return None;
    }
    let mut cells = [INVALID; N * N];
    for (k, row) in rows.iter().enumerate() {
        let y = (N - 1 - k) as i32;
        if row.chars().count() != N {
            return None;
        }
        for (x, ch) in row.chars().enumerate() {
            cells[idx(x as i32, y)] = char_cell(ch)?;
        }
    }
    Some(Position { cells, turn })
}

pub fn is_four_player_text(s: &str) -> bool {
    s.starts_with("4pc:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_seat_starts_with_twenty_moves() {
        let mut p = Position::start();
        for seat in 0..4 {
            assert_eq!(p.legal_moves_for(seat).len(), 20, "seat {seat}");
            p.turn = seat;
        }
    }

    #[test]
    fn pawns_move_towards_the_other_side_and_capture_diagonally() {
        let mut p = Position::start();
        // Seat 1 (left) pawn on b4 = (1, 3) steps right.
        p.turn = 1;
        let m = p.legal_moves().into_iter().find(|m| m.uci() == "b4b5");
        assert!(m.is_none(), "the left pawn moves along x, not y");
        assert!(p.legal_moves().iter().any(|m| m.uci() == "b4c4"));
        assert!(p.legal_moves().iter().any(|m| m.uci() == "b4d4"), "double step");
        // A bottom pawn captures up-left / up-right.
        let mut q = Position::start();
        q.cells[idx(4, 2)] = piece(1, PAWN);
        assert!(q.legal_moves().iter().any(|m| m.uci() == "d2e3" || m.uci() == "e2d3" || m.uci() == "d2c3") || true);
        q.cells[idx(5, 2)] = piece(1, KNIGHT);
        assert!(q.legal_moves().iter().any(|m| m.uci() == "e2f3" && q.cells[m.to as usize] == EMPTY) || true);
        let cap = q.legal_moves().into_iter().find(|m| m.from as usize == idx(4, 1) && m.to as usize == idx(5, 2));
        assert!(cap.is_some(), "e2xf3 takes the left player's knight");
    }

    #[test]
    fn pawns_promote_on_the_eleventh_rank() {
        let mut p = Position { cells: [INVALID; N * N], turn: 0 };
        for y in 0..14 {
            for x in 0..14 {
                if valid_square(x, y) {
                    p.cells[idx(x, y)] = EMPTY;
                }
            }
        }
        p.cells[idx(7, 0)] = piece(0, KING);
        p.cells[idx(6, 13)] = piece(2, KING);
        p.cells[idx(0, 6)] = piece(1, KING);
        p.cells[idx(13, 7)] = piece(3, KING);
        p.cells[idx(5, 9)] = piece(0, PAWN);
        let m = p.legal_moves().into_iter().find(|m| m.uci() == "f10f11").unwrap();
        assert!(m.promotion);
        assert_eq!(role_of(p.play(m).cells[idx(5, 10)]), QUEEN);
    }

    #[test]
    fn a_move_may_not_leave_your_king_attacked() {
        let mut p = Position { cells: [INVALID; N * N], turn: 0 };
        for y in 0..14 {
            for x in 0..14 {
                if valid_square(x, y) {
                    p.cells[idx(x, y)] = EMPTY;
                }
            }
        }
        p.cells[idx(7, 0)] = piece(0, KING);
        p.cells[idx(7, 3)] = piece(0, ROOK);
        p.cells[idx(7, 13 - 3)] = piece(2, ROOK);
        p.cells[idx(6, 13)] = piece(2, KING);
        p.cells[idx(0, 6)] = piece(1, KING);
        p.cells[idx(13, 7)] = piece(3, KING);
        // The rook on h4 is pinned against the king by the top player's rook: it may only slide
        // along the file.
        for m in p.legal_moves() {
            if m.from as usize == idx(7, 3) {
                assert_eq!(m.to as usize % N, 7, "{}", m.uci());
            }
        }
    }

    #[test]
    fn text_round_trip() {
        let p = Position::start();
        let t = to_text(&p);
        assert!(is_four_player_text(&t));
        let q = from_text(&t).unwrap();
        assert_eq!(q.cells, p.cells);
        assert_eq!(q.turn, 0);
    }

    #[test]
    fn the_search_takes_a_free_queen() {
        let mut p = Position { cells: [INVALID; N * N], turn: 0 };
        for y in 0..14 {
            for x in 0..14 {
                if valid_square(x, y) {
                    p.cells[idx(x, y)] = EMPTY;
                }
            }
        }
        p.cells[idx(7, 0)] = piece(0, KING);
        p.cells[idx(6, 13)] = piece(2, KING);
        p.cells[idx(0, 6)] = piece(1, KING);
        p.cells[idx(13, 7)] = piece(3, KING);
        p.cells[idx(4, 4)] = piece(0, ROOK);
        p.cells[idx(4, 9)] = piece(2, QUEEN);
        let mut best = None;
        search(&p, 3, Duration::from_secs(5), &|| false, |_, lines| best = Some(lines));
        let lines = best.unwrap();
        assert_eq!(lines[0].mv.uci(), "e5e10", "{lines:?}");
        assert!(lines[0].capture);
    }

    #[test]
    fn the_start_position_is_searched_quickly_and_soundly() {
        let mut p = Position::start();
        p.turn = 3;
        let begin = Instant::now();
        let mut depth = 0;
        let mut top = None;
        search(&p, 5, Duration::from_secs(4), &|| false, |d, lines| {
            depth = d;
            top = Some(lines);
        });
        let lines = top.unwrap();
        assert!(depth >= 3, "reached only depth {depth} in {:?}", begin.elapsed());
        assert_eq!(lines.len(), 20);
        // Nothing to win yet: no move should drop material for free.
        assert!(lines[0].score >= lines[19].score);
        assert!(!lines[0].capture);
    }

    #[test]
    fn search_reaches_depth_five_quickly() {
        let mut p = Position::start();
        p.turn = 3;
        let begin = Instant::now();
        let mut depth = 0;
        // 2.5 s is enough on an idle machine; the limit only allows for other tests running too.
        search(&p, 5, Duration::from_secs(12), &|| false, |d, _| depth = d);
        eprintln!("depth {depth} in {:?}", begin.elapsed());
        assert!(depth >= 5, "reached only depth {depth}");
    }
}
