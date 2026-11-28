// alpha-beta search in negamax form: every score is from the perspective of the side to move at
// that node. a call that makes a real move negates the child's score and swaps (alpha, beta) to
// (-beta, -alpha); a call that stays on the same node (check extension, quiescence) does neither.
use crate::chess::game::{ChessGame, GameResult};
use crate::chess::movegen::{MoveList, legal_moves};
use crate::chess::moves::Move;
use crate::chess::rules;
use crate::engine::eval::relative_evaluate;
use crate::engine::params::sp;
use crate::engine::search::ordering::{KillerTable, good_captures_only, reorder_moves};
use crate::engine::search::tt::{Bound, TT, TTEntry, score_from_tt, score_to_tt};
use crate::engine::search::{MATE_SCORE, MATE_THRESHOLD, NodeCounter, Pv, RootBest, SearchState};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Normal,
    // depth ran out while in check: search every legal move one ply more instead of quiescing.
    CheckExtension,
    // past the horizon: only SEE >= 0 captures, to settle the position before evaluating it.
    Quiescence,
}

// the move itself isn't returned - the root's best goes to root_best, and tt stores use the
// node's own local best.
pub struct SearchResult {
    pub score: i16,
    // false means a stop signal cut this subtree short - score is a meaningless sentinel, and
    // callers must propagate the incompletion rather than use it.
    pub completed: bool,
}
impl SearchResult {
    fn complete(score: i16) -> Self {
        Self {
            score,
            completed: true,
        }
    }

    fn aborted() -> Self {
        Self {
            score: 0,
            completed: false,
        }
    }
}

enum TTProbe {
    Cutoff(SearchResult),
    // no usable cutoff - but the stored best move (if any) is still worth trying first.
    Continue { tt_move: Option<Move> },
}

// one thread's search: the shared tt and stop flags, plus this thread's own killers, node counter
// and root result.
pub struct Searcher<'a> {
    game: &'a mut ChessGame,
    tt: &'a TT,
    state: &'a SearchState,
    nodes: NodeCounter<'a>,
    killers: KillerTable, // accumulates across iterations, never reset mid-search
    age: u8,
    root_best: RootBest,
}

impl<'a> Searcher<'a> {
    pub fn new(
        game: &'a mut ChessGame,
        tt: &'a TT,
        state: &'a SearchState,
        nodes: &'a AtomicU64,
    ) -> Self {
        let age = (game.moves.len() / 2) as u8;
        let fallback_move = game.legal_moves[0]; // returned if stop hits before any move completes
        Self {
            game,
            tt,
            state,
            nodes: NodeCounter::new(nodes),
            killers: KillerTable::new(),
            age,
            root_best: RootBest::new(fallback_move),
        }
    }

    pub fn root_best(&self) -> &RootBest {
        &self.root_best
    }

    pub fn mark_completed(&mut self, depth: u8) {
        self.root_best.completed_depth = depth;
    }

    pub fn flush_nodes(&mut self) {
        self.nodes.flush();
    }

    // ends the search - dropping the node counter flushes its remainder to the shared total.
    pub fn into_root_best(self) -> RootBest {
        self.root_best
    }

    // one iteration of iterative deepening, publishing into root_best as root moves finish.
    pub fn search_root(&mut self, depth: u8) {
        let mut pv = Pv::new();
        self.negamax(
            depth,
            -i16::MAX,
            i16::MAX,
            0,
            NodeKind::Normal,
            sp().max_qdepth,
            true,
            &mut pv,
        );
    }

