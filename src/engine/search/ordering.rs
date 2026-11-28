// move ordering: alpha-beta cuts off sooner the earlier it tries the best move, so moves are
// tried in order of how likely they are to be best.
use crate::chess::board::ChessBoard;
use crate::chess::movegen::MoveList;
use crate::chess::moves::Move;
use crate::engine::search::see::see;
use arrayvec::ArrayVec;

// 2 killer moves (quiet moves that caused a beta cutoff) per ply. 255 slots, not 256 - ply 0
// (the root) has no siblings, so it never stores one.
pub struct KillerTable([[Option<Move>; 2]; 255]);

impl Default for KillerTable {
    fn default() -> Self {
        Self::new()
    }
}

impl KillerTable {
    pub fn new() -> Self {
        Self([[None; 2]; 255])
    }

    // both killers at this ply (primary first). empty for ply 0.
    pub fn get(&self, ply: u8) -> [Option<Move>; 2] {
        if ply == 0 {
            [None, None]
        } else {
            self.0[(ply - 1) as usize]
        }
    }

    // mv becomes the primary killer, the old primary becomes secondary. no-op for ply 0 or if mv
    // is already primary.
    pub fn store(&mut self, ply: u8, mv: Move) {
        if ply == 0 {
            return;
        }
        let slot = &mut self.0[(ply - 1) as usize];
        if slot[0] != Some(mv) {
            slot[1] = slot[0];
            slot[0] = Some(mv);
        }
    }
}

type ScoredMoves = ArrayVec<(Move, i16), 256>;

// highest SEE score first. unstable sort is fine - tied captures have no meaningful order.
fn sort_by_see_descending(captures: &mut ScoredMoves) {
    captures.sort_unstable_by_key(|&(_, score)| -score);
}

// orders moves in place: first_move (tt/incumbent move), then SEE >= 0 captures (best first),
// then killers, then the remaining quiets, then SEE < 0 captures. a first_move/killer that isn't
// legal here is skipped - killers are ply-indexed, so they can carry over from another position.
pub fn reorder_moves(
    board: &ChessBoard,
    moves: &mut MoveList,
    first_move: Option<Move>,
    killers: [Option<Move>; 2],
) {
    let mut ordered = MoveList::new();
    let mut good_captures = ScoredMoves::new();
    let mut bad_captures = ScoredMoves::new();
    let mut quiets = MoveList::new();

    if let Some(mv) = first_move
        && moves.contains(&mv)
    {
        ordered.push(mv);
    }

    for &mv in moves.iter() {
        if Some(mv) == first_move {
            continue;
        } else if mv.is_capture() {
            let score = see(mv, board);
            if score >= 0 {
                good_captures.push((mv, score));
            } else {
                bad_captures.push((mv, score));
            }
        } else if !killers.contains(&Some(mv)) {
            quiets.push(mv);
        }
        // else: a killer - placed in the killer pass below.
    }

    sort_by_see_descending(&mut good_captures);
    sort_by_see_descending(&mut bad_captures);
    ordered.extend(good_captures.iter().map(|&(mv, _)| mv));

    for mv in killers.into_iter().flatten() {
        if moves.contains(&mv) && !ordered.contains(&mv) {
            ordered.push(mv);
        }
    }
    ordered.extend(quiets);
    ordered.extend(bad_captures.iter().map(|&(mv, _)| mv));

    *moves = ordered;
}

// quiescence move list: keeps only SEE >= 0 captures, best first.
pub fn good_captures_only(board: &ChessBoard, moves: &mut MoveList) {
    let mut good_captures = ScoredMoves::new();
    for &mv in moves.iter() {
        if mv.is_capture() {
            let score = see(mv, board);
            if score >= 0 {
                good_captures.push((mv, score));
            }
        }
    }

    sort_by_see_descending(&mut good_captures);
    *moves = good_captures.iter().map(|&(mv, _)| mv).collect();
}
