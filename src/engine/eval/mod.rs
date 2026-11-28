// static evaluation: scores a position without looking ahead (negamax does the lookahead).
// material + piece-square tables, blended between middlegame and endgame weights by game phase,
// plus king safety, pawn structure, mobility and smaller terms. all weights live in
// eval_heuristics.toml.
mod king;
mod pawns;

use crate::chess::Color::{self, Black, White};
use crate::chess::attacks::{bishop_attacks, knight_attacks, queen_attacks, rook_attacks};
use crate::chess::bitboard::{FILE_MASK, squares};
use crate::chess::board::ChessBoard;
use crate::chess::square::Square;
use crate::chess::{BISHOP, KING, KNIGHT, PAWN, QUEEN, ROOK};
use crate::engine::params::{EvalParams, PAWN_VALUE, ep};
use king::{king_file_weakness_mult, king_zone, king_zone_pawn_attackers, pawn_shield_score};
use pawns::{pawn_backward, pawn_isolated, pawn_passed};
use std::ops::AddAssign;

// absolute score: positive = good for white.
pub fn evaluate(board: &ChessBoard) -> i16 {
    let balance = side_material(board, White, true) - side_material(board, Black, true);
    let total = side_material(board, White, true) + side_material(board, Black, true);
    balance + positional_mods(board, balance, total)
}

// score from the side to move's perspective (positive = good for them) - what negamax needs.
pub fn relative_evaluate(board: &ChessBoard) -> i16 {
    board.side_to_move.sign() * evaluate(board)
}

// one side's material, with or without pawns.
fn side_material(board: &ChessBoard, color: Color, include_pawns: bool) -> i16 {
    let ep = ep();
    let own = board.pieces_of(color);
    let pawns = if include_pawns {
        PAWN_VALUE * (board.pawns & own).count_ones() as i16
    } else {
        0
    };
    pawns
        + ep.piece_values[0] * (board.knights & own).count_ones() as i16
        + ep.piece_values[1] * (board.bishops & own).count_ones() as i16
        + ep.piece_values[2] * (board.rooks & own).count_ones() as i16
        + ep.piece_values[3] * (board.queens & own).count_ones() as i16
}

// a term with separate middlegame and endgame values, blended by game phase at the end.
#[derive(Clone, Copy, Default)]
struct Tapered {
    mg: i16,
    eg: i16,
}

impl AddAssign for Tapered {
    fn add_assign(&mut self, other: Self) {
        self.mg += other.mg;
        self.eg += other.eg;
    }
}

// everything except raw material, white-positive. net_material/total_material include pawns.
fn positional_mods(board: &ChessBoard, net_material: i16, total_material: i16) -> i16 {
    let ep = ep();
    let w_king_sq = board.king_square(White);
    let b_king_sq = board.king_square(Black);

    let mut tapered = Tapered::default();
    let mut mobility: i16 = 0;
    // raw attack units against each side's king, summed before the nonlinear scaling.
    let mut units_on_black_king: i16 = 0;
    let mut units_on_white_king: i16 = 0;
    for piece_type in PAWN..=KING {
        let white = piece_terms(piece_type, White, board, b_king_sq);
        let black = piece_terms(piece_type, Black, board, w_king_sq);
        tapered += white.score;
        tapered += black.score;
        mobility += white.mobility + black.mobility;
        units_on_black_king += white.king_attack_units;
        units_on_white_king += black.king_attack_units;
    }

    tapered.mg += king_danger(units_on_black_king, b_king_sq, Black, board)
        - king_danger(units_on_white_king, w_king_sq, White, board);
    tapered += bishop_pair(board, ep);
    tapered += doubled_pawns(board, ep);

    phase_blend(board, ep, tapered)
        + mobility
        + trade_incentive(ep, net_material, total_material)
        + early_queen_penalty(board, ep)
        + board.side_to_move.sign() * ep.tempo_bonus
}

