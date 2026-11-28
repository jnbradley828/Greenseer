// a game: the board plus move history, repetition counts, the cached legal move list and the
// result. two ways to play a move: make_move (validated, for uci) and make_search_move (trusted,
// cheaper, for the search).
use crate::chess::Color;
use crate::chess::board::{ChessBoard, UndoInfo};
use crate::chess::movegen::{MoveList, has_legal_moves, legal_moves};
use crate::chess::moves::Move;
use crate::chess::rules::{in_check, is_insufficient_material};
use crate::chess::zobrist::{ZOBRIST_EP, ZOBRIST_SIDE};
use rustc_hash::FxHashMap;

// stands in for the legal move list when it wasn't generated: "at least one legal move exists".
// lets check_result tell checkmate/stalemate apart without generating every move.
const UNGENERATED_MOVES: Move = Move::from_bits(u16::MAX);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameResult {
    InProgress,
    WhiteWins(WinReason),
    BlackWins(WinReason),
    Draw(DrawReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinReason {
    Checkmate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawReason {
    Stalemate,
    FiftyMoveRule,
    ThreefoldRepetition,
    InsufficientMaterial,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ChessGame {
    pub board: ChessBoard,
    pub moves: Vec<(Move, UndoInfo)>,
    pub positions_count: FxHashMap<u64, u8>, // zobrist hash -> times reached (for threefold)
    // the legal moves - or, after make_search_move, just [UNGENERATED_MOVES] or empty.
    pub legal_moves: MoveList,
    pub result: GameResult,
}

impl ChessGame {
    pub fn startpos() -> Self {
        Self::from_board(ChessBoard::startpos())
    }

    pub fn from_fen(fen: &str) -> Result<Self, String> {
        Ok(Self::from_board(ChessBoard::from_fen(fen)?))
    }

    fn from_board(board: ChessBoard) -> Self {
        let mut game = ChessGame {
            legal_moves: legal_moves(&board),
            positions_count: FxHashMap::from_iter([(board.zobrist_hash, 1)]),
            board,
            moves: Vec::new(),
            result: GameResult::InProgress,
        };
        game.result = game.check_result();
        game
    }

    // plays mv if it's legal here, then regenerates the full legal move list.
    pub fn make_move(&mut self, mv: Move) -> Result<GameResult, String> {
        if self.result != GameResult::InProgress {
            return Err("game is over".to_string());
        }
        if !self.legal_moves.contains(&mv) {
            return Err(format!("illegal move: {}", mv.to_uci()));
        }
        self.apply(mv)?;
        self.legal_moves = legal_moves(&self.board);
        self.result = self.check_result();
        Ok(self.result)
    }

    // the search's version: mv is trusted to be legal, and legal_moves only records whether any
    // move exists (enough for check_result) - the search generates its own move lists.
    pub fn make_search_move(&mut self, mv: Move) {
        self.apply(mv).expect("search moves are legal");
        self.legal_moves = legal_move_placeholder(&self.board);
        self.result = self.check_result();
    }

    // takes back the last move. legal_moves is left stale - only the search unmakes, and it
    // generates its own lists.
    pub fn unmake_move(&mut self) {
        let (mv, undo) = self.moves.pop().expect("a move to unmake");
        self.forget_position();
        self.board
            .unmake_move(mv, &undo)
            .expect("unmaking the last move made");
        self.result = GameResult::InProgress;
    }

    // passes the turn (for null move pruning): flips side to move and drops en passant rights.
    // the position isn't counted for repetition.
    pub fn make_null_move(&mut self) {
        debug_assert_eq!(self.result, GameResult::InProgress);
        let board = &mut self.board;
        // only en passant and the hash change - the clocks and castling rights don't.
        let undo = UndoInfo {
            halfmove_clock: 0,
            castling_rights: 0,
            en_passant: board.en_passant,
            captured_type: None,
            zobrist_hash: board.zobrist_hash,
        };
        if let Some(ep) = board.en_passant.take() {
            board.zobrist_hash ^= ZOBRIST_EP[ep.file() as usize];
        }
        board.side_to_move = !board.side_to_move;
        board.zobrist_hash ^= ZOBRIST_SIDE;

        self.legal_moves = legal_move_placeholder(&self.board);
        if self.legal_moves.is_empty() {
            self.result = GameResult::Draw(DrawReason::Stalemate);
        }
        self.moves.push((Move::NULL, undo));
    }

    // legal_moves is left as make_null_move's placeholder - the search never reads it there.
    pub fn unmake_null_move(&mut self) {
        let (mv, undo) = self.moves.pop().expect("a null move to unmake");
        assert_eq!(mv, Move::NULL, "last move wasn't a null move");
        self.board.en_passant = undo.en_passant;
        self.board.side_to_move = !self.board.side_to_move;
        self.board.zobrist_hash = undo.zobrist_hash;
        self.result = GameResult::InProgress;
    }

    // finds the legal move matching a uci string (which doesn't say whether it captures).
    pub fn make_move_from_uci(&mut self, uci: &str) -> Result<GameResult, String> {
        let parsed = Move::from_uci(uci)?;
        let matching = self.legal_moves.iter().copied().find(|mv| {
            mv.from() == parsed.from()
                && mv.to() == parsed.to()
                && mv.promotion_piece() == parsed.promotion_piece()
        });
        match matching {
            Some(mv) => self.make_move(mv),
            None => Err(format!("no legal move matches {uci}")),
        }
    }

    pub fn check_result(&self) -> GameResult {
        if self.legal_moves.is_empty() {
            let to_move = self.board.side_to_move;
            return match (in_check(&self.board, to_move), to_move) {
                (false, _) => GameResult::Draw(DrawReason::Stalemate),
                (true, Color::White) => GameResult::BlackWins(WinReason::Checkmate),
                (true, Color::Black) => GameResult::WhiteWins(WinReason::Checkmate),
            };
        }
        if self.positions_count[&self.board.zobrist_hash] >= 3 {
            GameResult::Draw(DrawReason::ThreefoldRepetition)
        } else if self.board.halfmove_clock >= 100 {
            GameResult::Draw(DrawReason::FiftyMoveRule)
        } else if is_insufficient_material(&self.board) {
            GameResult::Draw(DrawReason::InsufficientMaterial)
        } else {
            GameResult::InProgress
        }
    }

    // has the current position occurred before in this game (or search line).
    pub fn is_repetition(&self) -> bool {
        self.positions_count
            .get(&self.board.zobrist_hash)
            .is_some_and(|&count| count >= 2)
    }

    // the board half of a move: apply it, record it, count the new position.
    fn apply(&mut self, mv: Move) -> Result<(), String> {
        let undo = self.board.make_move(mv)?;
        self.moves.push((mv, undo));
        *self
            .positions_count
            .entry(self.board.zobrist_hash)
            .or_insert(0) += 1;
        Ok(())
    }

    // decrements the current position's repetition count, dropping it at zero.
    fn forget_position(&mut self) {
        let hash = self.board.zobrist_hash;
        if self.positions_count[&hash] == 1 {
            self.positions_count.remove(&hash);
        } else {
            *self.positions_count.get_mut(&hash).unwrap() -= 1;
        }
    }
}

fn legal_move_placeholder(board: &ChessBoard) -> MoveList {
    if has_legal_moves(board) {
        MoveList::from_iter([UNGENERATED_MOVES])
    } else {
        MoveList::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chess::moves::QUIET;
    use crate::chess::square::Square;

    const E6_EP_FEN: &str = "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq e6 0 2";

    fn mv(from: u8, to: u8) -> Move {
        Move::new(Square::new(from), Square::new(to), QUIET)
    }

    #[test]
    fn new_game_state() {
        let game = ChessGame::startpos();
        let board = ChessBoard::startpos();
        assert_eq!(game.legal_moves, legal_moves(&board));
        assert_eq!(
            game.positions_count,
            FxHashMap::from_iter([(board.zobrist_hash, 1)])
        );
        assert_eq!(game.board, board);
        assert!(game.moves.is_empty());
        assert_eq!(game.result, GameResult::InProgress);
    }

    #[test]
    fn results() {
        let cases = [
            (
                "k7/8/8/8/2b5/b2b4/8/K7 w - - 0 1",
                GameResult::Draw(DrawReason::Stalemate),
            ),
            (
                "k5Q1/7R/8/8/8/8/8/K7 b - - 0 1",
                GameResult::WhiteWins(WinReason::Checkmate),
            ),
            (
                "8/3k4/8/8/8/8/6R1/K7 b - - 100 50",
                GameResult::Draw(DrawReason::FiftyMoveRule),
            ),
            (
                "8/8/8/8/6K1/2k5/8/8 w - - 0 1",
                GameResult::Draw(DrawReason::InsufficientMaterial),
            ),
            ("6b1/2K5/3B2k1/8/8/8/8/8 b - - 0 1", GameResult::InProgress), // opposite bishops
        ];
        for (fen, expected) in cases {
            assert_eq!(
                ChessGame::from_fen(fen).unwrap().check_result(),
                expected,
                "{fen}"
            );
        }
    }

    #[test]
    fn threefold_repetition() {
        let mut game = ChessGame::startpos();
        // knights out and back, twice: Nc3 Nc6 Nb1 Nb8, Nc3 Nc6 Nb1 Nb8
        for (from, to) in [(1, 18), (57, 42), (18, 1), (42, 57)].repeat(2) {
            game.make_move(mv(from, to)).unwrap();
        }
        assert_eq!(
            game.result,
            GameResult::Draw(DrawReason::ThreefoldRepetition)
        );
    }

    #[test]
    fn make_move_validates_and_detects_mate() {
        assert!(ChessGame::startpos().make_move(mv(12, 28)).is_ok()); // e4
        assert!(ChessGame::startpos().make_move(mv(12, 36)).is_err()); // e2e5

        let mut game =
            ChessGame::from_fen("rnbqkbnr/pppp1ppp/8/4p3/6P1/5P2/PPPPP2P/RNBQKBNR b KQkq - 0 1")
                .unwrap();
        assert_eq!(
            game.make_move(mv(59, 31)),
            Ok(GameResult::BlackWins(WinReason::Checkmate))
        ); // Qh4#
    }

    #[test]
    fn search_moves_unmake_cleanly() {
        let mut game = ChessGame::startpos();
        let before = game.clone();
        game.make_search_move(mv(12, 28));
        assert!(!game.is_repetition());
        game.unmake_move();
        assert_eq!(game.board, before.board);
        assert_eq!(game.positions_count, before.positions_count);
        assert!(game.moves.is_empty());
    }

    #[test]
    fn uci_moves_resolve_flags() {
        let mut game = ChessGame::from_fen("k7/1P6/8/8/8/8/8/K7 w - - 0 1").unwrap();
        game.make_move_from_uci("b7b8q").unwrap();
        assert_eq!(game.board.queens, 1 << 57);
        assert!(ChessGame::startpos().make_move_from_uci("e2e5").is_err());
    }

    #[test]
    fn null_move_flips_side_and_clears_en_passant() {
        let mut game = ChessGame::from_fen(E6_EP_FEN).unwrap();
        let hash = game.board.zobrist_hash;
        game.make_null_move();
        assert_eq!(game.board.side_to_move, Color::Black);
        assert_eq!(game.board.en_passant, None);
        assert_eq!(game.board.zobrist_hash, hash ^ ZOBRIST_EP[4] ^ ZOBRIST_SIDE);
        let (null, undo) = game.moves.last().unwrap();
        assert_eq!(*null, Move::NULL);
        assert_eq!(undo.en_passant, Some(Square::new(44)));

        let mut game = ChessGame::startpos();
        let hash = game.board.zobrist_hash;
        game.make_null_move();
        assert_eq!(game.board.zobrist_hash, hash ^ ZOBRIST_SIDE);
        assert_eq!(game.board.castling_rights, 0b1111);
    }

    #[test]
    fn unmake_null_move_restores_the_board() {
        let mut game = ChessGame::from_fen(E6_EP_FEN).unwrap();
        let before = game.clone();
        game.make_null_move();
        game.unmake_null_move();
        assert_eq!(game.board, before.board);
        assert_eq!(game.positions_count, before.positions_count);
        assert!(game.moves.is_empty());
    }
}
