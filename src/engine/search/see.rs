// static exchange evaluation: the material outcome of a capture sequence on one square, assuming
// both sides recapture with their least valuable piece and stop when continuing would lose.
use crate::chess::Color;
use crate::chess::attacks::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, queen_attacks, rook_attacks,
    square_attacked,
};
use crate::chess::bitboard::first_square;
use crate::chess::board::ChessBoard;
use crate::chess::moves::{EN_PASSANT, Move};
use crate::chess::{BISHOP, KING, KNIGHT, PAWN, QUEEN, ROOK};
use crate::engine::params::{PAWN_VALUE, ep, piece_value};
use arrayvec::ArrayVec;

// net material a capture wins (negative = it loses material). 0 for non-captures.
pub fn see(mv: Move, board: &ChessBoard) -> i16 {
    unfold_gains(capture_gains(mv, board))
}

// the full capture sequence on mv's target square, as the value of the piece taken at each step.
// attackers are used in ascending value order: pawn, knight, bishop, rook, queen, then king.
pub fn capture_gains(mv: Move, board: &ChessBoard) -> ArrayVec<i16, 32> {
    let ep = ep();
    let mut gains: ArrayVec<i16, 32> = ArrayVec::new();
    if !mv.is_capture() {
        return gains;
    }
    let (from, to) = (mv.from(), mv.to());
    // the piece standing on the target square after the latest capture - the next one taken.
    let mut occupying_type = board.piece_type_at(from).unwrap();

    // a king capture is assumed legal, so the captured piece must be undefended - nothing follows.
    if occupying_type == KING {
        gains.push(piece_value(ep, board.piece_type_at(to).unwrap()));
        return gains;
    }

    // squares emptied so far - lets sliders x-ray through pieces that already captured.
    let mut vacated: u64 = from.bb();

    if mv.flag() == EN_PASSANT {
        // en passant: the captured pawn isn't on the target square.
        gains.push(PAWN_VALUE);
        vacated |= match board.side_to_move {
            Color::White => to.offset(-8).bb(),
            Color::Black => to.offset(8).bb(),
        };
    } else {
        gains.push(piece_value(ep, board.piece_type_at(to).unwrap()));
    }

    let mut to_move = !board.side_to_move;
    // each side's piece_marker is the piece type (pawn .. queen) it tries next. assumes
    // pawn < knight < bishop < rook < queen in value, regardless of tuning.
    let mut white_piece_marker = PAWN;
    let mut black_piece_marker = PAWN;
    let mut sliding_misses: u8 = 0;

    loop {
        let piece_marker = match to_move {
            Color::White => &mut white_piece_marker,
            Color::Black => &mut black_piece_marker,
        };
        let own_pieces = board.pieces_of(to_move) & !vacated;
        let occupied = board.occupancy() & !vacated;

        let attackers = own_pieces
            & match *piece_marker {
                // pawns that capture onto `to` stand where an enemy pawn on `to` would capture.
                PAWN => pawn_attacks(!to_move, to) & board.pawns,
                KNIGHT => knight_attacks(to) & board.knights,
                BISHOP => bishop_attacks(to, occupied) & board.bishops,
                ROOK => rook_attacks(to, occupied) & board.rooks,
                QUEEN => queen_attacks(to, occupied) & board.queens,
                _ => 0,
            };

        if attackers == 0 {
            if (BISHOP..=QUEEN).contains(piece_marker) {
                // a slider miss isn't final - an x-ray may open up later - so the sequence only
                // ends after a miss on all three slider types in a row.
                sliding_misses += 1;
                if sliding_misses == 3 {
                    // out of attackers on both sides: the king may make the final capture, if it
                    // attacks the square and the enemy king can't recapture.
                    // (king adjacency is symmetric: a king attacks `to` iff `to` attacks it.)
                    let own_king_adjacent = king_attacks(to) & board.kings & own_pieces != 0;
                    let enemy_king_adjacent =
                        king_attacks(to) & board.kings & occupied & !own_pieces != 0;
                    if own_king_adjacent
                        && !enemy_king_adjacent
                        && !square_attacked(board, to, !to_move, vacated, 0)
                    {
                        gains.push(piece_value(ep, occupying_type));
                    }
                    break;
                }
            }
            // after queen, wrap back to bishop to catch x-rays (pawns/knights can't be uncovered).
            *piece_marker = if *piece_marker == QUEEN {
                BISHOP
            } else {
                *piece_marker + 1
            };
            continue;
        }

        sliding_misses = 0;
        // after a slider captures, the next attempt starts back at bishop.
        if *piece_marker > KNIGHT {
            *piece_marker = BISHOP;
        }
        // any one attacker of this type will do
        let attacker = first_square(attackers);
        gains.push(piece_value(ep, occupying_type));
        vacated |= attacker.bb();
        to_move = !to_move;
        occupying_type = board.piece_type_at(attacker).unwrap();
    }

    gains
}

// folds a capture_gains sequence back from the end into one score: at each step the side to
// move only continues the exchange if it doesn't lose by doing so.
pub fn unfold_gains(mut gains: ArrayVec<i16, 32>) -> i16 {
    if gains.is_empty() {
        return 0;
    }

    let mut i = gains.len() - 1;
    while i > 1 {
        if gains[i - 1] >= gains[i] {
            // continuing nets gains[i-1] - gains[i] - fold it into the earlier step.
            gains[i - 1] -= gains[i];
            i -= 1;
        } else {
            // continuing would lose - the side to move stops here, discard this trade.
            i -= 2;
            if gains.len() > 2 {
                gains.pop();
            }
        }
        gains.pop();
    }

    if gains.len() == 2 {
        gains[0] - gains[1]
    } else {
        gains[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chess::moves::CAPTURE;
    use crate::chess::square::Square;

    fn capture(from: u8, to: u8) -> Move {
        Move::new(Square::new(from), Square::new(to), CAPTURE)
    }

    // knight-bishop-rook-queen values, indexed like piece_values
    fn pv(i: usize) -> i16 {
        ep().piece_values[i]
    }

    fn long_sequence() -> ArrayVec<i16, 32> {
        [
            pv(2),
            PAWN_VALUE,
            PAWN_VALUE,
            PAWN_VALUE,
            PAWN_VALUE,
            pv(1),
            pv(1),
            pv(1),
            pv(1),
            pv(2),
            pv(2),
        ]
        .into_iter()
        .collect()
    }

    fn king_finish_sequence() -> ArrayVec<i16, 32> {
        [PAWN_VALUE, pv(0), pv(0), pv(0), pv(3)]
            .into_iter()
            .collect()
    }

    #[test]
    fn test_capture_gains() {
        let board =
            ChessBoard::from_fen("k2r4/1b3b2/2p1p3/3r4/2P1P3/1B3B2/3R4/K2Q4 w - - 0 1").unwrap();
        assert_eq!(capture_gains(capture(28, 35), &board), long_sequence());

        let board = ChessBoard::from_fen("8/8/2bn1n2/8/3kPK2/8/3NQ3/8 b - - 0 1").unwrap();
        assert_eq!(
            capture_gains(capture(43, 28), &board),
            king_finish_sequence()
        );
    }

    #[test]
    fn test_unfold_gains() {
        assert_eq!(unfold_gains(long_sequence()), pv(2));
        assert_eq!(unfold_gains(king_finish_sequence()), PAWN_VALUE);
    }
}