    // qdepth: plies of quiescence left. allow_null: false right after a null move (no two in a row).
    // pv: filled with this node's best line.
    #[allow(clippy::too_many_arguments)]
    pub fn negamax(
        &mut self,
        depth: u8,
        alpha: i16,
        beta: i16,
        ply: u8,
        kind: NodeKind,
        qdepth: u8,
        allow_null: bool,
        pv: &mut Pv,
    ) -> SearchResult {
        self.nodes.increment();
        if self.game.result != GameResult::InProgress {
            return if matches!(self.game.result, GameResult::Draw(_)) {
                SearchResult::complete(0)
            } else {
                // checkmate: bad for the side to move, discounted by ply to prefer faster mates.
                SearchResult::complete(ply as i16 - MATE_SCORE)
            };
        }

        let tt_move = match self.probe_tt(depth, alpha, beta, ply) {
            TTProbe::Cutoff(result) => return result,
            TTProbe::Continue { tt_move } => tt_move,
        };

        if depth == 0 {
            return if rules::in_check(&self.game.board, self.game.board.side_to_move) {
                // same node conceptually - forward pv itself, not a child buffer.
                self.negamax(
                    1,
                    alpha,
                    beta,
                    ply,
                    NodeKind::CheckExtension,
                    qdepth,
                    allow_null,
                    pv,
                )
            } else {
                self.quiesce(alpha, beta, ply, qdepth, allow_null, pv)
            };
        }

        let mut moves: MoveList = if kind == NodeKind::Normal {
            // computed once - every depth is eligible for RFP, NMP or both, and both need it.
            let in_check = rules::in_check(&self.game.board, self.game.board.side_to_move);
            if let Some(result) = self.try_reverse_futility(depth, beta, in_check) {
                return result;
            }
            if allow_null
                && let Some(result) = self.try_null_move(depth, beta, ply, qdepth, in_check)
            {
                return result;
            }

            let mut moves = legal_moves(&self.game.board);
            // root: the incumbent best move goes first, re-evaluated each iteration - the tt can't
            // be trusted for this (repetition skips, slot overwrites).
            let first_move = if ply == 0 {
                Some(self.root_best.best_move)
            } else {
                tt_move
            };
            reorder_moves(
                &self.game.board,
                &mut moves,
                first_move,
                self.killers.get(ply),
            );
            moves
        } else {
            legal_moves(&self.game.board)
        };

        let alpha_orig = alpha;
        let mut alpha = alpha;
        let mut best_eval = -i16::MAX;
        let mut best_move = moves[0];
        let mut cutoff = false;

        if kind == NodeKind::Quiescence {
            good_captures_only(&self.game.board, &mut moves);
        }

        for (i, mv) in moves.into_iter().enumerate() {
            if self.state.stop.load(Ordering::Relaxed) {
                return SearchResult::aborted();
            }

            // scratch buffer - only spliced into our pv below if mv becomes the new best.
            let mut child_pv = Pv::new();
            self.game.make_search_move(mv);
            let full_window = i == 0 || kind == NodeKind::Quiescence;
            let child =
                self.search_child(full_window, depth, alpha, beta, ply, qdepth, &mut child_pv);
            self.game.unmake_move();
            if !child.completed {
                return SearchResult::aborted();
            }

            let eval = -child.score;
            if eval > best_eval {
                best_eval = eval;
                best_move = mv;
                pv.clear();
                pv.push(mv);
                pv.extend(child_pv.iter().copied());
            }
            // root: publish after every move, not just new bests - either mv is the incumbent
            // getting its re-evaluation at this depth, or the local best now beats it outright.
            if ply == 0 && (mv == self.root_best.best_move || best_eval > self.root_best.best_score)
            {
                self.root_best.best_move = best_move;
                self.root_best.best_score = best_eval;
                self.root_best.pv = pv.clone();
            }
            alpha = alpha.max(best_eval);
            if alpha >= beta {
                cutoff = true;
                // killers are quiet moves - captures are already ordered early by SEE.
                if !mv.is_capture() {
                    self.killers.store(ply, mv);
                }
                break;
            }
        }

        if kind == NodeKind::Normal {
            let bound = if cutoff {
                Bound::Lower
            } else if best_eval <= alpha_orig {
                Bound::Upper
            } else {
                Bound::Exact
            };
            self.tt.store(
                self.game.board.zobrist_hash,
                TTEntry {
                    score: score_to_tt(best_eval, ply),
                    depth,
                    bound,
                    best_move,
                    age: self.age,
                },
            );
        }

        SearchResult::complete(best_eval)
    }

    // a stored entry deep enough to settle this node returns a cutoff. skipped on a repeated
    // position, so the search sees the repetition instead of a stored score (avoids drifting into
    // threefold repetition from won positions).
    fn probe_tt(&mut self, depth: u8, alpha: i16, beta: i16, ply: u8) -> TTProbe {
        if self.game.is_repetition() {
            return TTProbe::Continue { tt_move: None };
        }
        let zobrist_key = self.game.board.zobrist_hash;
        let Some(entry) = self.tt.probe(zobrist_key) else {
            return TTProbe::Continue { tt_move: None };
        };

        if entry.depth >= depth {
            let score = score_from_tt(entry.score, ply);
            let cutoff = match entry.bound {
                Bound::Exact => true,
                Bound::Lower => score >= beta,
                Bound::Upper => score <= alpha,
            };
            if cutoff {
                // root: a cutoff skips the move loop, so publish here or root_best never hears of it.
                if ply == 0 {
                    self.root_best.best_move = entry.best_move;
                    self.root_best.best_score = score;
                    // the stored line one ply deeper can be stale - only trust the move itself.
                    self.root_best.pv.clear();
                    self.root_best.pv.push(entry.best_move);
                }
                return TTProbe::Cutoff(SearchResult::complete(score));
            }
        }
        TTProbe::Continue {
            tt_move: Some(entry.best_move),
        }
    }

    // depth 0, not in check: settle captures before trusting the static eval. stand pat is a floor
    // - the side to move can always decline to capture.
    fn quiesce(
        &mut self,
        alpha: i16,
        beta: i16,
        ply: u8,
        qdepth: u8,
        allow_null: bool,
        pv: &mut Pv,
    ) -> SearchResult {
        let stand_pat = relative_evaluate(&self.game.board);
        if stand_pat >= beta || qdepth == 0 {
            return SearchResult::complete(stand_pat);
        }
        // no move made - same node conceptually, so forward pv itself.
        let captures = self.negamax(
            1,
            alpha,
            beta,
            ply,
            NodeKind::Quiescence,
            qdepth - 1,
            allow_null,
            pv,
        );
        if captures.score > stand_pat {
            captures
        } else {
            SearchResult {
                score: stand_pat,
                completed: captures.completed,
            }
        }
    }

