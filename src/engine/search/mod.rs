// search: everything that looks ahead. driver runs iterative deepening across threads, negamax is
// the alpha-beta search itself, ordering/see decide which moves to try first, tt is the shared
// transposition table.
pub mod driver;
mod negamax;
mod ordering;
mod see;
pub mod tt;

use crate::chess::moves::Move;
use arrayvec::ArrayVec;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

// a checkmate scores -(MATE_SCORE - ply) for the side that's mated, so faster mates score higher.
pub const MATE_SCORE: i16 = 10000;
// any score beyond this magnitude is a mate score, not a material/positional one.
pub const MATE_THRESHOLD: i16 = 9000;

// bound on line length - matches negamax's depth/ply type (u8), so a pv can't overflow.
pub const MAX_PV_LEN: usize = u8::MAX as usize;
pub type Pv = ArrayVec<Move, MAX_PV_LEN>;

// flags shared between the uci thread and every search thread.
pub struct SearchState {
    pub stop: AtomicBool,
    pub ponder: AtomicBool,
}
impl Default for SearchState {
    fn default() -> Self {
        Self::new()
    }
}
impl SearchState {
    pub fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            ponder: AtomicBool::new(false),
        }
    }
}

// the incrementally-published "best confirmed answer so far" at the root, valid even mid-search.
pub struct RootBest {
    pub best_move: Move,
    pub best_score: i16,
    // deepest iteration that ran to completion - set by iteratively_deepen, not negamax. best_move
    // may come from a deeper, interrupted iteration (negamax publishes root moves as they finish).
    pub completed_depth: u8,
    pub pv: Pv, // may be shorter than the depth searched - early returns truncate it
}
impl RootBest {
    pub fn new(fallback_move: Move) -> Self {
        Self {
            best_move: fallback_move,
            best_score: -i16::MAX,
            completed_depth: 0,
            pv: Pv::new(),
        }
    }
}

// how many nodes a thread counts locally before adding them to the shared total.
const NODE_FLUSH_INTERVAL: u64 = 1024;

// per-thread node counter. batches adds to the shared total so threads don't contend on one atomic
// every node - the shared total lags each thread by < NODE_FLUSH_INTERVAL. flushes the rest on drop.
pub struct NodeCounter<'a> {
    shared: &'a AtomicU64,
    pending: u64,
}
impl<'a> NodeCounter<'a> {
    pub fn new(shared: &'a AtomicU64) -> Self {
        Self { shared, pending: 0 }
    }

    pub fn increment(&mut self) {
        self.pending += 1;
        if self.pending >= NODE_FLUSH_INTERVAL {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        self.shared.fetch_add(self.pending, Ordering::Relaxed);
        self.pending = 0;
    }
}
impl Drop for NodeCounter<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}
