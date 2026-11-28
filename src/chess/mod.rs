// chess rules: board representation, move generation and make/unmake, game results. knows nothing
// about search or evaluation.
//
// the core types: Square (0-63, a1 = 0), Color, and Move (a packed u16 - see moves.rs). piece
// types are plain u8 constants (below), since they're mostly used as table indices.
pub mod attacks;
pub mod bitboard;
pub mod board;
pub mod game;
pub mod magic;
pub mod movegen;
pub mod moves;
#[cfg(test)]
mod perft;
pub mod rules;
pub mod square;
mod zobrist;

// piece types.
pub const PAWN: u8 = 0;
pub const KNIGHT: u8 = 1;
pub const BISHOP: u8 = 2;
pub const ROOK: u8 = 3;
pub const QUEEN: u8 = 4;
pub const KING: u8 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Color {
    White,
    Black,
}

impl Color {
    // row index for per-color tables.
    pub const fn index(self) -> usize {
        match self {
            Color::White => 0,
            Color::Black => 1,
        }
    }

    pub const fn opponent(self) -> Self {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }

    // +1 for white, -1 for black - turns one side's term into a white-positive score.
    pub const fn sign(self) -> i16 {
        match self {
            Color::White => 1,
            Color::Black => -1,
        }
    }
}

// `!color` = the other side.
impl std::ops::Not for Color {
    type Output = Color;
    fn not(self) -> Color {
        self.opponent()
    }
}
