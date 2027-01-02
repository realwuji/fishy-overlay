//! Position tracking: noisy per-frame placements in, legal game positions out.
//!
//! The tracker keeps a line of legal positions (`entries`, with a `cursor` so
//! that takebacks and analysis-board navigation can step back *and forward*
//! again) and explains every new stable reading as one of, in this order:
//!
//! 1. the current position (nothing happened);
//! 2. one legal move from it (castling, en passant and promotion included -
//!    the move is found by comparing the reading with every legal successor, so
//!    rights and en-passant state always follow from real play);
//! 3. an earlier or later position of the same line (takeback / navigation);
//! 4. the standard start position (new game);
//! 5. two legal moves (a move and the reply between two frames);
//! 6. a transient board (a piece lifted or dragged, however long): ignored,
//!    never adopted;
//! 7. otherwise it counts as *unreconciled*; after a few stable frames the
//!    state becomes `Lost` and after [`RESYNC_FRAMES`] the tracker resyncs:
//!    1-3 legal plies from the current position, 1-2 plies from any earlier
//!    position, finally adoption of the placement itself as a brand new
//!    position (both kings required; side to move from the last-move highlight
//!    (`Reading::mover_hint`) when there is one, otherwise guessed).
//!
//! Orientation: the tracker can notice a turned board by itself (a rotated start position, a reading
//! that is a legal continuation only when rotated), but inside `orient::BoardPipeline` that is locked
//! off (`lock_orientation`) and the orientation decision there takes precedence.
//!
//! Readings are only trusted after two identical consecutive frames, and
//! `'?'` squares are wildcards: they match anything, so an arrow head hiding
//! a square does not freeze tracking. A hidden promotion piece resolves to a
//! queen, the overwhelmingly common choice.

use crate::recognize::{Orientation, Placement, Reading};
use crate::trapdoor::TrapSigns;
use serde::{Deserialize, Serialize};
use fishy_engine::rules::{DROP_MOVE, Rules, on_rim, pockets_of, with_pockets};
use shakmaty::variant::VariantPosition;
use shakmaty::{
    CastlingMode, Color, EnPassantMode, File, Move, Position, Rank, Role, Square, fen::Fen,
};

/// The rules in play: normal chess, or Crazyhouse (captured pieces go to the capturer's pocket
/// and can be dropped on any empty square).
type Chess = VariantPosition;

