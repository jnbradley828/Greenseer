// move generation: pseudo-legal moves (piece movement rules only), filtered to legal ones by a
// static check - is the king attacked once the move is applied? - computed with
// square_attacked's vacated/occupied overrides, so the board is never mutated.
//
// generation order is part of the search's behaviour (it breaks ties in move ordering), so it's
// fixed: pawns, knights, bishops, rooks, queens, king, castling - each piece in square order,
// each piece's targets in square order.
use crate::chess::Color;
use crate::chess::attacks::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, queen_attacks, rook_attacks,
    square_attacked,
};
use crate::chess::bitboard::squares;
use crate::chess::board::{
    BLACK_KINGSIDE, BLACK_QUEENSIDE, ChessBoard, WHITE_KINGSIDE, WHITE_QUEENSIDE,
};
use crate::chess::moves::{CAPTURE, CASTLE, EN_PASSANT, Move, PROMOTION, PROMOTION_CAPTURE, QUIET};
use crate::chess::square::Square;
use arrayvec::ArrayVec;

pub type MoveList = ArrayVec<Move, 256>;

pub fn legal_moves(board: &ChessBoard) -> MoveList {
    let mut moves = pseudo_legal_moves(board);
    moves.retain(|mv| is_legal(board, *mv));
    moves
}

// short-circuits on the first legal move - for callers that only need to know if one exists.
pub fn has_legal_moves(board: &ChessBoard) -> bool {
    pseudo_legal_moves(board)
        .iter()
        .any(|&mv| is_legal(board, mv))
}

pub fn pseudo_legal_moves(board: &ChessBoard) -> MoveList {
    let mut moves = MoveList::new();
    push_pawn_moves(board, &mut moves);
    push_piece_moves(board, &mut moves);
    push_king_moves(board, &mut moves);
    moves
}

// mv must be pseudo-legal for this position.
pub fn is_legal(board: &ChessBoard, mv: Move) -> bool {
    let us = board.side_to_move;
    let (from, to) = (mv.from(), mv.to());

    if mv.flag() == CASTLE {
        // the king may not castle out of, through, or into check.
        let king_path: u64 = match to.index() {
            2 => 0x1C,                // c1 d1 e1
            6 => 0x70,                // e1 f1 g1
            58 => 0x1C00000000000000, // c8 d8 e8
            62 => 0x7000000000000000, // e8 f8 g8
            _ => return false,
        };
        return squares(king_path).all(|sq| !square_attacked(board, sq, !us, 0, 0));
    }
    if board.kings & from.bb() != 0 {
        return !square_attacked(board, to, !us, from.bb(), 0);
    }

    let mut vacated = from.bb();
    if mv.flag() == EN_PASSANT {
        // the captured pawn leaves too - it can be the piece that was blocking a check.
        vacated |= match us {
            Color::White => to.offset(-8).bb(),
            Color::Black => to.offset(8).bb(),
        };
    }
    !square_attacked(board, board.king_square(us), !us, vacated, to.bb())
}

fn push_pawn_moves(board: &ChessBoard, moves: &mut MoveList) {
    let us = board.side_to_move;
    let own = board.pieces_of(us);
    let enemy = board.pieces_of(!us);
    let occupancy = board.occupancy();
    // forward step, and the (0-based) ranks a pawn promotes from and starts on.
    let (forward, promotion_rank, start_rank) = match us {
        Color::White => (8, 6, 1),
        Color::Black => (-8, 1, 6),
    };

    for from in squares(board.pawns & own) {
        let promotes = from.rank() == promotion_rank;

        for to in squares(pawn_attacks(us, from) & !own) {
            if Some(to) == board.en_passant {
                moves.push(Move::new(from, to, EN_PASSANT));
            } else if enemy & to.bb() != 0 {
                if promotes {
                    push_promotions(from, to, PROMOTION_CAPTURE, moves);
                } else {
                    moves.push(Move::new(from, to, CAPTURE));
                }
            }
        }

        let one_step = from.offset(forward);
        if occupancy & one_step.bb() != 0 {
            continue;
        }
        if promotes {
            push_promotions(from, one_step, PROMOTION, moves);
            continue;
        }
        moves.push(Move::new(from, one_step, QUIET));
        let two_step = one_step.offset(forward);
        if from.rank() == start_rank && occupancy & two_step.bb() == 0 {
            moves.push(Move::new(from, two_step, QUIET));
        }
    }
}