    // static eval beats beta by a depth-scaled margin -> assume a real search would too. low
    // depths, non-mate beta, not in check. not stored in the tt - it's only a static eval.
    fn try_reverse_futility(&self, depth: u8, beta: i16, in_check: bool) -> Option<SearchResult> {
        let sp = sp();
        if depth > sp.rfp_max_depth || beta <= -MATE_THRESHOLD || in_check {
            return None;
        }
        let static_eval = relative_evaluate(&self.game.board);
        let margin = sp.rfp_margin_base + (depth as i16 * sp.rfp_margin_per_depth);
        (static_eval - margin >= beta).then(|| SearchResult::complete(static_eval))
    }

    // passing the turn still scores >= beta at reduced depth -> a real move would too, prune.
    // high depths, non-mate beta, not in check, and not without pieces (zugzwang makes passing
    // better than any real move, which breaks the assumption).
    fn try_null_move(
        &mut self,
        depth: u8,
        beta: i16,
        ply: u8,
        qdepth: u8,
        in_check: bool,
    ) -> Option<SearchResult> {
        let sp = sp();
        if depth < sp.nmp_min_depth
            || beta >= MATE_THRESHOLD
            || !self
                .game
                .board
                .has_non_pawn_material(self.game.board.side_to_move)
            || in_check
        {
            return None;
        }

        self.game.make_null_move();
        if self.game.result != GameResult::InProgress {
            self.game.unmake_null_move();
            return None;
        }
        // not a real move in our line - scratch pv, discarded.
        let mut null_pv = Pv::new();
        let result = self.negamax(
            depth - 1 - sp.nmp_reduction,
            -beta,
            -beta + 1,
            ply + 1,
            NodeKind::Normal,
            qdepth,
            false,
            &mut null_pv,
        );
        self.game.unmake_null_move();

        if !result.completed {
            Some(SearchResult::aborted())
        } else if -result.score >= beta {
            Some(SearchResult::complete(-result.score))
        } else {
            None
        }
    }

    // principal variation search: the first move (and every quiescence move) gets the full
    // window. later moves get a cheap null-window probe that only asks "does this beat alpha?",
    // and are re-searched with the full window only if it does.
    #[allow(clippy::too_many_arguments)]
    fn search_child(
        &mut self,
        full_window: bool,
        depth: u8,
        alpha: i16,
        beta: i16,
        ply: u8,
        qdepth: u8,
        child_pv: &mut Pv,
    ) -> SearchResult {
        if !full_window {
            let probe = self.negamax(
                depth - 1,
                -alpha - 1,
                -alpha,
                ply + 1,
                NodeKind::Normal,
                qdepth,
                true,
                child_pv,
            );
            if -probe.score <= alpha {
                return probe;
            }
            child_pv.clear();
        }
        self.negamax(
            depth - 1,
            -beta,
            -alpha,
            ply + 1,
            NodeKind::Normal,
            qdepth,
            true,
            child_pv,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // the move a depth-1 search picks, from a fresh table.
    fn best_move_at_depth_1(fen: &str) -> String {
        let mut game = ChessGame::from_fen(fen).unwrap();
        let tt = TT::new(128);
        let state = SearchState::new();
        let nodes = AtomicU64::new(0);
        let mut searcher = Searcher::new(&mut game, &tt, &state, &nodes);
        let mut pv = Pv::new();
        searcher.negamax(
            1,
            -i16::MAX,
            i16::MAX,
            0,
            NodeKind::Normal,
            sp().max_qdepth,
            true,
            &mut pv,
        );
        searcher.root_best().best_move.to_uci()
    }

    #[test]
    fn test_best_move() {
        // white promotes pawn to queen
        assert_eq!(
            best_move_at_depth_1("k7/7P/8/8/8/8/8/K7 w - - 0 1"),
            "h7h8q"
        );
        // white Qb7# or Qa7# (mate in 1): Ka6, Qb6 vs Ka8
        let mate = best_move_at_depth_1("k7/8/KQ6/8/8/8/8/8 w - - 0 1");
        assert!(mate == "b6b7" || mate == "b6a7");
        // white Rxd5: captures undefended black queen
        assert_eq!(
            best_move_at_depth_1("k7/8/8/3q4/8/8/8/K2R4 w - - 0 1"),
            "d1d5"
        );
        // black Rxd1: captures undefended white rook
        assert_eq!(
            best_move_at_depth_1("k2r4/8/8/8/8/8/8/K2R4 b - - 0 1"),
            "d8d1"
        );
    }
}