/// Stable-but-unexplained frames after which the tracker resyncs.
pub const RESYNC_FRAMES: u32 = 6;
/// Frames of an unexplained placement before the state is reported as `Lost`.
const LOST_FRAMES: u32 = 3;
/// Frames the Trap Door countdown and the board must agree with themselves before the move number is corrected.
const SIGN_FRAMES: u32 = 3;
/// Readings below this mean confidence are ignored.
const MIN_CONFIDENCE: f32 = 0.45;
/// Readings with more `?` squares than this are ignored.
const MAX_UNKNOWN: usize = 10;
/// Identical stable frames a two-square "piece in hand" look-alike is tolerated for. A real drag
/// leaves one square empty; a change that also fills a square is a position change.
const LIFT_GHOST_FRAMES: u32 = 40;
/// Identical stable frames a single emptied square is tolerated for (a piece held while thinking).
const LIFT_HOLD_FRAMES: u32 = 1200;
/// Maximum number of positions kept for takebacks.
const MAX_ENTRIES: usize = 800;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TrackState {
    /// Waiting for a start position / templates.
    NeedsCalibration,
    /// Placement could not be reconciled with legal play; waiting for a stable reading.
    Lost,
    Tracking,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tracked {
    pub state: TrackState,
    /// Full FEN with side to move, castling and en-passant inferred from move history.
    pub fen: Option<String>,
    /// UCI of the last inferred move.
    pub last_move: Option<String>,
    pub orientation: Orientation,
    pub confidence: f32,
}

#[derive(Clone)]
struct Entry {
    pos: Chess,
    placement: Placement,
    last_move: Option<String>,
}

/// Turns noisy per-frame placements into a legal game position. Rejects
/// transient readings (animations, drags), infers moves by diffing against the
/// previous legal position, and resynchronises from a stable placement when lost.
pub struct PositionTracker {
    state: TrackState,
    entries: Vec<Entry>,
    cursor: usize,
    orientation: Orientation,
    confidence: f32,
    pending: Option<Placement>,
    pending_count: u32,
    unmatched: Option<Placement>,
    unreconciled: u32,
    transient: u32,
    /// Consecutive stable frames spent in the "piece in hand" branch for `transient_key`.
    transient_key: Option<Placement>,
    /// Side to move of the last known position (hint when adopting a new one).
    turn_hint: Color,
    /// Colour that just moved according to the last-move highlight of the latest reading.
    mover_hint: Option<Color>,
    /// The orientation is decided elsewhere (see `orient.rs`); never second-guess it.
    orientation_locked: bool,
    /// The rules of the game on the board.
    rules: Rules,
    /// Pocket contents read from the screen (FEN pocket letters, e.g. "Qpp"), used only when a
    /// position has to be adopted from the picture alone.
    pocket_hint: Option<String>,
    /// Trap Door: countdown and outer ring as last seen, and for how many frames.
    signs: TrapSigns,
    signs_count: u32,
}

// ---------------------------------------------------------------------------
// placement helpers
// ---------------------------------------------------------------------------

fn square_of(index: usize) -> Square {
    Square::from_coords(
        File::new((index % 8) as u32),
        Rank::new(7 - (index / 8) as u32),
    )
}

fn placement_of(pos: &Chess) -> Placement {
    let board = pos.board();
    let mut p = ['.'; 64];
    for (i, c) in p.iter_mut().enumerate() {
        if let Some(piece) = board.piece_at(square_of(i)) {
            *c = piece.char();
        }
    }
    p
}

/// Number of squares where both sides are known and differ.
fn known_diff(a: &Placement, reading: &Placement) -> usize {
    a.iter()
        .zip(reading)
        .filter(|(x, y)| **y != '?' && x != y)
        .count()
}

fn compatible(a: &Placement, reading: &Placement) -> bool {
    known_diff(a, reading) == 0
}

/// The placement seen from the other side of the board (a 180 degree turn).
fn rotated(p: &Placement) -> Placement {
    let mut r = *p;
    for (i, c) in p.iter().enumerate() {
        r[63 - i] = *c;
    }
    r
}

fn flip(o: Orientation) -> Orientation {
    match o {
        Orientation::White => Orientation::Black,
        Orientation::Black => Orientation::White,
    }
}

fn start_placement(rules: Rules) -> Placement {
    placement_of(&rules.start())
}

/// Trap Door: nothing stands on the outer ring.
fn ring_empty(p: &Placement) -> bool {
    (0..64).all(|i| !on_rim(square_of(i)) || p[i] == '.')
}

fn fen_of(pos: &Chess) -> String {
    Fen::from_position(pos, EnPassantMode::Legal).to_string()
}

fn uci_of(m: &Move) -> String {
    m.to_uci(CastlingMode::Standard).to_string()
}

fn other(c: Color) -> Color {
    match c {
        Color::White => Color::Black,
        Color::Black => Color::White,
    }
}

/// Legal continuations of `pos` of exactly `plies` plies whose resulting
/// placement is compatible with `reading`.
fn search(
    rules: Rules,
    pos: &Chess,
    reading: &Placement,
    plies: usize,
    path: &mut Vec<Move>,
    out: &mut Vec<(Vec<Move>, Chess)>,
) {
    for m in rules.legal_moves(pos) {
        let mut next = pos.clone();
        rules.play(&mut next, m);
        let pl = placement_of(&next);
        path.push(m);
        if plies == 1 {
            if compatible(&pl, reading) {
                out.push((path.clone(), next));
            }
        } else if known_diff(&pl, reading) <= rules_reach(rules, pos) * (plies - 1) {
            search(rules, &next, reading, plies - 1, path, out);
        }
        path.pop();
    }
}

/// Most squares one move can change: castling changes four, an Atomic capture up to ten, and the
/// last Trap Door move before the drop takes the whole ring with it.
fn rules_reach(rules: Rules, pos: &Chess) -> usize {
    match rules {
        Rules::Atomic => 10,
        Rules::TrapDoor if pos.fullmoves().get() + 1 == DROP_MOVE => 32,
        _ => 4,
    }
}

/// Resolve several explanations of one reading: promotions to anything but a
/// queen are only chosen when the picture says so (i.e. they are the only match).
fn pick(mut matches: Vec<(Vec<Move>, Chess)>) -> Option<(Vec<Move>, Chess)> {
    match matches.len() {
        0 => None,
        1 => matches.pop(),
        _ => {
            let queenish = |(path, _): &(Vec<Move>, Chess)| {
                path.iter()
                    .all(|m| m.promotion().is_none_or(|r| r == Role::Queen))
            };
            let idx = matches.iter().position(queenish).unwrap_or(0);
            Some(matches.swap_remove(idx))
        }
    }
}

/// Kings and piece counts that fit the rules: the minimum to adopt a placement.
fn plausible(p: &Placement, rules: Rules) -> bool {
    let count = |c: char| p.iter().filter(|&&x| x == c).count();
    rules.kings_ok(Color::White, count('K'))
        && rules.kings_ok(Color::Black, count('k'))
        && !too_many(p, rules)
        && !p.contains(&'?')
}

/// More men of one colour than these rules allow.
fn too_many(p: &Placement, rules: Rules) -> bool {
    [Color::White, Color::Black].into_iter().any(|c| {
        let (men, pawns) = rules.limits(c);
        let mine = |x: &&char| x.is_ascii_alphabetic() && x.is_ascii_uppercase() == c.is_white();
        p.iter().filter(mine).count() > men
            || p.iter().filter(mine).filter(|x| x.eq_ignore_ascii_case(&'p')).count() > pawns
    })
}

fn castling_field(p: &Placement) -> String {
    let mut s = String::new();
    if p[60] == 'K' && p[63] == 'R' {
        s.push('K');
    }
    if p[60] == 'K' && p[56] == 'R' {
        s.push('Q');
    }
    if p[4] == 'k' && p[7] == 'r' {
        s.push('k');
    }
    if p[4] == 'k' && p[0] == 'r' {
        s.push('q');
    }
    if s.is_empty() {
        s.push('-');
    }
    s
}

/// Who is to move in a position still close to the start, judged from how many men each side
/// has moved (White moves first, so equal counts mean White). `None` once material is missing or
/// the position is too far from the start for the count to mean anything.
fn opening_turn(p: &Placement, rules: Rules) -> Option<Color> {
    let start = start_placement(rules);
    let men = |p: &Placement| p.iter().filter(|c| c.is_ascii_alphabetic()).count();
    if men(p) != men(&start) {
        return None;
    }
    let off = |white: bool| {
        (0..64)
            .filter(|&i| start[i].is_ascii_uppercase() == white && start[i].is_ascii_alphabetic() && p[i] != start[i])
            .count()
    };
    let (w, b) = (off(true), off(false));
    if w + b > 6 {
        return None;
    }
    match w.cmp(&b) {
        std::cmp::Ordering::Equal => Some(Color::White),
        std::cmp::Ordering::Greater => Some(Color::Black),
        std::cmp::Ordering::Less => None,
    }
}

/// Build a position from a bare placement. Castling rights are assumed when
/// king and rook stand on their home squares; the side to move is `hint` unless
/// only the other side makes a legal position.
#[allow(clippy::result_large_err)]
fn position_from_placement(
    p: &Placement,
    hint: Color,
    rules: Rules,
    pockets: Option<&str>,
) -> Option<Chess> {
    let mut board = String::new();
    for rank in 0..8 {
        let mut empty = 0;
        for file in 0..8 {
            let c = p[rank * 8 + file];
            if c == '.' {
                empty += 1;
            } else {
                if empty > 0 {
                    board.push_str(&empty.to_string());
                    empty = 0;
                }
                board.push(c);
            }
        }
        if empty > 0 {
            board.push_str(&empty.to_string());
        }
        if rank < 7 {
            board.push('/');
        }
    }
    let mut castling = castling_field(p);
    // Which move it is only matters to Trap Door: an empty ring has dropped; otherwise the men
    // that left home give the earliest it can be.
    let mut number = 1;
    if rules == Rules::TrapDoor {
        if ring_empty(p) {
            number = DROP_MOVE;
            castling = "-".to_owned();
        } else {
            let start = start_placement(rules);
            let moved = (0..64).filter(|&i| start[i].is_ascii_alphabetic() && p[i] != start[i]).count() as u32;
            number = (moved / 2 + 1).min(DROP_MOVE - 1);
        }
    }
    if rules == Rules::Giveaway {
        castling = "-".to_owned(); // no castling in Giveaway
    }
    let try_turn = |turn: Color| -> Option<Chess> {
        let bank = if rules.has_pockets() { format!("[{}]", pockets.unwrap_or_default()) } else { String::new() };
        let fen = format!(
            "{board}{bank} {} {castling} - 0 {number}",
            if turn == Color::White { 'w' } else { 'b' }
        );
        // (Seven queens, all-knights... have more promoted pieces than a game could produce;
        // `parse` accepts those.)
        rules.parse(&fen).ok()
    };
    // A side whose opponent is in check must be the one to move.
    let (first, second) = (hint, other(hint));
    match (try_turn(first), try_turn(second)) {
        (Some(a), Some(b)) => Some(if b.is_check() && !a.is_check() { b } else { a }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

// ---------------------------------------------------------------------------
// tracker
// ---------------------------------------------------------------------------

impl PositionTracker {
    pub fn new() -> Self {
        PositionTracker {
            state: TrackState::NeedsCalibration,
            entries: Vec::new(),
            cursor: 0,
            orientation: Orientation::White,
            confidence: 0.0,
            pending: None,
            pending_count: 0,
            unmatched: None,
            unreconciled: 0,
            transient: 0,
            transient_key: None,
            turn_hint: Color::White,
            mover_hint: None,
            orientation_locked: false,
            rules: Rules::Chess,
            pocket_hint: None,
            signs: TrapSigns::default(),
            signs_count: 0,
        }
    }

    /// A tracker for a game played under `rules` (drops are tracked like any other legal move).
    pub fn with_variant(rules: Rules) -> Self {
        PositionTracker { rules, ..Self::new() }
    }

    /// The pockets seen on screen in the latest frame (FEN letters, upper case = White's).
    /// `None` clears it. Only used to adopt a position without a move history.
    pub fn set_pocket_hint(&mut self, pockets: Option<String>) {
        self.pocket_hint = pockets;
    }

    /// Trap Door: what the latest frame shows of the countdown and the outer ring.
    pub fn set_trap_signs(&mut self, signs: TrapSigns) {
        if signs == self.signs {
            self.signs_count = self.signs_count.saturating_add(1);
        } else {
            self.signs = signs;
            self.signs_count = 1;
        }
    }

    /// Trap Door: the countdown beside the board says which move it is, so the drop is expected
    /// at the right time even in a game joined midway.
    fn sync_move_number(&mut self, p: &Placement) {
        let (Some(left @ 0..=12), true) = (self.signs.moves_left, self.signs_count >= SIGN_FRAMES) else { return };
        if self.rules != Rules::TrapDoor
            || self.signs.ring != Some(true)
            || self.state != TrackState::Tracking
            || self.pending_count < SIGN_FRAMES
        {
            return;
        }
        let Some(cur) = self.current().filter(|e| compatible(&e.placement, p)) else { return };
        // "Next move" is always Black's twelfth, and before the first move it is White's turn.
        let turn = match left {
            0 => Color::Black,
            12 => Color::White,
            _ => cur.pos.turn(),
        };
        let number = if turn == Color::White { DROP_MOVE - left } else { DROP_MOVE - 1 - left };
        let old = cur.pos.fullmoves().get();
        if number == old && turn == cur.pos.turn() {
            return;
        }
        let Some(fixed) = self.rules.renumbered(&cur.pos, number, turn) else { return };
        // The other positions of the game are off by as much.
        let (rules, cursor) = (self.rules, self.cursor);
        for (i, e) in self.entries.iter_mut().enumerate() {
            if i == cursor {
                e.pos = fixed.clone();
            } else if !rules.dropped(&e.pos)
                && let Some(n) = (e.pos.fullmoves().get() + number).checked_sub(old)
                && let Some(pos) = rules.renumbered(&e.pos, n.min(DROP_MOVE - 1), e.pos.turn())
            {
                e.pos = pos;
            }
        }
        self.turn_hint = turn;
    }

    /// Hand the orientation decision to the caller.
    ///
    /// Precedence of the two mechanisms that can notice a turned board: an authority outside the
    /// tracker (manual choice, coordinate labels, structural evidence or calibration, see
    /// `orient::BoardPipeline`) always wins. While locked, the tracker trusts `Reading::orientation`
    /// and never explains a reading by rotating it 180 degrees, so the two cannot fight. Unlocked
    /// (the default, for standalone use) the tracker keeps recognising a start position seen from
    /// black's side and a board that was turned around mid-game on its own.
    pub fn lock_orientation(&mut self, locked: bool) {
        self.orientation_locked = locked;
    }

    fn clear_counters(&mut self) {
        self.pending = None;
        self.pending_count = 0;
        self.unmatched = None;
        self.unreconciled = 0;
        self.transient = 0;
        self.transient_key = None;
    }

    fn install(&mut self, pos: Chess, last_move: Option<String>) {
        self.turn_hint = pos.turn();
        self.entries = vec![Entry {
            placement: placement_of(&pos),
            pos,
            last_move,
        }];
        self.cursor = 0;
        self.state = TrackState::Tracking;
        self.clear_counters();
    }

    /// Start tracking from the standard start position with `white_to_move = true`.
    pub fn reset_to_start(&mut self) {
        self.install(self.rules.start(), None);
    }

    /// Start from an arbitrary known FEN (e.g. puzzle/analysis boards).
    #[allow(clippy::result_large_err)]
    pub fn reset_to_fen(&mut self, fen: &str) -> Result<(), String> {
        let pos = self.rules.parse(fen).map_err(|e| format!("illegal position: {e}"))?;
        self.install(pos, None);
        Ok(())
    }

    fn current(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    fn snapshot(&self) -> Tracked {
        let tracking = self.state == TrackState::Tracking;
        let cur = self.current().filter(|_| tracking);
        Tracked {
            state: self.state.clone(),
            fen: cur.map(|e| fen_of(&e.pos)),
            last_move: cur.and_then(|e| e.last_move.clone()),
            orientation: self.orientation,
            confidence: self.confidence,
        }
    }

    /// Append the positions along `path` after the cursor (dropping any redo line).
    fn advance(&mut self, path: &[Move], from: &Chess) {
        self.entries.truncate(self.cursor + 1);
        let mut pos = from.clone();
        for m in path {
            let uci = uci_of(m);
            self.rules.play(&mut pos, *m);
            self.entries.push(Entry {
                placement: placement_of(&pos),
                pos: pos.clone(),
                last_move: Some(uci),
            });
        }
        if self.entries.len() > MAX_ENTRIES {
            let drop = self.entries.len() - MAX_ENTRIES;
            self.entries.drain(..drop);
        }
        self.cursor = self.entries.len() - 1;
        self.turn_hint = self.entries[self.cursor].pos.turn();
    }

    fn recovered(&mut self) {
        self.state = TrackState::Tracking;
        self.unmatched = None;
        self.unreconciled = 0;
        self.transient = 0;
        self.transient_key = None;
    }

    /// Nearest other entry (by distance from the cursor) compatible with `p`.
    fn find_entry(&self, p: &Placement) -> Option<usize> {
        (1..self.entries.len()).find_map(|d| {
            let before = self
                .cursor
                .checked_sub(d)
                .filter(|&i| compatible(&self.entries[i].placement, p));
            let after = Some(self.cursor + d)
                .filter(|&i| i < self.entries.len() && compatible(&self.entries[i].placement, p));
            before.or(after)
        })
    }

    fn adopt(&mut self, p: &Placement) -> bool {
        if !plausible(p, self.rules) {
            return false;
        }
        // Without move history the pockets can only come from the screen; guessing them empty
        // would make every later drop look illegal.
        // (A full board of 32 men leaves nothing to be in a pocket.)
        let pockets = self
            .pocket_hint
            .clone()
            .or_else(|| (p.iter().filter(|c| c.is_ascii_alphabetic()).count() == 32).then(String::new))
            // Bughouse pockets are read again every frame, so empty ones are a fine start.
            .or_else(|| (self.rules == Rules::Bughouse).then(String::new));
        if self.rules.has_pockets() && pockets.is_none() {
            return false;
        }
        // Joining a game in progress: the side that did NOT make the highlighted last move is to
        // move. Without a highlight, keep the previous guess (corrected by the first move).
        let turn = self
            .mover_hint
            .map(other)
            .or_else(|| opening_turn(p, self.rules))
            .unwrap_or(self.turn_hint);
        match position_from_placement(p, turn, self.rules, pockets.as_deref()) {
            Some(pos) => {
                self.install(pos, None);
                true
            }
            None => false,
        }
    }

    /// The position to look for the next move in. In Bughouse a piece may arrive from the
    /// partner and be dropped between two looks at the pocket, so any drop is allowed.
    fn searchable(&self, pos: &Chess) -> Chess {
        if self.rules != Rules::Bughouse {
            return pos.clone();
        }
        let mut pockets = pos.pockets().copied().unwrap_or_default();
        for side in [&mut pockets.white, &mut pockets.black] {
            for n in [&mut side.pawn, &mut side.knight, &mut side.bishop, &mut side.rook, &mut side.queen] {
                *n = (*n).max(1);
            }
        }
        with_pockets(pos, pockets)
    }

    /// Bughouse: the pockets are whatever the screen shows.
    fn sync_pockets(&mut self) {
        if self.rules != Rules::Bughouse {
            return;
        }
        let Some(hint) = self.pocket_hint.as_deref().map(pockets_of) else { return };
        let cursor = self.cursor;
        if let Some(e) = self.entries.get_mut(cursor)
            && e.pos.pockets() != Some(&hint)
        {
            e.pos = with_pockets(&e.pos, hint);
        }
    }

    /// Trap Door: the ring is gone although the game was joined without knowing the move number.
    fn explain_drop(&mut self, p: &Placement, cur: &Entry) -> bool {
        if self.rules != Rules::TrapDoor || self.signs.ring == Some(true) || self.rules.dropped(&cur.pos) || !ring_empty(p) || ring_empty(&cur.placement) {
            return false;
        }
        let mut level = vec![(cur.pos.clone(), cur.last_move.clone())];
        for _ in 0..3 {
            let mut next = Vec::new();
            for (pos, last) in &level {
                let fallen = Rules::drop_ring(pos);
                if compatible(&placement_of(&fallen), p) {
                    self.install(fallen, last.clone());
                    return true;
                }
                for m in self.rules.legal_moves(pos) {
                    let mut after = pos.clone();
                    after.play_unchecked(m);
                    // Only lines that can still lead to `p` inside the ring.
                    let pl = placement_of(&after);
                    let off = (0..64).filter(|&i| !on_rim(square_of(i)) && p[i] != '?' && pl[i] != p[i]).count();
                    if off <= 2 {
                        next.push((after, Some(uci_of(&m))));
                    }
                }
            }
            level = next;
        }
        false
    }

    /// Trap Door: what the fallen ring looks like is not chess squares, so once it is gone it is
    /// read as empty. It counts as gone when the game says so, or when no man is left on it, or
    /// when several men vanished from it at once.
    fn mask_ring(&self, p: &mut Placement) -> bool {
        if self.rules != Rules::TrapDoor {
            return false;
        }
        let ring = || (0..64).filter(|&i| on_rim(square_of(i)));
        let no_men = || ring().all(|i| !p[i].is_ascii_alphabetic());
        let gone = match self.current() {
            _ if self.signs.ring == Some(false) => true,
            _ if self.signs.ring == Some(true) => false,
            Some(e) if self.rules.dropped(&e.pos) => {
                // (A new game puts the whole ring back.)
                ring().filter(|&i| p[i].is_ascii_alphabetic()).count() < 12
            }
            Some(e) => ring().filter(|&i| e.placement[i] != '.' && e.placement[i] != p[i]).count() >= 3 || no_men(),
            None => no_men(),
        };
        if gone {
            for i in ring() {
                p[i] = '.';
            }
        }
        gone
    }

    /// Explain `p` as nothing, one move, a takeback/navigation, a new game or two moves.
    /// Applies the explanation and returns `true` when one was found.
    fn explain(&mut self, p: &Placement, cur: &Entry) -> bool {
        if compatible(&cur.placement, p) {
            self.recovered();
            return true;
        }
        if !p.contains(&'?') && *p == start_placement(self.rules) {
            self.reset_to_start();
            return true;
        }
        let base = self.searchable(&cur.pos);
        // One legal move.
        let mut found = Vec::new();
        search(self.rules, &base, p, 1, &mut Vec::new(), &mut found);
        if let Some((path, _)) = pick(found) {
            self.advance(&path, &base);
            self.recovered();
            return true;
        }
        // Takeback / navigation along the known line.
        if let Some(i) = self.find_entry(p) {
            self.cursor = i;
            self.turn_hint = self.entries[i].pos.turn();
            self.recovered();
            return true;
        }
        // A move plus the reply between two frames.
        let mut found = Vec::new();
        search(self.rules, &base, p, 2, &mut Vec::new(), &mut found);
        if let Some((path, _)) = pick(found) {
            self.advance(&path, &base);
            self.recovered();
            return true;
        }
        false
    }

    /// Process a reading that has been identical for at least two frames.
    fn process_stable(&mut self, p: &Placement) {
        let Some(cur) = self.current().cloned() else {
            // Not calibrated: join the game wherever it is. A start position seen from black's
            // side is recognised as such instead of being adopted upside down.
            if !self.orientation_locked && !p.contains(&'?') && *p == rotated(&start_placement(self.rules)) {
                self.orientation = flip(self.orientation);
                self.pending = None;
                self.pending_count = 0;
                self.reset_to_start();
            } else {
                self.adopt(p);
            }
            return;
        };
        if self.explain(p, &cur) || self.explain_drop(p, &cur) {
            return;
        }
        // The board may have been turned around (a new game as the other colour): the same
        // reading seen from the other side must then be a legal continuation.
        if !self.orientation_locked {
            let r = rotated(p);
            if self.explain(&r, &cur) {
                self.orientation = flip(self.orientation);
                self.pending = None;
                self.pending_count = 0;
                return;
            }
        }
        // The side to move was guessed wrong when the game was joined (or the same side moved
        // twice on an analysis board): a legal move by the other side explains the reading.
        if let Ok(swapped) = self.searchable(&cur.pos).swap_turn() {
            let mut found = Vec::new();
            search(self.rules, &swapped, p, 1, &mut Vec::new(), &mut found);
            if let Some((path, _)) = pick(found) {
                self.install(swapped.clone(), None);
                self.advance(&path, &swapped);
                self.recovered();
                return;
            }
        }
        // Piece in hand (lifted, dragged, sliding): not a new position.
        let diff: Vec<usize> = (0..64)
            .filter(|&i| p[i] != '?' && cur.placement[i] != p[i])
            .collect();
        let emptied = diff.iter().any(|&i| p[i] == '.' && cur.placement[i] != '.');
        if diff.len() <= 2 && emptied {
            // Holding a piece while thinking can take long, but a reading that also fills a
            // square is only a drag ghost for a short while; both are bounded so that a changed
            // board can never leave a stale position reported as `Tracking` forever.
            if self.transient_key.as_ref() == Some(p) {
                self.transient = self.transient.saturating_add(1);
            } else {
                self.transient_key = Some(*p);
                self.transient = 1;
            }
            let limit = if diff.len() == 1 {
                LIFT_HOLD_FRAMES
            } else {
                LIFT_GHOST_FRAMES
            };
            if self.transient <= limit {
                return;
            }
        }
        // Unexplained.
        if self.unmatched.as_ref() == Some(p) {
            self.unreconciled += 1;
        } else {
            self.unmatched = Some(*p);
            self.unreconciled = 1;
        }
        if self.unreconciled >= LOST_FRAMES {
            self.state = TrackState::Lost;
        }
        if self.unreconciled >= RESYNC_FRAMES {
            self.resync(p);
        }
    }

    /// Try hard to explain `p`, then fall back to adopting it.
    fn resync(&mut self, p: &Placement) {
        // 3 plies from the current position.
        if let Some(cur) = self.current().cloned() {
            let mut found = Vec::new();
            // (With both pockets open to any drop three plies are far too many lines.)
            let plies = if self.rules == Rules::Bughouse { 2 } else { 3 };
            search(self.rules, &cur.pos, p, plies, &mut Vec::new(), &mut found);
            if let Some((path, _)) = pick(found) {
                self.advance(&path, &cur.pos);
                self.recovered();
                return;
            }
            // A deviation from an earlier point of the game (analysis board).
            for i in (0..self.entries.len()).rev() {
                if i == self.cursor {
                    continue;
                }
                let base = self.entries[i].clone();
                let mut found = Vec::new();
                search(self.rules, &base.pos, p, 1, &mut Vec::new(), &mut found);
                if let Some((path, _)) = pick(found) {
                    self.cursor = i;
                    self.advance(&path, &base.pos);
                    self.recovered();
                    return;
                }
            }
        }
        // `install` (inside adopt) sets Tracking and clears the counters.
        self.adopt(p);
    }

    pub fn update(&mut self, reading: &Reading) -> Tracked {
        self.orientation = reading.orientation;
        self.confidence = reading.confidence;
        self.mover_hint = match reading.mover_hint {
            Some('w') => Some(Color::White),
            Some('b') => Some(Color::Black),
            _ => None,
        };
        let mut placement = reading.placement;
        let ring_gone = self.mask_ring(&mut placement);
        // The fallen ring (28 of 64 squares) cannot be read and drags the average down.
        let min_confidence = if ring_gone { MIN_CONFIDENCE * 0.5 } else { MIN_CONFIDENCE };
        let unknown = placement.iter().filter(|&&c| c == '?').count();
        // More pieces of one colour than a game can contain: the colours were misread.
        let impossible = too_many(&placement, self.rules);
        if reading.confidence < min_confidence || unknown > MAX_UNKNOWN || impossible {
            self.pending = None;
            self.pending_count = 0;
            return self.snapshot();
        }
        if self.pending.as_ref() == Some(&placement) {
            self.pending_count = self.pending_count.saturating_add(1);
        } else {
            self.pending = Some(placement);
            self.pending_count = 1;
        }
        if self.pending_count >= 2 {
            self.process_stable(&placement);
            self.sync_move_number(&placement);
        }
        self.sync_pockets();
        self.snapshot()
    }
}

impl Default for PositionTracker {
    fn default() -> Self {
        Self::new()
    }
}
