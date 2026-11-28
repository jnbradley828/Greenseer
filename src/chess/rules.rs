// game-ending conditions that need more than the move list: check, and insufficient material.
use crate::chess::Color;
use crate::chess::attacks::square_attacked;
use crate::chess::bitboard::first_square;
use crate::chess::board::ChessBoard;
use crate::chess::square::Square;

// is this side's king attacked.
pub fn in_check(board: &ChessBoard, color: Color) -> bool {
    square_attacked(board, board.king_square(color), !color, 0, 0)
}

// neither side can ever mate: bare kings, a lone minor piece against a bare king, or one bishop
// each on the same square color.
pub fn is_insufficient_material(board: &ChessBoard) -> bool {
    let minors = board.knights | board.bishops;
    let white_count = (board.white_pieces & !board.kings).count_ones();
    let black_count = (board.black_pieces & !board.kings).count_ones();

    match (white_count, black_count) {
        (0, 0) => true,
        (0, 1) => board.black_pieces & minors != 0,
        (1, 0) => board.white_pieces & minors != 0,
        (1, 1) => {
            let white_bishop = board.white_pieces & board.bishops;
            let black_bishop = board.black_pieces & board.bishops;
            white_bishop != 0
                && black_bishop != 0
                && is_light(first_square(white_bishop)) == is_light(first_square(black_bishop))
        }
        _ => false,
    }
}

fn is_light(sq: Square) -> bool {
    (sq.file() + sq.rank()) % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_detection() {
        let board =
            ChessBoard::from_fen("rnbqkbnr/pppp1Bpp/8/4pp2/4P3/8/PPPP1PPP/RNBQK1NR b KQkq - 0 1")
                .unwrap();
        assert!(in_check(&board, Color::Black));
        assert!(!in_check(&ChessBoard::startpos(), Color::White));
        let board =
            ChessBoard::from_fen("rnbqkb1r/pppppppp/8/8/8/5nP1/PPPPPP2/RNBQKBNR w KQkq - 0 1")
                .unwrap();
        assert!(in_check(&board, Color::White));
    }

    #[test]
    fn insufficient_material() {
        let cases = [
            (
                "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
                false,
            ),
            ("k7/8/8/8/8/8/8/K7 w - - 0 1", true),     // K vs k
            ("k7/8/8/8/2b5/8/8/K7 w - - 0 1", true),   // K vs kb
            ("k7/8/8/8/8/4n3/8/K7 w - - 0 1", true),   // K vs kn
            ("k7/8/8/8/8/8/8/K6B b - - 0 1", true),    // KB vs k
            ("k7/4N3/8/8/8/8/8/K7 b - - 0 1", true),   // KN vs k
            ("k7/4b3/8/4B3/8/8/8/K7 w - - 0 1", true), // KB vs kb, same color
            ("k7/8/4b3/4B3/8/8/8/K7 w - - 0 1", false), // KB vs kb, opposite colors
            ("k7/8/8/8/8/8/8/K6R w - - 0 1", false),   // KR vs k
        ];
        for (fen, expected) in cases {
            let board = ChessBoard::from_fen(fen).unwrap();
            assert_eq!(is_insufficient_material(&board), expected, "{fen}");
        }
    }
}
