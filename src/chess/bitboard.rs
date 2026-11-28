// bitboards: a u64 per set of squares, bit i = Square::new(i).
use crate::chess::square::Square;

// FILE_MASK[0] = a file.
pub const FILE_MASK: [u64; 8] = [
    0x0101010101010101,
    0x0202020202020202,
    0x0404040404040404,
    0x0808080808080808,
    0x1010101010101010,
    0x2020202020202020,
    0x4040404040404040,
    0x8080808080808080,
];

// RANK_MASK[0] = rank 1.
pub const RANK_MASK: [u64; 8] = [
    0x00000000000000FF,
    0x000000000000FF00,
    0x0000000000FF0000,
    0x00000000FF000000,
    0x000000FF00000000,
    0x0000FF0000000000,
    0x00FF000000000000,
    0xFF00000000000000,
];

// the set squares of a bitboard, lowest first.
pub fn squares(mut bb: u64) -> impl Iterator<Item = Square> {
    std::iter::from_fn(move || {
        (bb != 0).then(|| {
            let sq = Square::new(bb.trailing_zeros() as u8);
            bb &= bb - 1;
            sq
        })
    })
}

// the lowest set square of a non-empty bitboard (e.g. the only one, for a king).
pub const fn first_square(bb: u64) -> Square {
    Square::new(bb.trailing_zeros() as u8)
}

// builds a [square] u64 table at compile time from a `const fn(Square) -> u64`.
// a macro because const fns can't take function pointers.
macro_rules! per_square_table {
    ($mask_fn:ident) => {{
        let mut table = [0u64; 64];
        let mut i: u8 = 0;
        while i < 64 {
            table[i as usize] = $mask_fn($crate::chess::square::Square::new(i));
            i += 1;
        }
        table
    }};
}
pub(crate) use per_square_table;

// builds a [color][square] u64 table at compile time from a `const fn(Color, Square) -> u64`.
macro_rules! per_color_table {
    ($mask_fn:ident) => {{
        use $crate::chess::{Color, square::Square};
        let mut table = [[0u64; 64]; 2];
        let mut i: u8 = 0;
        while i < 64 {
            table[Color::White.index()][i as usize] = $mask_fn(Color::White, Square::new(i));
            table[Color::Black.index()][i as usize] = $mask_fn(Color::Black, Square::new(i));
            i += 1;
        }
        table
    }};
}
pub(crate) use per_color_table;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squares_iterates_lowest_first() {
        let found: Vec<u8> = squares(0b1010_0001).map(|sq| sq.index() as u8).collect();
        assert_eq!(found, [0, 5, 7]);
        assert_eq!(squares(0).count(), 0);
    }

    #[test]
    fn masks_match_file_and_rank() {
        for i in 0..64 {
            let sq = Square::new(i);
            assert_ne!(FILE_MASK[sq.file() as usize] & sq.bb(), 0);
            assert_ne!(RANK_MASK[sq.rank() as usize] & sq.bb(), 0);
        }
    }
}
