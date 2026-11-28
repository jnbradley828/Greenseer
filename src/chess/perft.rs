// perft: counts the leaf nodes of the full legal move tree to a fixed depth. the counts for
// standard positions are known, so any mismatch means move generation or make/unmake is wrong.
use crate::chess::board::ChessBoard;
use crate::chess::movegen::legal_moves;

pub fn perft(board: &mut ChessBoard, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let mut nodes = 0;
    for mv in legal_moves(board) {
        let undo = board.make_move(mv).unwrap();
        nodes += perft(board, depth - 1);
        board.unmake_move(mv, &undo).unwrap();
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chess::board::START_FEN;

    // reference counts: https://www.chessprogramming.org/Perft_Results
    fn assert_perft(fen: &str, expected: &[u64]) {
        let mut board = ChessBoard::from_fen(fen).unwrap();
        for (depth, &nodes) in expected.iter().enumerate() {
            assert_eq!(
                perft(&mut board, depth as u32),
                nodes,
                "{fen} depth {depth}"
            );
        }
        // make/unmake must leave the board exactly as it was.
        assert_eq!(board, ChessBoard::from_fen(fen).unwrap());
    }

    #[test]
    fn perft_start_position() {
        assert_perft(START_FEN, &[1, 20, 400, 8902, 197281, 4865609]);
    }

    #[test]
    fn perft_kiwipete() {
        assert_perft(
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            &[1, 48, 2039, 97862, 4085603],
        );
    }

    // en passant/promotion/check edge cases (chessprogramming position 3).
    #[test]
    fn perft_position_3() {
        assert_perft(
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            &[1, 14, 191, 2812, 43238, 674624],
        );
    }

    // promotions and castling rights (chessprogramming position 4).
    #[test]
    fn perft_position_4() {
        assert_perft(
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            &[1, 6, 264, 9467, 422333],
        );
    }

    // the zobrist hash kept by make_move must always equal one computed from scratch.
    #[test]
    fn incremental_hash_matches_full_recompute() {
        fn walk(board: &mut ChessBoard, depth: u32) {
            assert_eq!(board.zobrist_hash, board.generate_zobrist_hash());
            if depth == 0 {
                return;
            }
            for mv in legal_moves(board) {
                let undo = board.make_move(mv).unwrap();
                walk(board, depth - 1);
                board.unmake_move(mv, &undo).unwrap();
            }
        }
        for fen in [
            START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        ] {
            walk(&mut ChessBoard::from_fen(fen).unwrap(), 3);
        }
    }
}
