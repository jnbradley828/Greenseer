// attack lookups: which squares a piece on a square attacks. leapers (pawn, knight, king) are
// compile-time tables; sliders use magic bitboards. none of these exclude own pieces - callers
// mask those out where it matters (move generation, mobility).
use crate::chess::Color;
use crate::chess::bitboard::{per_color_table, per_square_table};
use crate::chess::board::ChessBoard;
pub use crate::chess::magic::{bishop_attacks, rook_attacks};
use crate::chess::square::Square;

const PAWN_ATTACKS: [[u64; 64]; 2] = per_color_table!(pawn_attack_mask);
const KNIGHT_ATTACKS: [u64; 64] = per_square_table!(knight_attack_mask);
const KING_ATTACKS: [u64; 64] = per_square_table!(king_attack_mask);

// the two squares a pawn of this color on sq captures on.
pub const fn pawn_attacks(color: Color, sq: Square) -> u64 {
    PAWN_ATTACKS[color.index()][sq.index()]
}

pub const fn knight_attacks(sq: Square) -> u64 {
    KNIGHT_ATTACKS[sq.index()]
}

pub const fn king_attacks(sq: Square) -> u64 {
    KING_ATTACKS[sq.index()]
}

pub fn queen_attacks(sq: Square, occupancy: u64) -> u64 {
    rook_attacks(sq, occupancy) | bishop_attacks(sq, occupancy)
}

// is sq attacked by the given side? vacated/occupied describe a hypothetical position without
// making a move: vacated squares count as empty (and their pieces can't attack), occupied
// squares count as filled (and any attacker standing there has been captured). pass 0 for both
// to ask about the actual position.
pub fn square_attacked(
    board: &ChessBoard,
    sq: Square,
    by: Color,
    vacated: u64,
    occupied: u64,
) -> bool {
    let attackers = board.pieces_of(by);
    if king_attacks(sq) & board.kings & attackers & !vacated != 0 {
        return true;
    }
    // pieces that can still attack: not moved away, not captured.
    let active = attackers & !vacated & !occupied;
    if knight_attacks(sq) & board.knights & active != 0 {
        return true;
    }
    // an attacking pawn stands where a defending pawn on sq would capture.
    if pawn_attacks(!by, sq) & board.pawns & active != 0 {
        return true;
    }

    let orthogonals = (board.rooks | board.queens) & active;
    let diagonals = (board.bishops | board.queens) & active;
    let occupancy = (board.occupancy() | occupied) & !vacated;

    (orthogonals != 0 && rook_attacks(sq, occupancy) & orthogonals != 0)
        || (diagonals != 0 && bishop_attacks(sq, occupancy) & diagonals != 0)
}

// (file step, rank step) offsets for the leapers.
const KNIGHT_OFFSETS: [(i8, i8); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];
const KING_OFFSETS: [(i8, i8); 8] = [
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
];
const WHITE_PAWN_OFFSETS: [(i8, i8); 2] = [(-1, 1), (1, 1)];
const BLACK_PAWN_OFFSETS: [(i8, i8); 2] = [(-1, -1), (1, -1)];

// the on-board squares reached from sq by each offset.
const fn offsets_mask(sq: Square, offsets: &[(i8, i8)]) -> u64 {
    let (file, rank) = (sq.file() as i8, sq.rank() as i8);
    let mut mask = 0;
    let mut i = 0;
    while i < offsets.len() {
        let (f, r) = (file + offsets[i].0, rank + offsets[i].1);
        if f >= 0 && f < 8 && r >= 0 && r < 8 {
            mask |= Square::from_file_rank(f as u8, r as u8).bb();
        }
        i += 1;
    }
    mask
}

const fn pawn_attack_mask(color: Color, sq: Square) -> u64 {
    match color {
        Color::White => offsets_mask(sq, &WHITE_PAWN_OFFSETS),
        Color::Black => offsets_mask(sq, &BLACK_PAWN_OFFSETS),
    }
}

const fn knight_attack_mask(sq: Square) -> u64 {
    offsets_mask(sq, &KNIGHT_OFFSETS)
}