// one move per promotion piece, knight first.
fn push_promotions(from: Square, to: Square, base_flag: u8, moves: &mut MoveList) {
    for offset in 0..4 {
        moves.push(Move::new(from, to, base_flag + offset));
    }
}

// knights, bishops, rooks and queens.
fn push_piece_moves(board: &ChessBoard, moves: &mut MoveList) {
    let own = board.pieces_of(board.side_to_move);
    let occupancy = board.occupancy();

    for from in squares(board.knights & own) {
        push_targets(from, knight_attacks(from) & !own, occupancy, moves);
    }
    for from in squares(board.bishops & own) {
        push_targets(
            from,
            bishop_attacks(from, occupancy) & !own,
            occupancy,
            moves,
        );
    }
    for from in squares(board.rooks & own) {
        push_targets(from, rook_attacks(from, occupancy) & !own, occupancy, moves);
    }
    for from in squares(board.queens & own) {
        push_targets(
            from,
            queen_attacks(from, occupancy) & !own,
            occupancy,
            moves,
        );
    }
}

fn push_king_moves(board: &ChessBoard, moves: &mut MoveList) {
    let us = board.side_to_move;
    let own = board.pieces_of(us);
    let occupancy = board.occupancy();
    let king = board.king_square(us);
    push_targets(king, king_attacks(king) & !own, occupancy, moves);

    // castling needs the right and empty squares between king and rook. attacked squares are
    // checked later, in is_legal. (right, squares between, king from, king to)
    let castles: [(u8, u64, u8, u8); 2] = match us {
        Color::White => [(WHITE_KINGSIDE, 0x60, 4, 6), (WHITE_QUEENSIDE, 0x0E, 4, 2)],
        Color::Black => [
            (BLACK_KINGSIDE, 0x6000000000000000, 60, 62),
            (BLACK_QUEENSIDE, 0x0E00000000000000, 60, 58),
        ],
    };
    for (right, between, king_from, king_to) in castles {
        if board.castling_rights & right != 0 && occupancy & between == 0 {
            moves.push(Move::new(
                Square::new(king_from),
                Square::new(king_to),
                CASTLE,
            ));
        }
    }
}