// all non-pawn material on the board = pure middlegame, none = pure endgame.
fn phase_blend(board: &ChessBoard, ep: &EvalParams, score: Tapered) -> i16 {
    let non_pawn_material = side_material(board, White, false) + side_material(board, Black, false);
    let mg_frac = non_pawn_material as f32 / ep.mg_phase_span as f32;
    (mg_frac * score.mg as f32 + (1.0 - mg_frac) * score.eg as f32).round() as i16
}

// king safety (mg only): nonlinear scaling of the attacker's raw units, clamped to avoid unbounded
// swings. open/semi-open files at the defending king amplify existing pressure rather than adding
// danger on their own.
fn king_danger(attack_units: i16, king_sq: Square, defender: Color, board: &ChessBoard) -> i16 {
    let ep = ep();
    let units = attack_units.min(ep.max_king_attack_units) as f32;
    let base_danger = ep.king_attack_linear * units + ep.king_attack_quadratic * units * units;
    (base_danger * king_file_weakness_mult(king_sq, defender, board)).round() as i16
}

fn bishop_pair(board: &ChessBoard, ep: &EvalParams) -> Tapered {
    let mut score = Tapered::default();
    for color in [White, Black] {
        if (board.bishops & board.pieces_of(color)).count_ones() >= 2 {
            score.mg += color.sign() * ep.mg_bishop_pair_bonus;
            score.eg += color.sign() * ep.eg_bishop_pair_bonus;
        }
    }
    score
}

// every pawn beyond the first on a file is penalized.
fn doubled_pawns(board: &ChessBoard, ep: &EvalParams) -> Tapered {
    let extra_pawns = |color: Color| -> i16 {
        let own_pawns = board.pawns_of(color);
        FILE_MASK
            .iter()
            .map(|&file_mask| ((file_mask & own_pawns).count_ones() as i16 - 1).max(0))
            .sum()
    };
    let net = extra_pawns(White) - extra_pawns(Black);
    Tapered {
        mg: -net * ep.mg_doubled_pawn_penalty,
        eg: -net * ep.eg_doubled_pawn_penalty,
    }
}

// when ahead, trading down raises net/total - so trades score better (and worse when behind).
fn trade_incentive(ep: &EvalParams, net_material: i16, total_material: i16) -> i16 {
    (100.0 * ep.trade_incentive_factor * (net_material as f32 / total_material as f32)).round()
        as i16
}

// queen off its home square in the first 6 moves, scaled down as the opening goes on.
fn early_queen_penalty(board: &ChessBoard, ep: &EvalParams) -> i16 {
    if board.fullmove_number > 6 {
        return 0;
    }
    let penalty = (7 - board.fullmove_number) as i16 * ep.early_queen_factor;
    let mut score = 0;
    let d1 = Square::from_file_rank(3, 0);
    let d8 = Square::from_file_rank(3, 7);
    for (color, home) in [(White, d1), (Black, d8)] {
        if board.queens & board.pieces_of(color) & home.bb() == 0 {
            score -= color.sign() * penalty;
        }
    }
    score
}

// one piece type's terms for one side, already signed white-positive - except king_attack_units,
// which is raw and unsigned (the caller scales each side's total once).
struct PieceTerms {
    score: Tapered,
    mobility: i16,
    king_attack_units: i16,
}

