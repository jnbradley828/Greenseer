// king safety helpers: the king zone, pawn shield, and open files near the king.
use crate::chess::Color;
use crate::chess::attacks::{king_attacks, pawn_attacks};
use crate::chess::bitboard::{FILE_MASK, RANK_MASK, per_color_table, per_square_table};
use crate::chess::board::ChessBoard;
use crate::chess::square::Square;
use crate::engine::params::ep;

// [square]: the king's square plus up to 8 surrounding squares.
const KING_ZONE_MASKS: [u64; 64] = per_square_table!(king_zone_mask);

// [attacker color][king square]: squares an attacking pawn must stand on to hit any square of
// that king's zone - lets pawn pressure be one AND + popcount instead of per-pawn attack
// generation.
const KING_ZONE_PAWN_ATTACKERS: [[u64; 64]; 2] = per_color_table!(king_zone_pawn_attacker_mask);

pub fn king_zone(king_sq: Square) -> u64 {
    KING_ZONE_MASKS[king_sq.index()]
}

pub fn king_zone_pawn_attackers(attacker: Color, king_sq: Square) -> u64 {
    KING_ZONE_PAWN_ATTACKERS[attacker.index()][king_sq.index()]
}

// sums mg_pawn_shield_bonus over the king's file and both neighbouring files.
pub fn pawn_shield_score(king_sq: Square, color: Color, board: &ChessBoard) -> i16 {
    let ep = ep();
    let own_pawns = board.pawns_of(color);
    files_around_king(king_sq)
        .map(|file_mask| {
            ep.mg_pawn_shield_bonus[shield_tier(file_mask & own_pawns, king_sq.rank(), color)]
        })
        .sum()
}

// multiplier on king-attack danger: 1.0, plus a bonus per open or semi-open file at the king.
pub fn king_file_weakness_mult(king_sq: Square, color: Color, board: &ChessBoard) -> f32 {
    let ep = ep();
    let own_pawns = board.pawns_of(color);
    let mut mult: f32 = 1.0;
    for file_mask in files_around_king(king_sq) {
        if file_mask & board.pawns == 0 {
            mult += ep.king_open_file_mult;
        } else if file_mask & own_pawns == 0 {
            mult += ep.king_semiopen_file_mult;
        }
    }
    mult
}

// masks of the king's file and its neighbours, left to right, clipped at the board edge.
fn files_around_king(king_sq: Square) -> impl Iterator<Item = u64> {
    let king_file = king_sq.file() as i8;
    (king_file - 1..=king_file + 1)
        .filter(|file| (0..8).contains(file))
        .map(|file| FILE_MASK[file as usize])
}

// shield tier for one file: 0 = own pawn 1 rank ahead of the king, 1 = 2 ranks ahead,
// 2 = further or missing.
fn shield_tier(file_pawns: u64, king_rank: u8, color: Color) -> usize {
    for dist in 1..=2i8 {
        let target_rank = king_rank as i8 + dist * color.sign() as i8;
        if (0..8).contains(&target_rank) && RANK_MASK[target_rank as usize] & file_pawns != 0 {
            return (dist - 1) as usize;
        }
    }
    2
}

const fn king_zone_mask(sq: Square) -> u64 {
    king_attacks(sq) | sq.bb()
}

// an attacking pawn hits a zone square from where a defending pawn on that square would capture.
const fn king_zone_pawn_attacker_mask(attacker: Color, king_sq: Square) -> u64 {
    let mut zone = KING_ZONE_MASKS[king_sq.index()];
    let mut mask: u64 = 0;
    while zone != 0 {
        let sq = Square::new(zone.trailing_zeros() as u8);
        zone &= zone - 1;
        mask |= pawn_attacks(attacker.opponent(), sq);
    }
    mask
}
