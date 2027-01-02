//! The rules a game is played under: normal chess and chess.com's fun modes.
//!
//! `shakmaty` knows most of them. Two need more:
//!
//! * **Bughouse** is Crazyhouse whose pockets are filled by the partner's board, so a capture
//!   adds nothing to one's own pocket.
//! * **Trap Door** is normal chess until Black's 12th move. Then the outer ring of squares drops
//!   with everything on it (a king that falls loses, both falling is a draw) and the game goes
//!   on inside b2-g7, with promotion on the 7th (White) and 2nd (Black) rank.
//!
//! A position travels through the engine layer as a FEN. For anything but normal chess it is
//! tagged (`"atomic:<fen>"`, see [`Rules::tag`]), so a FEN can never be read under the wrong rules.

use shakmaty::variant::{Variant, VariantPosition};
use shakmaty::{
    Bitboard, ByColor, ByRole, CastlingMode, Color, EnPassantMode, File, KnownOutcome, Move,
    Outcome, Position, PositionError, Rank, Role, Setup, Square, fen::Fen, uci::UciMove,
};
use std::num::NonZeroU32;

/// The first move number played on the small Trap Door board.
pub const DROP_MOVE: u32 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Rules {
    #[default]
    Chess,
    Crazyhouse,
    Bughouse,
    Atomic,
    /// Antichess: captures are compulsory, losing everything (or having no move) wins.
    Giveaway,
    Horde,
    KingOfTheHill,
    ThreeCheck,
    TrapDoor,
}

/// Names used in tagged FENs; also Fairy-Stockfish's `UCI_Variant` values.
const NAMES: [(Rules, &str); 9] = [
    (Rules::Chess, "chess"),
    (Rules::Crazyhouse, "crazyhouse"),
    (Rules::Bughouse, "bughouse"),
    (Rules::Atomic, "atomic"),
    (Rules::Giveaway, "antichess"),
    (Rules::Horde, "horde"),
    (Rules::KingOfTheHill, "kingofthehill"),
    (Rules::ThreeCheck, "3check"),
    (Rules::TrapDoor, "trapdoor"),
];

/// Fairy-Stockfish's definition of the Trap Door board after the drop.
pub fn trap_door_ini() -> String {
    let inner: Vec<String> = (2..=7)
        .flat_map(|r| ('b'..='g').map(move |f| format!("{f}{r}")))
        .collect();
    let inner = inner.join(" ");
    let mut s = String::from(
        "[trapdoor:chess]\ncastling = false\npromotionRegionWhite = *7\npromotionRegionBlack = *2\n",
    );
    for colour in ["White", "Black"] {
        for piece in ["Pawn", "Knight", "Bishop", "Rook", "Queen", "King"] {
            s += &format!("mobilityRegion{colour}{piece} = {inner}\n");
        }
    }
    s
}

pub fn on_rim(sq: Square) -> bool {
    matches!(sq.file(), File::A | File::H) || matches!(sq.rank(), Rank::First | Rank::Eighth)
}

fn rim() -> Bitboard {
    Square::ALL.into_iter().filter(|&s| on_rim(s)).collect()
}

/// Build a position, accepting what real fun-mode games (and partial knowledge) produce.
fn from_setup(variant: Variant, setup: Setup) -> Result<VariantPosition, PositionError<VariantPosition>> {
    VariantPosition::from_setup(variant, setup, CastlingMode::Standard)
        .or_else(|e| e.ignore_invalid_ep_square())
        .or_else(|e| e.ignore_invalid_castling_rights())
        .or_else(|e| e.ignore_too_much_material())
}

