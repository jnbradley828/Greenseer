// Move: a u16 packing from square (6 bits), to square (6 bits) and a flag (4 bits).
use crate::chess::square::Square;
use crate::chess::{BISHOP, KNIGHT, QUEEN, ROOK};

// move flags. promotions are 4-7 (n, b, r, q) and promotion-captures 8-11 in the same order,
// so the promoted piece is KNIGHT + flag % 4 for both.
pub const QUIET: u8 = 0;
pub const CAPTURE: u8 = 1;
pub const CASTLE: u8 = 2;
pub const EN_PASSANT: u8 = 3;
pub const PROMOTION: u8 = 4; // + 0-3 for n/b/r/q
pub const PROMOTION_CAPTURE: u8 = 8; // + 0-3 for n/b/r/q

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, Default)]
pub struct Move(u16);

impl Move {
    // a1 -> a1: never a real move. marks a null move on the move stack.
    pub const NULL: Move = Move(0);

    pub const fn new(from: Square, to: Square, flag: u8) -> Self {
        Move(((from.index() as u16) << 10) | ((to.index() as u16) << 4) | flag as u16)
    }

    // the raw packed form, for storage (the transposition table).
    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn from_bits(bits: u16) -> Self {
        Move(bits)
    }

    pub const fn from(self) -> Square {
        Square::new((self.0 >> 10) as u8)
    }

    pub const fn to(self) -> Square {
        Square::new(((self.0 >> 4) & 0x3F) as u8)
    }

    pub const fn flag(self) -> u8 {
        (self.0 & 0xF) as u8
    }

    pub const fn is_capture(self) -> bool {
        let flag = self.flag();
        flag == CAPTURE || flag == EN_PASSANT || flag >= PROMOTION_CAPTURE
    }

    // the piece this move promotes to, if it's a promotion.
    pub const fn promotion_piece(self) -> Option<u8> {
        if self.flag() >= PROMOTION {
            Some(KNIGHT + self.flag() % 4)
        } else {
            None
        }
    }

    // "e2e4", or "e7e8q" for a promotion.
    pub fn to_uci(self) -> String {
        let promotion = match self.promotion_piece() {
            Some(KNIGHT) => "n",
            Some(BISHOP) => "b",
            Some(ROOK) => "r",
            Some(QUEEN) => "q",
            _ => "",
        };
        format!("{}{}{promotion}", self.from().name(), self.to().name())
    }

    // parses the squares and promotion piece only - the flag is QUIET or a non-capture promotion,
    // since telling captures/castling/en passant apart needs the position (see ChessGame).
    pub fn from_uci(uci: &str) -> Result<Self, String> {
        if !uci.is_ascii() || !(4..=5).contains(&uci.len()) {
            return Err(format!("invalid move: {uci}"));
        }
        let from = Square::from_name(&uci[0..2])?;
        let to = Square::from_name(&uci[2..4])?;
        let flag = match uci.as_bytes().get(4) {
            None => QUIET,
            Some(b'n') => PROMOTION,
            Some(b'b') => PROMOTION + 1,
            Some(b'r') => PROMOTION + 2,
            Some(b'q') => PROMOTION + 3,
            Some(_) => return Err(format!("invalid promotion piece: {uci}")),
        };
        Ok(Move::new(from, to, flag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(from: u8, to: u8, flag: u8) -> Move {
        Move::new(Square::new(from), Square::new(to), flag)
    }

    #[test]
    fn packing() {
        assert_eq!(mv(30, 50, 8).bits(), 0b0111101100101000);
        let m = Move::from_bits(0b1100110101011011);
        assert_eq!(
            (m.from().index(), m.to().index(), m.flag()),
            (0b110011, 0b010101, 0b1011)
        );
    }

    #[test]
    fn capture_flags() {
        let captures: Vec<u8> = (0..12).filter(|&f| mv(0, 1, f).is_capture()).collect();
        assert_eq!(captures, [1, 3, 8, 9, 10, 11]);
    }

    #[test]
    fn promotion_pieces() {
        assert_eq!(mv(0, 1, QUIET).promotion_piece(), None);
        assert_eq!(mv(0, 1, EN_PASSANT).promotion_piece(), None);
        assert_eq!(mv(0, 1, 4).promotion_piece(), Some(KNIGHT));
        assert_eq!(mv(0, 1, 7).promotion_piece(), Some(QUEEN));
        assert_eq!(mv(0, 1, 9).promotion_piece(), Some(BISHOP));
        assert_eq!(mv(0, 1, 10).promotion_piece(), Some(ROOK));
    }

    #[test]
    fn uci_round_trips() {
        assert_eq!(Move::from_uci("d2d4"), Ok(mv(11, 27, QUIET)));
        assert_eq!(Move::from_uci("h2h1q"), Ok(mv(15, 7, PROMOTION + 3)));
        for uci in ["d2d4", "h7h8q", "b2b1n", "a7a8r", "g2g1b"] {
            assert_eq!(Move::from_uci(uci).unwrap().to_uci(), uci);
        }
        assert!(Move::from_uci("e2e9").is_err());
        assert!(Move::from_uci("e7e8k").is_err());
    }
}
