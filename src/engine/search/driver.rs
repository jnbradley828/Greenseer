// runs a search: time allocation, the hard time limit, lazy smp threads, iterative deepening,
// and uci info/bestmove output.
use crate::chess::game::ChessGame;
use crate::chess::moves::Move;
use crate::engine::eval::evaluate;
use crate::engine::params::sp;
use crate::engine::search::negamax::Searcher;
use crate::engine::search::tt::TT;
use crate::engine::search::{MATE_SCORE, MATE_THRESHOLD, Pv, RootBest, SearchState};
use rand::RngExt;
use rand::rngs::SmallRng;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

// scales the soft time limit. fixed at 1.0 for now.
// TODO: adjust per move based on accuracy-pressure heuristics (tactical density, positional
// tension, eval variance between iterations).
const SEARCH_TIME_MULTIPLIER: f32 = 1.0;

#[derive(Clone, Copy)]
pub struct SearchLimits {
    pub max_depth: u8,
    // checked between iterations: once exceeded, no new iteration starts.
    pub soft_ms: Option<u32>,
    // enforced by a timer thread: interrupts the search mid-iteration.
    pub hard_ms: Option<u32>,
}

// time budget for one move under a wtime/btime clock.
pub struct TimeBudget {
    pub soft_ms: Option<u32>,
    pub hard_ms: u32,
}

pub fn allocate_time(
    time_left_ms: u32,
    increment_ms: u32,
    opponent_time_ms: u32,
    legal_move_count: usize,
) -> TimeBudget {
    let sp = sp();
    let time = time_left_ms.saturating_sub(sp.move_overhead);

    if time <= sp.panic_threshold_ms {
        // nearly flagged - move instantly.
        TimeBudget {
            soft_ms: None,
            hard_ms: 1,
        }
    } else if legal_move_count == 1 {
        // forced move - nothing to think about.
        TimeBudget {
            soft_ms: None,
            hard_ms: sp.single_legal_move_time_ms,
        }
    } else {
        let base =
            (time / sp.time_divisor) + (increment_ms * sp.inc_fraction_num / sp.inc_fraction_denom);
        // spend more when ahead on the clock, less when behind.
        let scaled = ((base as f32) * (time as f32 / opponent_time_ms as f32) + 0.5) as u32;
        TimeBudget {
            soft_ms: Some(scaled),
            hard_ms: (time as f32 * sp.max_time_fraction) as u32,
        }
    }
}

// starts `threads` lazy smp searches sharing the tt, on a background thread so the uci loop keeps
// reading commands (stop, ponderhit). only main's (thread 0) result is played - helpers exist to
// fill the shared tt.
pub fn start_search(
    game: &ChessGame,
    tt: &TT,
    state: Arc<SearchState>,
    threads: usize,
    limits: SearchLimits,
    ponder_enabled: bool,
) {
    let search_finished = Arc::new(AtomicBool::new(false));
    if let Some(hard_ms) = limits.hard_ms {
        spawn_stop_timer(Arc::clone(&state), Arc::clone(&search_finished), hard_ms);
    }
    let start_time = Instant::now();
    let thread_games: Vec<ChessGame> = (0..threads).map(|_| game.clone()).collect();
    let tt = tt.clone(); // shares the same slots

    thread::spawn(move || {
        let nodes = AtomicU64::new(0); // live total across all threads
        let mut main_result: Option<RootBest> = None;

        thread::scope(|s| {
            // handed to thread 0 only - take() leaves None for every helper.
            let mut main_slot = Some(&mut main_result);
            for (thread_id, mut thread_game) in thread_games.into_iter().enumerate() {
                let result_slot = main_slot.take();
                let (state, tt, nodes) = (&*state, &tt, &nodes);
                s.spawn(move || {
                    let best =
                        iteratively_deepen(&mut thread_game, limits, state, tt, nodes, thread_id);
                    if let Some(slot) = result_slot {
                        *slot = Some(best); // helpers' results are dropped here
                    }
                });
            }
        });

        search_finished.store(true, Ordering::Relaxed);
        if let Some(best) = main_result {
            report_result(
                &best,
                nodes.load(Ordering::Relaxed),
                start_time,
                ponder_enabled,
            );
        }
    });
}