impl Rules {
    pub fn name(self) -> &'static str {
        NAMES.iter().find(|(r, _)| *r == self).map_or("chess", |(_, n)| n)
    }

    pub fn variant(self) -> Variant {
        match self {
            Rules::Chess | Rules::TrapDoor => Variant::Chess,
            Rules::Crazyhouse | Rules::Bughouse => Variant::Crazyhouse,
            Rules::Atomic => Variant::Atomic,
            Rules::Giveaway => Variant::Antichess,
            Rules::Horde => Variant::Horde,
            Rules::KingOfTheHill => Variant::KingOfTheHill,
            Rules::ThreeCheck => Variant::ThreeCheck,
        }
    }

    /// Pieces can be held in a pocket and dropped.
    pub fn has_pockets(self) -> bool {
        matches!(self, Rules::Crazyhouse | Rules::Bughouse)
    }

    /// Most men and most pawns a side can have on the board.
    pub fn limits(self, side: Color) -> (usize, usize) {
        match (self, side) {
            (Rules::Crazyhouse | Rules::Bughouse, _) => (30, 16),
            (Rules::Horde, Color::White) => (36, 36),
            _ => (16, 8),
        }
    }

    /// Could a side have this many kings?
    pub fn kings_ok(self, side: Color, kings: usize) -> bool {
        match (self, side) {
            (Rules::Giveaway, _) => true,
            (Rules::Horde, Color::White) => kings == 0,
            _ => kings == 1,
        }
    }

    pub fn start(self) -> VariantPosition {
        VariantPosition::new(self.variant())
    }

    /// `fen` marked with its rules (normal chess stays as it is).
    pub fn tag(self, fen: &str) -> String {
        if self == Rules::Chess { fen.to_owned() } else { format!("{}:{fen}", self.name()) }
    }

    /// The rules and the plain FEN of a (possibly tagged) FEN. An untagged FEN with a pocket is
    /// Crazyhouse.
    pub fn split(fen: &str) -> (Rules, &str) {
        if let Some((tag, rest)) = fen.split_once(':')
            && let Some((r, _)) = NAMES.iter().find(|(_, n)| *n == tag)
        {
            return (*r, rest);
        }
        (if fen.contains('[') { Rules::Crazyhouse } else { Rules::Chess }, fen)
    }

    /// A position from a plain FEN.
    pub fn parse(self, fen: &str) -> Result<VariantPosition, String> {
        let parsed: Fen = fen.trim().parse().map_err(|e| format!("{e}"))?;
        from_setup(self.variant(), parsed.into_setup()).map_err(|e| e.to_string())
    }

    /// Trap Door: has the outer ring dropped?
    pub fn dropped(self, pos: &VariantPosition) -> bool {
        self == Rules::TrapDoor && pos.fullmoves().get() >= DROP_MOVE
    }

    /// Kings caught on the ring when it dropped (they stay on the board so that it can be told).
    fn fallen_kings(self, pos: &VariantPosition) -> Bitboard {
        if self.dropped(pos) { pos.board().kings() & rim() } else { Bitboard::EMPTY }
    }

    /// Trap Door: `pos` with the outer ring gone and White to move on the small board. A position
    /// whose king falls is returned with its ring, as the game is over (see [`Rules::outcome`]).
    pub fn drop_ring(pos: &VariantPosition) -> VariantPosition {
        let mut setup = pos.to_setup(EnPassantMode::Always);
        setup.turn = Color::White;
        setup.fullmoves = setup.fullmoves.max(NonZeroU32::new(DROP_MOVE).unwrap_or(NonZeroU32::MIN));
        setup.castling_rights = Bitboard::EMPTY;
        if (pos.board().kings() & rim()).is_empty() {
            for sq in rim() {
                setup.board.discard_piece_at(sq);
            }
            setup.promoted &= !rim();
        }
        from_setup(Variant::Chess, setup).unwrap_or_else(|_| pos.clone())
    }

    /// `pos` as move `number` with `turn` to move (the men stay where they are).
    pub fn renumbered(self, pos: &VariantPosition, number: u32, turn: Color) -> Option<VariantPosition> {
        let mut setup = pos.to_setup(EnPassantMode::Always);
        setup.fullmoves = NonZeroU32::new(number)?;
        if setup.turn != turn {
            setup.turn = turn;
            setup.ep_square = None;
        }
        from_setup(self.variant(), setup).ok()
    }

    pub fn legal_moves(self, pos: &VariantPosition) -> Vec<Move> {
        let all = pos.legal_moves();
        if !self.dropped(pos) {
            return all.into_iter().collect();
        }
        if self.fallen_kings(pos).any() {
            return Vec::new();
        }
        let last = pos.turn().fold_wb(Rank::Seventh, Rank::Second);
        const TO: [Role; 4] = [Role::Queen, Role::Rook, Role::Bishop, Role::Knight];
        let mut out = Vec::with_capacity(all.len());
        for m in all {
            if m.is_castle() || on_rim(m.to()) {
                continue;
            }
            match m {
                Move::Normal { role: Role::Pawn, from, capture, to, .. } if to.rank() == last => {
                    out.extend(TO.map(|r| Move::Normal { role: Role::Pawn, from, capture, to, promotion: Some(r) }));
                }
                m => out.push(m),
            }
        }
        // A pawn that already stood on the new last rank promotes where it is.
        if !pos.is_check() {
            for sq in pos.our(Role::Pawn) & Bitboard::from_rank(last) {
                out.extend(TO.map(|r| Move::Normal { role: Role::Pawn, from: sq, capture: None, to: sq, promotion: Some(r) }));
            }
        }
        out
    }

    /// Trap Door: a pawn stands on the new last rank, where only these rules can promote it.
    pub fn pawn_on_new_last_rank(self, pos: &VariantPosition) -> bool {
        self.dropped(pos)
            && Color::ALL.into_iter().any(|c| {
                let rank = Bitboard::from_rank(c.fold_wb(Rank::Seventh, Rank::Second));
                (pos.board().pawns() & pos.board().by_color(c) & rank).any()
            })
    }

    /// Play a legal move, with everything these rules do afterwards.
    pub fn play(self, pos: &mut VariantPosition, m: Move) {
        match self {
            Rules::Bughouse => {
                let mut pockets = pos.pockets().copied().unwrap_or_default();
                let us = pos.turn();
                if let Move::Put { role, .. } = m {
                    let n = pockets.get_mut(us).get_mut(role);
                    *n = n.saturating_sub(1);
                }
                let took = m.is_capture();
                pos.play_unchecked(m);
                if took {
                    *pos = with_pockets(pos, pockets);
                }
            }
            Rules::TrapDoor => {
                let before = pos.fullmoves().get();
                pos.play_unchecked(m);
                if before < DROP_MOVE && pos.fullmoves().get() == DROP_MOVE {
                    *pos = Rules::drop_ring(pos);
                }
            }
            _ => pos.play_unchecked(m),
        }
    }

    /// The legal move written as `uci`.
    pub fn find_move(self, pos: &VariantPosition, uci: &str) -> Option<Move> {
        if self.dropped(pos) {
            return self.legal_moves(pos).into_iter().find(|m| uci_of(m) == uci);
        }
        uci.parse::<UciMove>().ok()?.to_move(pos).ok()
    }

    /// How the game ended, if it has.
    pub fn outcome(self, pos: &VariantPosition) -> Outcome {
        if !self.dropped(pos) {
            return pos.outcome();
        }
        let fell = self.fallen_kings(pos);
        if fell.any() {
            return Outcome::Known(match ((fell & pos.board().white()).any(), (fell & pos.board().black()).any()) {
                (true, true) => KnownOutcome::Draw,
                (true, false) => KnownOutcome::Decisive { winner: Color::Black },
                _ => KnownOutcome::Decisive { winner: Color::White },
            });
        }
        if self.legal_moves(pos).is_empty() {
            return Outcome::Known(if pos.is_check() {
                KnownOutcome::Decisive { winner: !pos.turn() }
            } else {
                KnownOutcome::Draw
            });
        }
        Outcome::Unknown
    }

    pub fn winner(self, pos: &VariantPosition) -> Option<Color> {
        match self.outcome(pos) {
            Outcome::Known(KnownOutcome::Decisive { winner }) => Some(winner),
            _ => None,
        }
    }
}