const fn king_attack_mask(sq: Square) -> u64 {
    offsets_mask(sq, &KING_OFFSETS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(name: &str) -> Square {
        Square::from_name(name).unwrap()
    }

    #[test]
    fn pawn_attack_masks() {
        assert_eq!(pawn_attacks(Color::White, sq("b5")), 0x0000050000000000); // a6, c6
        assert_eq!(pawn_attacks(Color::Black, sq("b5")), 0x0000000005000000); // a4, c4
        assert_eq!(pawn_attacks(Color::White, sq("a1")), 0x0000000000000200); // b2
        assert_eq!(pawn_attacks(Color::Black, sq("a8")), 0x0002000000000000); // b7
        assert_eq!(pawn_attacks(Color::White, sq("h1")), 0x0000000000004000); // g2
        assert_eq!(pawn_attacks(Color::Black, sq("h8")), 0x0040000000000000); // g7
    }

    #[test]
    fn knight_attack_masks() {
        let cases = [
            ("a1", 0x0000000000020400),
            ("a2", 0x0000000002040004),
            ("b1", 0x0000000000050800),
            ("b2", 0x0000000005080008),
            ("g1", 0x0000000000A01000),
            ("g2", 0x00000000A0100010),
            ("h1", 0x0000000000402000),
            ("h2", 0x0000000040200020),
            ("a7", 0x0400040200000000),
            ("a8", 0x0004020000000000),
            ("b7", 0x0800080500000000),
        ];
        for (name, expected) in cases {
            assert_eq!(knight_attacks(sq(name)), expected, "{name}");
        }
    }

    #[test]
    fn king_attack_masks() {
        assert_eq!(king_attacks(sq("a1")), 0x0000000000000302);
        assert_eq!(king_attacks(sq("e1")), 0x0000000000003828);
        assert_eq!(king_attacks(sq("h8")), 0x40C0000000000000);
    }

    #[test]
    fn queen_attacks_are_rook_plus_bishop() {
        assert_eq!(
            queen_attacks(sq("d4"), 0),
            0x08080808F7080808 | 0x8041221400142241
        );
    }

    #[test]
    fn square_attacked_by_each_piece() {
        let start = ChessBoard::startpos();
        assert!(!square_attacked(&start, sq("e1"), Color::Black, 0, 0));
        assert!(!square_attacked(&start, sq("e8"), Color::White, 0, 0));

        use Color::{Black, White};
        let cases = [
            ("k7/8/4n3/8/3K4/8/8/8 w - - 0 1", "d4", Black, true), // knight
            ("k7/8/8/4p3/3K4/8/8/8 w - - 0 1", "d4", Black, true), // pawn
            ("K7/8/8/8/1N6/8/2k5/8 b - - 0 1", "c2", White, true), // knight
            ("K7/7k/6P1/8/8/8/8/8 b - - 0 1", "h7", White, true),  // pawn
            (
                "8/2n1n3/2n5/nnKnk3/1pnp4/n1n1n3/8/8 w - - 0 1",
                "c5",
                Black,
                false,
            ),
            ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", "d2", White, true), // king
            ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", "d2", Black, false),
            ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", "d8", White, false),
            ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", "d8", Black, true),
        ];
        for (fen, square, by, expected) in cases {
            let board = ChessBoard::from_fen(fen).unwrap();
            assert_eq!(
                square_attacked(&board, sq(square), by, 0, 0),
                expected,
                "{fen} {square}"
            );
        }
    }

    #[test]
    fn vacating_a_blocker_exposes_the_king() {
        // white king boxed in by its own pawns - attacked only once f5 is treated as empty.
        let board =
            ChessBoard::from_fen("4k3/1b2r2q/8/3PPP2/r2PKP1r/3PPP2/8/1q2r2b w - - 0 1").unwrap();
        assert!(!square_attacked(&board, sq("e4"), Color::Black, 0, 0));
        assert!(square_attacked(
            &board,
            sq("e4"),
            Color::Black,
            sq("f5").bb(),
            0
        ));
    }
}