// the hard limit: sets stop after hard_ms unless the search already finished. the clock doesn't
// start while pondering - only once ponderhit (or stop) ends it.
fn spawn_stop_timer(state: Arc<SearchState>, search_finished: Arc<AtomicBool>, hard_ms: u32) {
    thread::spawn(move || {
        while state.ponder.load(Ordering::Relaxed) && !state.stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(10));
        }
        // a stop during the ponder (ponder miss) needs no clock.
        if !state.stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(hard_ms as u64));
        }
        if !search_finished.load(Ordering::Relaxed) {
            state.stop.store(true, Ordering::Relaxed);
        }
    });
}

// one thread's iterative deepening: searches depth 1, 2, 3... until stopped or max_depth.
// only main (thread 0) prints info and decides when the search ends - helpers never set stop.
pub fn iteratively_deepen(
    game: &mut ChessGame,
    limits: SearchLimits,
    state: &SearchState,
    tt: &TT,
    nodes: &AtomicU64,
    thread_id: usize,
) -> RootBest {
    let is_main = thread_id == 0;
    if is_main {
        println!("info string start eval {}", evaluate(&game.board));
    }
    let start_time = Instant::now();
    let mut skipper = DepthSkipper::new();
    let mut searcher = Searcher::new(game, tt, state, nodes);

    for depth in 1..=limits.max_depth {
        if state.stop.load(Ordering::Relaxed) {
            break;
        }
        if !is_main && skipper.should_skip() {
            continue;
        }

        searcher.search_root(depth);

        if !state.stop.load(Ordering::Relaxed) {
            searcher.mark_completed(depth);
            if is_main {
                searcher.flush_nodes(); // main's own nodes exact in the report; helpers' lag < 1024 each
                print_info(
                    searcher.root_best(),
                    nodes.load(Ordering::Relaxed),
                    start_time.elapsed().as_millis(),
                );
            }
        }
        if is_main
            && iteration_limit_reached(searcher.root_best(), depth, start_time, limits.soft_ms)
        {
            state.stop.store(true, Ordering::Relaxed);
        }
    }
    // main is done (stopped or reached max_depth) - stop helpers so bestmove isn't held up.
    if is_main {
        state.stop.store(true, Ordering::Relaxed);
    }
    searcher.into_root_best()
}

// should main stop before starting another iteration?
fn iteration_limit_reached(
    best: &RootBest,
    depth: u8,
    start_time: Instant,
    soft_ms: Option<u32>,
) -> bool {
    // a mate proven within the fully-searched depth (not check extension/quiescence) is final -
    // every root move was compared at this depth, so nothing deeper can improve it.
    let mate_proven = best.best_score.abs() > MATE_THRESHOLD
        && MATE_SCORE - best.best_score.abs() <= depth as i16;
    let out_of_time = soft_ms.is_some_and(|soft_ms| {
        start_time.elapsed().as_millis() as f32 >= soft_ms as f32 * SEARCH_TIME_MULTIPLIER
    });
    mate_proven || out_of_time
}

// helper threads skip depths so they drift out of step with main and fill the tt with entries
// main hasn't produced yet. skips follow a renewal process with a linearly increasing hazard:
// P(skip) = base_skip_rate * depths since the last skip, so the gap between skips is bounded.
struct DepthSkipper {
    // unseeded (os entropy), so testing averages over skip patterns. SmallRng::seed_from_u64
    // would make it reproducible, but each thread would repeat one fixed pattern every search.
    rng: SmallRng,
    depths_since_last_skip: u32,
}

