// pawn structure: passed, isolated and backward pawn detection, via precomputed masks.
use crate::chess::Color;
use crate::chess::attacks::pawn_attacks;
use crate::chess::bitboard::{FILE_MASK, RANK_MASK, per_color_table};
use crate::chess::board::ChessBoard;
use crate::chess::square::Square;

// [color][square]: squares (own + adjacent files, ahead of the pawn) where an enemy pawn stops it
// being passed.
const PASSED_PAWN_MASKS: [[u64; 64]; 2] = per_color_table!(passed_pawn_mask);
// [file]: the two neighbouring files (not the pawn's own) - no friendly pawn there = isolated.
const ADJACENT_FILE_MASKS: [u64; 8] = generate_adjacent_file_masks();
// [color][square]: neighbouring-file squares on this rank or behind - where a friendly pawn could
// still support this one's advance.
const BACKWARD_PAWN_MASKS: [[u64; 64]; 2] = per_color_table!(backward_pawn_mask);

pub fn pawn_passed(sq: Square, color: Color, board: &ChessBoard) -> bool {
    PASSED_PAWN_MASKS[color.index()][sq.index()] & board.pawns_of(!color) == 0
}

pub fn pawn_isolated(sq: Square, color: Color, board: &ChessBoard) -> bool {
    ADJACENT_FILE_MASKS[sq.file() as usize] & board.pawns_of(color) == 0
}

// no friendly pawn can support it, and an enemy pawn controls its stop square. only meaningful
// for pawns that aren't isolated - callers skip this check otherwise.
pub fn pawn_backward(sq: Square, color: Color, board: &ChessBoard) -> bool {
    if BACKWARD_PAWN_MASKS[color.index()][sq.index()] & board.pawns_of(color) != 0 {
        return false;
    }
    // an enemy pawn attacks the stop square from where one of ours would attack from it.
    let stop_sq = sq.offset(forward(color));
    pawn_attacks(color, stop_sq) & board.pawns_of(!color) != 0
}

const fn forward(color: Color) -> i8 {
    match color {
        Color::White => 8,
        Color::Black => -8,
    }
}

const fn passed_pawn_mask(color: Color, sq: Square) -> u64 {
    let file = sq.file() as usize;
    let file_mask = FILE_MASK[file] | ADJACENT_FILE_MASKS[file]; // own file plus neighbours

    // the ranks ahead of the pawn, from its side's point of view.
    let rank = sq.rank();
    let (mut r, end) = match color {
        Color::White => (rank + 1, 8),
        Color::Black => (1, rank),
    };
    let mut rank_mask: u64 = 0;
    while r < end {
        rank_mask |= RANK_MASK[r as usize];
        r += 1;
    }
    file_mask & rank_mask
}

const fn generate_adjacent_file_masks() -> [u64; 8] {
    let mut masks = [0u64; 8];
    let mut file = 0;
    while file < 8 {
        if file > 0 {
            masks[file] |= FILE_MASK[file - 1];
        }
        if file < 7 {
            masks[file] |= FILE_MASK[file + 1];
        }
        file += 1;
    }
    masks
}

// a supporter must be on this rank or behind it (below for white, above for black).
const fn backward_pawn_mask(color: Color, sq: Square) -> u64 {
    let rank = sq.rank();
    let (mut r, last) = match color {
        Color::White => (0, rank),
        Color::Black => (rank, 7),
    };
    let mut rank_mask: u64 = 0;
    while r <= last {
        rank_mask |= RANK_MASK[r as usize];
        r += 1;
    }
    ADJACENT_FILE_MASKS[sq.file() as usize] & rank_mask
}