pub fn uci_of(m: &Move) -> String {
    m.to_uci(CastlingMode::Standard).to_string()
}

/// `pos` holding `pockets` instead of its own.
pub fn with_pockets(pos: &VariantPosition, pockets: ByColor<ByRole<u8>>) -> VariantPosition {
    let mut setup = pos.to_setup(EnPassantMode::Always);
    setup.pockets = Some(pockets);
    from_setup(Variant::Crazyhouse, setup).unwrap_or_else(|_| pos.clone())
}

/// Pocket letters ("QPp", upper case = White's) as counts.
pub fn pockets_of(letters: &str) -> ByColor<ByRole<u8>> {
    let mut p: ByColor<ByRole<u8>> = ByColor::default();
    for c in letters.chars() {
        if let Some(role) = Role::from_char(c) {
            *p.get_mut(Color::from_white(c.is_ascii_uppercase())).get_mut(role) += 1;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(r: Rules, pos: &mut VariantPosition, moves: &str) {
        for u in moves.split_whitespace() {
            let m = r.find_move(pos, u).unwrap_or_else(|| panic!("{u} is not legal"));
            r.play(pos, m);
        }
    }

    fn board(pos: &VariantPosition) -> String {
        pos.board().to_string()
    }

    #[test]
    fn tags_round_trip() {
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        for (r, _) in NAMES {
            assert_eq!(Rules::split(&r.tag(fen)), (r, fen));
        }
        assert_eq!(Rules::split("8/8/8/8/8/8/8/8[Q] w - - 0 1").0, Rules::Crazyhouse);
    }

    #[test]
    fn the_ring_drops_after_blacks_twelfth_move() {
        let r = Rules::TrapDoor;
        let mut p = r.parse("r3k2r/pppqppbp/2np1np1/8/8/2NP1NP1/PPPQPPBP/R4K1R w kq - 0 12").unwrap();
        play(r, &mut p, "f1g1");
        assert!(!r.dropped(&p));
        // Black's king steps nowhere: both kings stand on the ring, so it is a draw.
        play(r, &mut p, "e8f8");
        assert!(r.dropped(&p));
        assert_eq!(r.outcome(&p), Outcome::Known(KnownOutcome::Draw));

        let mut p = r.parse("r6r/pppqkpbp/2np1np1/4p3/4P3/2NP1NP1/PPPQKPBP/R6R b - - 0 12").unwrap();
        play(r, &mut p, "a7a6");
        assert_eq!(board(&p), "8/1ppqkpb1/2np1np1/4p3/4P3/2NP1NP1/1PPQKPB1/8");
        assert!(r.legal_moves(&p).iter().all(|m| !on_rim(m.to())));
        // The double step is still there.
        assert!(r.find_move(&p, "b2b4").is_some());
    }

    #[test]
    fn a_king_left_on_the_ring_loses() {
        let r = Rules::TrapDoor;
        let mut p = r.parse("r6r/pppqkpbp/2np1np1/4p3/4P3/2NP1NP1/PPPQ1PBP/R5KR b - - 0 12").unwrap();
        play(r, &mut p, "a7a6");
        assert_eq!(r.winner(&p), Some(Color::Black));
        assert!(r.legal_moves(&p).is_empty());
    }

    #[test]
    fn small_board_promotes_on_the_seventh() {
        let r = Rules::TrapDoor;
        let p = r.parse("8/5k2/2P5/8/8/8/2K5/8 w - - 0 20").unwrap();
        assert!(r.find_move(&p, "c6c7").is_none());
        let mut q = p.clone();
        play(r, &mut q, "c6c7q");
        assert_eq!(q.board().role_at(Square::C7), Some(Role::Queen));
        // A pawn that was already there promotes on its own square.
        let mut p = r.parse("8/2P2k2/8/8/8/8/2K5/8 w - - 0 13").unwrap();
        assert!(r.pawn_on_new_last_rank(&p));
        play(r, &mut p, "c7c7q");
        assert_eq!(p.board().role_at(Square::C7), Some(Role::Queen));
    }

    #[test]
    fn bughouse_captures_go_to_the_partner() {
        let r = Rules::Bughouse;
        let mut p = r.start();
        play(r, &mut p, "e2e4 d7d5 e4d5");
        assert_eq!(p.pockets().unwrap().white.pawn, 0);
        let mut p = with_pockets(&p, pockets_of("Nq"));
        play(r, &mut p, "Q@e4");
        assert_eq!(p.pockets().unwrap().black.queen, 0);
        assert_eq!(p.pockets().unwrap().white.knight, 1);
    }
}