impl DepthSkipper {
    fn new() -> Self {
        Self {
            rng: rand::make_rng(),
            depths_since_last_skip: 0,
        }
    }

    fn should_skip(&mut self) -> bool {
        self.depths_since_last_skip += 1;
        let skip_probability = sp().base_skip_rate * self.depths_since_last_skip as f32;
        let roll: f32 = self.rng.random(); // uniform in [0, 1)
        if roll < skip_probability {
            self.depths_since_last_skip = 0;
            true
        } else {
            false
        }
    }
}

// final report once every thread has finished - counters have flushed, so the info line covers
// every node searched, including each thread's interrupted last iteration. then bestmove.
fn report_result(best: &RootBest, total_nodes: u64, start_time: Instant, ponder_enabled: bool) {
    if best.completed_depth > 0 {
        print_info(best, total_nodes, start_time.elapsed().as_millis());
    }
    print_bestmove(best, ponder_enabled);
}

// a uci info line for best's current answer. total_nodes is summed across all threads.
fn print_info(best: &RootBest, total_nodes: u64, elapsed_ms: u128) {
    let elapsed_ms = elapsed_ms.max(1);
    let nps = (total_nodes as u128 * 1000) / elapsed_ms;
    println!(
        "info depth {} score cp {} nodes {total_nodes} nps {nps} time {elapsed_ms} pv {}",
        best.completed_depth,
        best.best_score,
        pv_to_uci(&best.pv, best.best_move)
    );
}

// the chosen move, plus a ponder suggestion (the expected reply) if the GUI allows pondering.
fn print_bestmove(best: &RootBest, ponder_enabled: bool) {
    let uci_move = best.best_move.to_uci();
    if ponder_enabled && let Some(&ponder_move) = best.pv.get(1) {
        println!("bestmove {uci_move} ponder {}", ponder_move.to_uci());
    } else {
        println!("bestmove {uci_move}");
    }
}

// a pv as uci moves, falling back to just the best move if the pv is empty.
fn pv_to_uci(pv: &Pv, best_move: Move) -> String {
    if pv.is_empty() {
        best_move.to_uci()
    } else {
        pv.iter()
            .map(|mv| mv.to_uci())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // a clock comfortably above the panic threshold.
    fn healthy_clock() -> u32 {
        sp().move_overhead + sp().panic_threshold_ms + 60_000
    }

    #[test]
    fn panic_time_moves_instantly() {
        let budget = allocate_time(sp().move_overhead + sp().panic_threshold_ms, 0, 60_000, 20);
        assert_eq!((budget.soft_ms, budget.hard_ms), (None, 1));
    }

    #[test]
    fn forced_move_uses_fixed_time() {
        let budget = allocate_time(healthy_clock(), 0, healthy_clock(), 1);
        assert_eq!(
            (budget.soft_ms, budget.hard_ms),
            (None, sp().single_legal_move_time_ms)
        );
    }

    #[test]
    fn equal_clocks_get_the_base_budget() {
        let sp = sp();
        let (clock, inc) = (healthy_clock(), 1_000);
        let time = clock - sp.move_overhead;
        let base = time / sp.time_divisor + inc * sp.inc_fraction_num / sp.inc_fraction_denom;

        let budget = allocate_time(clock, inc, time, 20);
        assert_eq!(budget.soft_ms, Some(base));
        assert_eq!(budget.hard_ms, (time as f32 * sp.max_time_fraction) as u32);
    }

    #[test]
    fn more_time_than_the_opponent_means_a_bigger_budget() {
        let clock = healthy_clock();
        let ahead = allocate_time(clock, 0, clock / 2, 20).soft_ms.unwrap();
        let level = allocate_time(clock, 0, clock - sp().move_overhead, 20)
            .soft_ms
            .unwrap();
        let behind = allocate_time(clock, 0, clock * 2, 20).soft_ms.unwrap();
        assert!(behind < level && level < ahead);
    }
}
