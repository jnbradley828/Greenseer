// a board square: 0-63, a1 = 0, b1 = 1 ... h8 = 63. so file = index % 8 (0 = a file) and
// rank = index / 8 (0 = rank 1).

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Square(u8);

impl Square {
    pub const fn new(index: u8) -> Self {
        Square(index)
    }

    pub const fn from_file_rank(file: u8, rank: u8) -> Self {
        Square(rank * 8 + file)
    }

    // for indexing per-square tables.
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    // this square as a single-bit bitboard.
    pub const fn bb(self) -> u64 {
        1 << self.0
    }

    // 0 = a file .. 7 = h file.
    pub const fn file(self) -> u8 {
        self.0 % 8
    }

    // 0 = rank 1 .. 7 = rank 8.
    pub const fn rank(self) -> u8 {
        self.0 / 8
    }

    // the square delta steps away (e.g. +8 = one rank up). caller keeps it on the board.
    pub const fn offset(self, delta: i8) -> Self {
        Square((self.0 as i8 + delta) as u8)
    }

    // the same square from the other side's point of view: rank flipped, file kept (e2 <-> e7).
    pub const fn flipped(self) -> Self {
        Square(self.0 ^ 56)
    }

    // "e4" -> e4.
    pub fn from_name(name: &str) -> Result<Self, String> {
        let &[file, rank] = name.as_bytes() else {
            return Err(format!("invalid square: {name}"));
        };
        if !(b'a'..=b'h').contains(&file) || !(b'1'..=b'8').contains(&rank) {
            return Err(format!("invalid square: {name}"));
        }
        Ok(Square::from_file_rank(file - b'a', rank - b'1'))
    }

    pub fn name(self) -> String {
        format!("{}{}", (b'a' + self.file()) as char, self.rank() + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        assert_eq!(Square::from_name("a1"), Ok(Square::new(0)));
        assert_eq!(Square::from_name("e4"), Ok(Square::new(28)));
        assert_eq!(Square::from_name("f8"), Ok(Square::new(61)));
        assert_eq!(Square::from_name("h8"), Ok(Square::new(63)));
        for i in 0..64 {
            let sq = Square::new(i);
            assert_eq!(Square::from_name(&sq.name()), Ok(sq));
        }
    }

    #[test]
    fn invalid_names_are_rejected() {
        for name in ["i1", "a9", "a11", "", "e"] {
            assert!(Square::from_name(name).is_err(), "{name} should be invalid");
        }
    }

    #[test]
    fn file_rank_and_offsets() {
        let e4 = Square::from_name("e4").unwrap();
        assert_eq!((e4.file(), e4.rank()), (4, 3));
        assert_eq!(e4.offset(8), Square::from_name("e5").unwrap());
        assert_eq!(e4.offset(-16), Square::from_name("e2").unwrap());
        assert_eq!(e4.flipped(), Square::from_name("e5").unwrap());
        assert_eq!(Square::from_name("c2").unwrap().flipped(), Square::from_name("c7").unwrap());
        assert_eq!(e4.bb(), 1 << 28);
    }
}