fn piece_terms(
    piece_type: u8,
    color: Color,
    board: &ChessBoard,
    enemy_king_sq: Square,
) -> PieceTerms {
    let ep = ep();
    let (mg_table, eg_table, mobility_weight) = piece_tables(ep, piece_type);
    let sign = color.sign();
    let own = board.pieces_of(color);
    let occupancy = board.occupancy();
    let enemy_king_zone = king_zone(enemy_king_sq);

    let mut terms = PieceTerms {
        score: Tapered::default(),
        mobility: 0,
        king_attack_units: 0,
    };

    let pieces = own & board.pieces_of_type(piece_type);
    if piece_type == PAWN {
        // all pawns at once via a precomputed mask, instead of generating attacks per pawn.
        terms.king_attack_units += (pieces & king_zone_pawn_attackers(color, enemy_king_sq))
            .count_ones() as i16
            * ep.king_attack_weight[0];
    }

    for sq in squares(pieces) {
        // tables are written from white's side - black reads them rank-flipped.
        let table_sq = match color {
            White => sq,
            Black => sq.flipped(),
        };
        terms.score.mg += sign * mg_table[table_sq.index()];
        terms.score.eg += sign * eg_table[table_sq.index()];

        // knights through queens: mobility and king pressure, each with its own weight. (pawn
        // pressure is counted all at once above; kings have neither term.)
        if (KNIGHT..=QUEEN).contains(&piece_type) {
            let attacks = !own
                & match piece_type {
                    KNIGHT => knight_attacks(sq),
                    BISHOP => bishop_attacks(sq, occupancy),
                    ROOK => rook_attacks(sq, occupancy),
                    _ => queen_attacks(sq, occupancy),
                };
            terms.mobility += sign * attacks.count_ones() as i16 * mobility_weight;
            terms.king_attack_units += (attacks & enemy_king_zone).count_ones() as i16
                * ep.king_attack_weight[piece_type as usize];
        }

        match piece_type {
            PAWN => terms.score += pawn_structure(ep, sq, color, board),
            ROOK => {
                let file_mask = FILE_MASK[sq.file() as usize];
                if file_mask & board.pawns == 0 {
                    terms.score.mg += sign * ep.open_file_rook;
                } else if file_mask & board.pawns_of(color) == 0 {
                    terms.score.mg += sign * ep.semiopen_file_rook;
                }
            }
            KING => terms.score.mg += sign * pawn_shield_score(sq, color, board),
            _ => {}
        }
    }

    terms
}

// passed-pawn bonus, isolated/backward penalties for one pawn. white-positive.
fn pawn_structure(ep: &EvalParams, sq: Square, color: Color, board: &ChessBoard) -> Tapered {
    let sign = color.sign();
    let mut score = Tapered::default();
    // 0-based rank from this side's point of view (1 = starting rank, 6 = seventh rank).
    let relative_rank = match color {
        White => sq.rank(),
        Black => 7 - sq.rank(),
    };
    // a 7th-rank pawn is always passed - its bonus is baked into the pawn tables' 7th rank row.
    if relative_rank < 6 && pawn_passed(sq, color, board) {
        let idx = (relative_rank - 1) as usize; // bonus tables start at the starting rank
        score.mg += sign * ep.mg_passed_pawn_bonus[idx];
        score.eg += sign * ep.eg_passed_pawn_bonus[idx];
    }
    if pawn_isolated(sq, color, board) {
        score.mg -= sign * ep.mg_isolated_pawn_penalty;
        score.eg -= sign * ep.eg_isolated_pawn_penalty;
    } else if pawn_backward(sq, color, board) {
        score.mg -= sign * ep.mg_backward_pawn_penalty;
        score.eg -= sign * ep.eg_backward_pawn_penalty;
    }
    score
}

// (mg table, eg table, mobility weight) for a piece type. pawns and kings have no mobility term.
fn piece_tables(ep: &EvalParams, piece_type: u8) -> (&[i16; 64], &[i16; 64], i16) {
    match piece_type {
        PAWN => (&ep.mg_pawn_mod, &ep.eg_pawn_mod, 0),
        KNIGHT => (&ep.mg_knight_mod, &ep.eg_knight_mod, ep.mobility_bonus[0]),
        BISHOP => (&ep.mg_bishop_mod, &ep.eg_bishop_mod, ep.mobility_bonus[1]),
        ROOK => (&ep.mg_rook_mod, &ep.eg_rook_mod, ep.mobility_bonus[2]),
        QUEEN => (&ep.mg_queen_mod, &ep.eg_queen_mod, ep.mobility_bonus[3]),
        _ => (&ep.mg_king_mod, &ep.eg_king_mod, 0),
    }
}
