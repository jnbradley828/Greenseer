// board state: one bitboard per piece type plus one per color, side to move, castling/en passant
// rights, move clocks and an incrementally-updated zobrist hash. make_move/unmake_move apply a
// move and undo it exactly from an UndoInfo, without copying the board.
use crate::chess::bitboard::first_square;
use crate::chess::moves::{CASTLE, EN_PASSANT, Move};
use crate::chess::square::Square;
use crate::chess::zobrist::{ZOBRIST_CASTLING, ZOBRIST_EP, ZOBRIST_PIECES, ZOBRIST_SIDE};
use crate::chess::{BISHOP, Color, KING, KNIGHT, PAWN, QUEEN, ROOK};

pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

// castling_rights bits, in ZOBRIST_CASTLING order.
pub const WHITE_KINGSIDE: u8 = 0b1000;
pub const WHITE_QUEENSIDE: u8 = 0b0100;
pub const BLACK_KINGSIDE: u8 = 0b0010;
pub const BLACK_QUEENSIDE: u8 = 0b0001;
const CASTLING_RIGHTS: [u8; 4] = [
    WHITE_KINGSIDE,
    WHITE_QUEENSIDE,
    BLACK_KINGSIDE,
    BLACK_QUEENSIDE,
];

// both of a side's castling rights.
pub const fn castling_rights_of(color: Color) -> u8 {
    match color {
        Color::White => WHITE_KINGSIDE | WHITE_QUEENSIDE,
        Color::Black => BLACK_KINGSIDE | BLACK_QUEENSIDE,
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ChessBoard {
    pub pawns: u64,
    pub knights: u64,
    pub bishops: u64,
    pub rooks: u64,
    pub queens: u64,
    pub kings: u64,
    pub white_pieces: u64,
    pub black_pieces: u64,
    pub side_to_move: Color,
    pub en_passant: Option<Square>, // the square a pawn could capture onto en passant
    pub castling_rights: u8,
    pub halfmove_clock: u8, // half moves since the last capture or pawn move (fifty-move rule)
    pub fullmove_number: u16,
    pub zobrist_hash: u64,
}

// everything make_move changes that can't be recomputed from the move itself.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UndoInfo {
    pub halfmove_clock: u8,
    pub castling_rights: u8,
    pub en_passant: Option<Square>,
    pub captured_type: Option<u8>,
    pub zobrist_hash: u64,
}

impl ChessBoard {
    pub fn startpos() -> Self {
        Self::from_fen(START_FEN).unwrap()
    }

    pub fn from_fen(fen: &str) -> Result<Self, String> {
        if !verify_fen(fen) {
            return Err(format!("invalid FEN: {fen}"));
        }
        let fields: Vec<&str> = fen.split_whitespace().collect();
        let mut board = ChessBoard {
            pawns: 0,
            knights: 0,
            bishops: 0,
            rooks: 0,
            queens: 0,
            kings: 0,
            white_pieces: 0,
            black_pieces: 0,
            side_to_move: if fields[1] == "w" {
                Color::White
            } else {
                Color::Black
            },
            en_passant: None,
            castling_rights: 0,
            halfmove_clock: fields[4].parse().map_err(|_| "invalid halfmove clock")?,
            fullmove_number: fields[5].parse().map_err(|_| "invalid fullmove number")?,
            zobrist_hash: 0,
        };

        // ranks are listed 8 down to 1, each from the a file to the h file.
        for (rank_from_top, rank) in fields[0].split('/').enumerate() {
            let mut file = 0;
            for ch in rank.chars() {
                if let Some(empty) = ch.to_digit(10) {
                    file += empty as u8;
                    continue;
                }
                let piece = match ch.to_ascii_lowercase() {
                    'p' => PAWN,
                    'n' => KNIGHT,
                    'b' => BISHOP,
                    'r' => ROOK,
                    'q' => QUEEN,
                    _ => KING,
                };
                let color = if ch.is_ascii_uppercase() {
                    Color::White
                } else {
                    Color::Black
                };
                board.toggle_piece(
                    Square::from_file_rank(file, 7 - rank_from_top as u8),
                    piece,
                    color,
                );
                file += 1;
            }
        }

        for ch in fields[2].chars() {
            board.castling_rights |= match ch {
                'K' => WHITE_KINGSIDE,
                'Q' => WHITE_QUEENSIDE,
                'k' => BLACK_KINGSIDE,
                'q' => BLACK_QUEENSIDE,
                _ => 0,
            };
        }
        if fields[3] != "-" {
            board.en_passant = Some(Square::from_name(fields[3])?);
        }
        board.zobrist_hash = board.generate_zobrist_hash();
        Ok(board)
    }

    pub fn pieces_of(&self, color: Color) -> u64 {
        match color {
            Color::White => self.white_pieces,
            Color::Black => self.black_pieces,
        }
    }

    pub fn pawns_of(&self, color: Color) -> u64 {
        self.pawns & self.pieces_of(color)
    }

    pub fn king_square(&self, color: Color) -> Square {
        first_square(self.kings & self.pieces_of(color))
    }

    pub fn pieces_of_type(&self, piece: u8) -> u64 {
        match piece {
            PAWN => self.pawns,
            KNIGHT => self.knights,
            BISHOP => self.bishops,
            ROOK => self.rooks,
            QUEEN => self.queens,
            _ => self.kings,
        }
    }

    pub fn occupancy(&self) -> u64 {
        self.white_pieces | self.black_pieces
    }

    pub fn is_occupied(&self, sq: Square) -> bool {
        self.occupancy() & sq.bb() != 0
    }

    // does this side have a knight/bishop/rook/queen.
    pub fn has_non_pawn_material(&self, color: Color) -> bool {
        (self.knights | self.bishops | self.rooks | self.queens) & self.pieces_of(color) != 0
    }

    pub fn piece_type_at(&self, sq: Square) -> Option<u8> {
        let bb = sq.bb();
        if self.pawns & bb != 0 {
            Some(PAWN)
        } else if self.knights & bb != 0 {
            Some(KNIGHT)
        } else if self.bishops & bb != 0 {
            Some(BISHOP)
        } else if self.rooks & bb != 0 {
            Some(ROOK)
        } else if self.queens & bb != 0 {
            Some(QUEEN)
        } else if self.kings & bb != 0 {
            Some(KING)
        } else {
            None
        }
    }

    // assumes mv is pseudo-legal for this position. Err only for moves that can't be applied at
    // all (no piece to move, wrong color, malformed castle) - the board is unchanged then.
    pub fn make_move(&mut self, mv: Move) -> Result<UndoInfo, String> {
        let (from, to, flag) = (mv.from(), mv.to(), mv.flag());
        let us = self.side_to_move;
        let Some(moving_type) = self.piece_type_at(from) else {
            return Err(format!("no piece on {}", from.name()));
        };
        if self.pieces_of(us) & from.bb() == 0 {
            return Err("piece belongs to the side not on move".to_string());
        }
        let castle_rook = if flag == CASTLE {
            Some(castling_rook_squares(to)?)
        } else {
            None
        };

        let captured_type = match flag {
            EN_PASSANT => Some(PAWN),
            _ if mv.is_capture() => self.piece_type_at(to),
            _ => None,
        };
        let undo = UndoInfo {
            halfmove_clock: self.halfmove_clock,
            castling_rights: self.castling_rights,
            en_passant: self.en_passant,
            captured_type,
            zobrist_hash: self.zobrist_hash,
        };

        // en passant rights last one move.
        if let Some(ep) = self.en_passant.take() {
            self.zobrist_hash ^= ZOBRIST_EP[ep.file() as usize];
        }

        if let Some(captured) = captured_type {
            let captured_sq = if flag == EN_PASSANT {
                en_passant_victim(to, us)
            } else {
                to
            };
            self.remove_piece(captured_sq, captured, !us);
            if captured == ROOK {
                self.clear_castling_rights(corner_castling_right(to));
            }
        }

        self.remove_piece(from, moving_type, us);
        self.add_piece(to, mv.promotion_piece().unwrap_or(moving_type), us);

        match moving_type {
            PAWN if from.index().abs_diff(to.index()) == 16 => {
                // double push: the skipped square becomes capturable en passant.
                let skipped = Square::new(((from.index() + to.index()) / 2) as u8);
                self.en_passant = Some(skipped);
                self.zobrist_hash ^= ZOBRIST_EP[skipped.file() as usize];
            }
            ROOK => self.clear_castling_rights(corner_castling_right(from)),
            KING => {
                self.clear_castling_rights(castling_rights_of(us));
                if let Some((rook_from, rook_to)) = castle_rook {
                    self.remove_piece(rook_from, ROOK, us);
                    self.add_piece(rook_to, ROOK, us);
                }
            }
            _ => {}
        }

        self.halfmove_clock = if moving_type == PAWN || captured_type.is_some() {
            0
        } else {
            self.halfmove_clock + 1
        };
        if us == Color::Black {
            self.fullmove_number += 1;
        }
        self.side_to_move = !us;
        self.zobrist_hash ^= ZOBRIST_SIDE;

        Ok(undo)
    }

    // reverses make_move(mv). piece bits are toggled back; everything else (including the hash)
    // is restored from undo.
    pub fn unmake_move(&mut self, mv: Move, undo: &UndoInfo) -> Result<(), String> {
        let (from, to, flag) = (mv.from(), mv.to(), mv.flag());
        let us = !self.side_to_move; // the side that made the move
        let Some(placed_type) = self.piece_type_at(to) else {
            return Err(format!("no piece on {} to unmake", to.name()));
        };
        if self.is_occupied(from) {
            return Err(format!(
                "{} is occupied - can't unmake onto it",
                from.name()
            ));
        }

        let moving_type = if mv.promotion_piece().is_some() {
            PAWN
        } else {
            placed_type
        };
        self.toggle_piece(to, placed_type, us);
        self.toggle_piece(from, moving_type, us);

        if flag == CASTLE {
            let (rook_from, rook_to) = castling_rook_squares(to)?;
            self.toggle_piece(rook_to, ROOK, us);
            self.toggle_piece(rook_from, ROOK, us);
        }
        if let Some(captured) = undo.captured_type {
            let captured_sq = if flag == EN_PASSANT {
                en_passant_victim(to, us)
            } else {
                to
            };
            self.toggle_piece(captured_sq, captured, !us);
        }

        self.castling_rights = undo.castling_rights;
        self.halfmove_clock = undo.halfmove_clock;
        self.en_passant = undo.en_passant;
        if us == Color::Black {
            self.fullmove_number -= 1;
        }
        self.side_to_move = us;
        self.zobrist_hash = undo.zobrist_hash;
        Ok(())
    }

    // the hash from scratch - make_move keeps it updated incrementally instead.
    pub fn generate_zobrist_hash(&self) -> u64 {
        let mut hash = 0;
        for sq in (0..64).map(Square::new) {
            if let Some(piece) = self.piece_type_at(sq) {
                let color = if self.white_pieces & sq.bb() != 0 {
                    Color::White
                } else {
                    Color::Black
                };
                hash ^= zobrist_piece_key(sq, piece, color);
            }
        }
        for (i, right) in CASTLING_RIGHTS.into_iter().enumerate() {
            if self.castling_rights & right != 0 {
                hash ^= ZOBRIST_CASTLING[i];
            }
        }
        if let Some(ep) = self.en_passant {
            hash ^= ZOBRIST_EP[ep.file() as usize];
        }
        if self.side_to_move == Color::White {
            hash ^= ZOBRIST_SIDE;
        }
        hash
    }

    fn pieces_of_type_mut(&mut self, piece: u8) -> &mut u64 {
        match piece {
            PAWN => &mut self.pawns,
            KNIGHT => &mut self.knights,
            BISHOP => &mut self.bishops,
            ROOK => &mut self.rooks,
            QUEEN => &mut self.queens,
            _ => &mut self.kings,
        }
    }

    // flips a piece's bits on/off, without touching the hash.
    fn toggle_piece(&mut self, sq: Square, piece: u8, color: Color) {
        *self.pieces_of_type_mut(piece) ^= sq.bb();
        match color {
            Color::White => self.white_pieces ^= sq.bb(),
            Color::Black => self.black_pieces ^= sq.bb(),
        }
    }

    // add/remove: toggle plus the matching hash update. callers guarantee the square is empty
    // (add) or holds exactly that piece (remove). toggling is its own inverse, so both are the
    // same operation - the two names just say which one the caller means.
    fn add_piece(&mut self, sq: Square, piece: u8, color: Color) {
        self.toggle_piece(sq, piece, color);
        self.zobrist_hash ^= zobrist_piece_key(sq, piece, color);
    }

    fn remove_piece(&mut self, sq: Square, piece: u8, color: Color) {
        self.add_piece(sq, piece, color);
    }

    // drops the given rights, updating the hash for each one that was actually held.
    fn clear_castling_rights(&mut self, rights: u8) {
        let lost = self.castling_rights & rights;
        for (i, right) in CASTLING_RIGHTS.into_iter().enumerate() {
            if lost & right != 0 {
                self.zobrist_hash ^= ZOBRIST_CASTLING[i];
            }
        }
        self.castling_rights &= !rights;
    }
}

fn zobrist_piece_key(sq: Square, piece: u8, color: Color) -> u64 {
    ZOBRIST_PIECES[sq.index()][piece as usize + 6 * color.index()]
}

// the pawn an en passant capture onto `to` takes: beside the capturer, not on the target square.
fn en_passant_victim(to: Square, capturer: Color) -> Square {
    match capturer {
        Color::White => to.offset(-8),
        Color::Black => to.offset(8),
    }
}

// the right lost when a rook leaves (or is captured on) a corner. 0 for other squares.
fn corner_castling_right(sq: Square) -> u8 {
    match sq.index() {
        0 => WHITE_QUEENSIDE,  // a1
        7 => WHITE_KINGSIDE,   // h1
        56 => BLACK_QUEENSIDE, // a8
        63 => BLACK_KINGSIDE,  // h8
        _ => 0,
    }
}

// (rook from, rook to) for a castle whose king lands on king_to.
fn castling_rook_squares(king_to: Square) -> Result<(Square, Square), String> {
    let (from, to) = match king_to.index() {
        2 => (0, 3),    // c1: a1 -> d1
        6 => (7, 5),    // g1: h1 -> f1
        58 => (56, 59), // c8: a8 -> d8
        62 => (63, 61), // g8: h8 -> f8
        _ => return Err(format!("{} is not a castling target", king_to.name())),
    };
    Ok((Square::new(from), Square::new(to)))
}

// checks a FEN's structure: 6 fields, 8 ranks of 8 squares, exactly one king per side, and valid
// side-to-move, castling, en passant (rank 3 or 6) and move-number fields.
pub fn verify_fen(fen: &str) -> bool {
    let fields: Vec<&str> = fen.split_whitespace().collect();
    let [placement, side, castling, en_passant, halfmove, fullmove] = fields[..] else {
        return false;
    };

    let ranks: Vec<&str> = placement.split('/').collect();
    let ranks_valid = ranks.len() == 8
        && ranks.iter().all(|rank| {
            let mut squares = 0;
            for ch in rank.chars() {
                match ch {
                    '1'..='8' => squares += ch.to_digit(10).unwrap(),
                    'p' | 'n' | 'b' | 'r' | 'q' | 'k' | 'P' | 'N' | 'B' | 'R' | 'Q' | 'K' => {
                        squares += 1
                    }
                    _ => return false,
                }
            }
            squares == 8
        });
    let one_king_each = placement.matches('K').count() == 1 && placement.matches('k').count() == 1;

    let castling_valid =
        castling == "-" || (castling.len() <= 4 && castling.chars().all(|c| "KQkq".contains(c)));
    let en_passant_valid =
        en_passant == "-" || matches!(en_passant.as_bytes(), [b'a'..=b'h', b'3' | b'6']);
    let clocks_valid =
        halfmove.parse::<u16>().is_ok() && fullmove.parse::<u16>().is_ok_and(|n| n > 0);

    ranks_valid
        && one_king_each
        && matches!(side, "w" | "b")
        && castling_valid
        && en_passant_valid
        && clocks_valid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chess::moves::{CAPTURE, PROMOTION, PROMOTION_CAPTURE, QUIET};

    fn mv(from: u8, to: u8, flag: u8) -> Move {
        Move::new(Square::new(from), Square::new(to), flag)
    }

    #[test]
    fn startpos_bitboards() {
        let board = ChessBoard::startpos();
        assert_eq!(board.pawns, 0x00FF00000000FF00);
        assert_eq!(board.knights, 0x4200000000000042);
        assert_eq!(board.bishops, 0x2400000000000024);
        assert_eq!(board.rooks, 0x8100000000000081);
        assert_eq!(board.queens, 0x0800000000000008);
        assert_eq!(board.kings, 0x1000000000000010);
        assert_eq!(board.white_pieces, 0x000000000000FFFF);
        assert_eq!(board.black_pieces, 0xFFFF000000000000);
        assert_eq!(board.side_to_move, Color::White);
        assert_eq!(board.castling_rights, 0b1111);
        assert_eq!(board.en_passant, None);
        assert_eq!((board.halfmove_clock, board.fullmove_number), (0, 1));
    }

    #[test]
    fn fen_fields() {
        let board = ChessBoard::from_fen(
            "r2qkbnr/1p2pppp/p1n5/3p4/3P1B2/3Q1N2/PPP2PPP/RN2K1R1 b Qkq - 2 8",
        )
        .unwrap();
        assert_eq!(board.rooks, 0x8100000000000041);
        assert_eq!(board.side_to_move, Color::Black);
        assert_eq!(
            board.castling_rights,
            WHITE_QUEENSIDE | castling_rights_of(Color::Black)
        );
        assert_eq!((board.halfmove_clock, board.fullmove_number), (2, 8));

        let board =
            ChessBoard::from_fen("rnbqkbnr/pppppppp/8/8/6pP/8/PPPPPPP1/RNBQKBNR b KQkq h3 0 1")
                .unwrap();
        assert_eq!(board.en_passant, Some(Square::new(23))); // h3
    }

    #[test]
    fn fen_validation() {
        let valid = [
            START_FEN,
            "1rbq1rk1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1/R1BQR1K1 w - - 1 18",
            "rnbqk2r/pp2nppp/2pbp3/3p4/3P4/1P1BPN2/PBP2PPP/RN1QK2R b KQkq - 2 6",
        ];
        let invalid = [
            "8/8/8/8/8/8/8/8 w - - 0 1", // no kings
            "1rbq1rk1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1/R1BQR1K1/1rbq1rk1 w - - 1 18", // 9 ranks
            "1rbq1rk1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1 w - - 1 18", // 7 ranks
            "1rbq1rk1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1/R2BQR1K1 w - - 1 18", // 9 squares
            "1rbq1rk1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1/RBQR1K1 w - - 1 18", // 7 squares
            "1rbq1ak1/5pbp/2pNn1p1/p1Pn4/Pp1P4/1B3N1P/1P3PP1/R1BQR1K1 w - - 1 18", // 'a'
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR v KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR ww KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkqK - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQka - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w -K - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq a33 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq i3 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq a2 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - -1 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - a 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 -1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 0",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0",
        ];
        for fen in valid {
            assert!(verify_fen(fen), "{fen} should be valid");
        }
        for fen in invalid {
            assert!(!verify_fen(fen), "{fen} should be invalid");
        }
    }

    #[test]
    fn piece_types_from_start() {
        let board = ChessBoard::startpos();
        let back_rank = [ROOK, KNIGHT, BISHOP, QUEEN, KING, BISHOP, KNIGHT, ROOK];
        for file in 0..8 {
            let at = |rank| board.piece_type_at(Square::from_file_rank(file, rank));
            assert_eq!(at(0), Some(back_rank[file as usize]));
            assert_eq!(at(1), Some(PAWN));
            assert_eq!(at(2), None);
            assert_eq!(at(6), Some(PAWN));
            assert_eq!(at(7), Some(back_rank[file as usize]));
        }
    }

    // (before, move, after). comparing against a board parsed from `after` checks every field,
    // including the incrementally-updated hash against a freshly computed one.
    #[test]
    fn make_and_unmake_moves() {
        let cases = [
            (
                START_FEN,
                mv(12, 28, QUIET),
                "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1",
            ),
            (
                "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1",
                mv(62, 45, QUIET),
                "rnbqkb1r/pppppppp/5n2/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 1 2",
            ),
            (
                "rnbqkb1r/ppppppp1/5n1p/4P3/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 3",
                mv(36, 45, CAPTURE),
                "rnbqkb1r/ppppppp1/5P1p/8/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3",
            ),
            (
                "rnbqkbnr/ppp1pppp/8/3pP3/8/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 1",
                mv(36, 43, EN_PASSANT),
                "rnbqkbnr/ppp1pppp/3P4/8/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
            ),
            (
                "rnbqk2r/pppp1ppp/5n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 0 1",
                mv(4, 6, CASTLE),
                "rnbqk2r/pppp1ppp/5n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 b kq - 1 1",
            ),
            (
                "rnbqk2r/pppp1ppp/5n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 b kq - 1 1",
                mv(60, 62, CASTLE),
                "rnbq1rk1/pppp1ppp/5n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w - - 2 2",
            ),
            (
                "r3kbnr/pppqpppp/2n5/3p1b2/3P1B2/2N1P3/PPPQ1PPP/R3KBNR b KQkq - 0 1",
                mv(60, 58, CASTLE),
                "2kr1bnr/pppqpppp/2n5/3p1b2/3P1B2/2N1P3/PPPQ1PPP/R3KBNR w KQ - 1 2",
            ),
            (
                "2kr1bnr/pppqpppp/2n5/3p1b2/3P1B2/2N1P3/PPPQ1PPP/R3KBNR w KQ - 1 2",
                mv(4, 2, CASTLE),
                "2kr1bnr/pppqpppp/2n5/3p1b2/3P1B2/2N1P3/PPPQ1PPP/2KR1BNR b - - 2 2",
            ),
            // rooks leaving their corners drop one right each
            (
                "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
                mv(0, 1, QUIET),
                "r3k2r/8/8/8/8/8/8/1R2K2R b Kkq - 1 1",
            ),
            (
                "r3k2r/8/8/8/8/8/8/1R2K2R b Kkq - 1 1",
                mv(56, 57, QUIET),
                "1r2k2r/8/8/8/8/8/8/1R2K2R w Kk - 2 2",
            ),
            (
                "1r2k2r/8/8/8/8/8/8/1R2K2R w Kk - 2 2",
                mv(7, 6, QUIET),
                "1r2k2r/8/8/8/8/8/8/1R2K1R1 b k - 3 2",
            ),
            (
                "1r2k2r/8/8/8/8/8/8/1R2K1R1 b k - 3 2",
                mv(63, 62, QUIET),
                "1r2k1r1/8/8/8/8/8/8/1R2K1R1 w - - 4 3",
            ),
            // capturing a corner rook drops the victim's right too
            (
                "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
                mv(0, 56, CAPTURE),
                "R3k2r/8/8/8/8/8/8/4K2R b Kk - 0 1",
            ),
            (
                "8/P7/8/8/8/8/8/K1k5 w - - 0 1",
                mv(48, 56, PROMOTION + 3),
                "Q7/8/8/8/8/8/8/K1k5 b - - 0 1",
            ),
            (
                "8/P7/8/8/8/8/8/K1k5 w - - 0 1",
                mv(48, 56, PROMOTION + 2),
                "R7/8/8/8/8/8/8/K1k5 b - - 0 1",
            ),
            (
                "8/P7/8/8/8/8/8/K1k5 w - - 0 1",
                mv(48, 56, PROMOTION + 1),
                "B7/8/8/8/8/8/8/K1k5 b - - 0 1",
            ),
            (
                "8/P7/8/8/8/8/8/K1k5 w - - 0 1",
                mv(48, 56, PROMOTION),
                "N7/8/8/8/8/8/8/K1k5 b - - 0 1",
            ),
            (
                "k1K5/8/8/8/8/8/p7/8 b - - 0 1",
                mv(8, 0, PROMOTION + 3),
                "k1K5/8/8/8/8/8/8/q7 w - - 0 2",
            ),
            (
                "k1K5/8/8/8/8/8/p7/8 b - - 0 1",
                mv(8, 0, PROMOTION),
                "k1K5/8/8/8/8/8/8/n7 w - - 0 2",
            ),
            (
                "k1K5/8/8/8/8/8/p7/1R6 b - - 0 1",
                mv(8, 1, PROMOTION_CAPTURE + 3),
                "k1K5/8/8/8/8/8/8/1q6 w - - 0 2",
            ),
            (
                "k1K5/8/8/8/8/8/p7/1R6 b - - 0 1",
                mv(8, 1, PROMOTION_CAPTURE + 2),
                "k1K5/8/8/8/8/8/8/1r6 w - - 0 2",
            ),
        ];
        for (before, mv, after) in cases {
            let mut board = ChessBoard::from_fen(before).unwrap();
            let undo = board.make_move(mv).unwrap();
            assert_eq!(board, ChessBoard::from_fen(after).unwrap(), "make {before}");
            board.unmake_move(mv, &undo).unwrap();
            assert_eq!(
                board,
                ChessBoard::from_fen(before).unwrap(),
                "unmake {before}"
            );
        }
    }

    #[test]
    fn make_move_rejects_unmovable_pieces() {
        let mut board = ChessBoard::startpos();
        assert!(board.make_move(mv(20, 28, QUIET)).is_err()); // empty e3
        assert!(board.make_move(mv(52, 44, QUIET)).is_err()); // black pawn, white to move
        assert_eq!(board, ChessBoard::startpos());
    }
}