// a move to each target square - a capture if something's there.
fn push_targets(from: Square, targets: u64, occupancy: u64, moves: &mut MoveList) {
    for to in squares(targets) {
        let flag = if occupancy & to.bb() != 0 {
            CAPTURE
        } else {
            QUIET
        };
        moves.push(Move::new(from, to, flag));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chess::board::START_FEN;

    fn mv(from: u8, to: u8, flag: u8) -> Move {
        Move::new(Square::new(from), Square::new(to), flag)
    }

    fn sorted(mut moves: MoveList) -> MoveList {
        moves.sort();
        moves
    }

    fn generated(fen: &str, push: fn(&ChessBoard, &mut MoveList)) -> MoveList {
        let mut moves = MoveList::new();
        push(&ChessBoard::from_fen(fen).unwrap(), &mut moves);
        sorted(moves)
    }

    #[test]
    fn pawn_moves_from_start() {
        let expected =
            (8..=15).flat_map(|from| [mv(from, from + 8, QUIET), mv(from, from + 16, QUIET)]);
        assert_eq!(
            generated(START_FEN, push_pawn_moves),
            sorted(expected.collect())
        );
    }

    #[test]
    fn pawn_promotions() {
        let captures = (8..=11).map(|flag| mv(14, 7, flag));
        let pushes = (4..=7).map(|flag| mv(14, 6, flag));
        assert_eq!(
            generated("k7/8/8/8/8/8/6p1/K6N b - - 0 1", push_pawn_moves),
            sorted(captures.chain(pushes).collect())
        );
    }

    #[test]
    fn pawn_en_passant() {
        let expected = MoveList::from_iter([mv(37, 45, QUIET), mv(37, 44, EN_PASSANT)]);
        assert_eq!(
            generated("k7/8/8/4pP2/8/8/8/K7 w - e6 0 2", push_pawn_moves),
            sorted(expected)
        );
    }

    #[test]
    fn piece_moves() {
        let expected = MoveList::from_iter([
            mv(1, 16, QUIET),
            mv(1, 18, QUIET),
            mv(6, 23, QUIET),
            mv(6, 21, QUIET),
        ]);
        assert_eq!(generated(START_FEN, push_piece_moves), sorted(expected));

        let expected = MoveList::from_iter([
            mv(57, 56, QUIET), // queen
            mv(57, 58, QUIET),
            mv(57, 59, QUIET),
            mv(57, 48, CAPTURE),
            mv(62, 61, QUIET), // rook
            mv(62, 63, QUIET),
            mv(62, 54, QUIET),
            mv(62, 46, QUIET),
            mv(55, 46, QUIET), // bishop
            mv(55, 37, CAPTURE),
        ]);
        assert_eq!(
            generated(
                "1q2k1r1/Ppp4b/8/5Pp1/4p3/8/8/K7 b - - 0 1",
                push_piece_moves
            ),
            sorted(expected)
        );
    }

    #[test]
    fn king_moves_and_castling() {
        let fen = "r3kbnr/pppP1ppp/4p3/8/8/4P3/PPPp1PPP/RNBQK2R w KQkq - 0 1";
        let expected = MoveList::from_iter([
            mv(4, 12, QUIET),
            mv(4, 5, QUIET),
            mv(4, 11, CAPTURE),
            mv(4, 6, CASTLE),
        ]);
        assert_eq!(generated(fen, push_king_moves), sorted(expected));

        let mut board = ChessBoard::from_fen(fen).unwrap();
        board.make_move(mv(8, 16, QUIET)).unwrap();
        let mut moves = MoveList::new();
        push_king_moves(&board, &mut moves);
        let expected = MoveList::from_iter([
            mv(60, 59, QUIET),
            mv(60, 52, QUIET),
            mv(60, 51, CAPTURE),
            mv(60, 58, CASTLE),
        ]);
        assert_eq!(sorted(moves), sorted(expected));
    }

    #[test]
    fn legality() {
        let cases = [
            // black pawn on d2 checks the king - no castling out of check
            (
                "r3kbnr/pppP1ppp/4p3/8/8/4P3/PPPp1PPP/RNBQK2R w KQkq - 0 1",
                mv(4, 6, CASTLE),
                false,
            ),
            (
                "r3kbnr/pppP1ppp/4p3/8/8/4P3/PPP2PPP/RNBQK2R w KQkq - 0 1",
                mv(4, 6, CASTLE),
                true,
            ),
            (
                "r3kbnr/pppP1ppp/4p3/8/8/4P3/PPP2PPP/RNBQK2R b KQkq - 0 1",
                mv(60, 58, CASTLE),
                false,
            ),
            (
                "r3kbnr/ppp2ppp/3p4/8/8/4P3/PPP2PPP/RNBQK2R b KQkq - 0 1",
                mv(60, 58, CASTLE),
                true,
            ),
            // pinned pawn can't capture off the e-file
            (
                "rnb1kb1r/ppppqppp/8/5n2/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 1",
                mv(28, 37, CAPTURE),
                false,
            ),
        ];
        for (fen, mv, expected) in cases {
            assert_eq!(
                is_legal(&ChessBoard::from_fen(fen).unwrap(), mv),
                expected,
                "{fen}"
            );
        }
    }

    #[test]
    fn legal_moves_from_start() {
        assert_eq!(legal_moves(&ChessBoard::startpos()).len(), 20);
    }
}
