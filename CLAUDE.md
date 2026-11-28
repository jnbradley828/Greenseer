# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Greenseer is a UCI-compatible chess engine written in Rust. Everything lives in this one crate: the chess rules (`src/chess/` — board, move generation, make/unmake, game results), search and evaluation (`src/engine/`), and the UCI protocol (`src/uci.rs`). The chess module began as the separate `oxi_chess_lib` repo and was merged in; it has no dependency on the engine, so if the board API feels awkward for the search, change the board API rather than working around it.

If asked what to work on next, check README.md's "Planned Improvements" section first.

The engine runs live on Lichess as `GreenseerEngine`. Every push to `main` triggers `.github/workflows/deploy.yml`, which SSHs into the production VPS, waits for the bot's in-progress game to finish, rebuilds with `cargo build --release`, and restarts it. **Treat `main` as a deploy trigger, not just a branch** — nothing should land there until it's been SPRT-validated.

## Hard rules for Claude in this repo

- **Never commit, and never run or launch an SPRT test.** SPRT runs (`python/benches/fastchess_sprt.py`) are compute-heavy, run for hours, and commandeer multiple CPU cores — a human must kick these off and review results manually, then commit manually. Claude may write/edit the code, explain what the benchmark tool does, or help interpret results a human already produced, but must not execute `python/benches/fastchess_sprt.py` or `git commit`.
- **Never run Texel tuning (`python/tuning/texel.py`).** Runs take hours and overwrite `src/engine/eval_heuristics.toml` in place — a human must launch and review them. Claude may edit the tuning code or help interpret results.
- **Always build/run with `--release` for anything performance-sensitive** (diagnostics, node-count comparisons, manual UCI testing, profiling). Debug builds are not representative — search speed (NPS) and depth reached are core things this engine is tuned around, and a debug build's numbers are meaningless for that purpose. Plain `cargo build`/`cargo check` is fine for compile-error iteration only.

## Common commands

```bash
cargo build --release        # build the engine binary (target/release/Greenseer)
cargo build                  # fast debug build, compile-checking only — not for perf work
cargo check                  # fastest correctness check, no binary
cargo test                   # run tests
cargo build --release --features tuning --bin texel   # Texel eval binary (target/release/texel), needed by python/tuning/texel.py
cargo run --release --example generate_magic_tables   # regenerates src/chess/magic/tables.rs - only if the magic search itself changes
```

`cargo test` includes perft (`src/chess/perft.rs`): exact node counts on standard positions, the correctness check for move generation and make/unmake. Any move-generation change must keep these passing.

There is no dedicated lint config beyond standard `cargo fmt`/`cargo clippy`. `src/engine/eval_heuristics.toml` is rewritten wholesale by `python/tuning/texel.py` on every tuning epoch — don't hand-format it, and expect hand edits to its values to be overwritten by the next tuning run.

Manually driving the engine over UCI (after a release build):
```bash
./target/release/Greenseer
uci
isready
position startpos
go depth 6
```

## Architecture

### Module layout
- `src/main.rs` — entry point: initializes params, calls `uci::run()`
- `src/lib.rs` — the library root (`chess`, `engine`, `uci`); `main.rs` and `src/bin/texel.rs` are thin wrappers around it
- `src/chess/` — chess rules, independent of the engine. Core types: `Square` (0-63, a1 = 0; `.file()`, `.rank()`, `.bb()`, `.offset()`), `Color` (`White`/`Black`; `!color` = opponent, `.sign()` = ±1, `.index()` for per-color tables), `Move` (packed `u16`: 6-bit from, 6-bit to, 4-bit flag; `.from()`, `.to()`, `.flag()`, `.is_capture()`, `.to_uci()`). Piece types are `u8` constants `PAWN`..`KING` = 0-5 (`chess/mod.rs`)
  - `square.rs` — `Square`
  - `bitboard.rs` — `FILE_MASK`/`RANK_MASK`, `squares()` (iterate set bits as `Square`s), `first_square`, `per_square_table!`/`per_color_table!` for compile-time tables
  - `moves.rs` — `Move` and the flag constants (`QUIET`, `CAPTURE`, `CASTLE`, `EN_PASSANT`, `PROMOTION`, `PROMOTION_CAPTURE`)
  - `attacks.rs` — `pawn_attacks`/`knight_attacks`/`king_attacks` (compile-time tables), slider lookups, `square_attacked` (with vacated/occupied overrides for hypothetical positions)
  - `magic/` — magic-bitboard slider lookups; `tables.rs` is generated (`examples/generate_magic_tables.rs`), never hand-edited, and `#[rustfmt::skip]`ped
  - `board.rs` — `ChessBoard` (bitboards, rights, clocks, zobrist hash), FEN parsing/validation, `make_move`/`unmake_move` with `UndoInfo`
  - `movegen.rs` — pseudo-legal generation, static legality check (`is_legal`), `legal_moves`, `has_legal_moves`. **Generation order is fixed and affects search** (it breaks move-ordering ties), so changing it changes node counts
  - `game.rs` — `ChessGame`: board + move stack, repetition counts, cached legal moves, `GameResult`. `make_move` (validated, regenerates legal moves - UCI) vs `make_search_move` (trusted, cheap - search); null moves for NMP
  - `rules.rs` — `in_check`, `is_insufficient_material`
  - `zobrist.rs` — Zobrist keys (static); `perft.rs` — perft correctness tests
- `src/uci.rs` — UCI protocol only: `UciState` holds the game, TT, options and shared search flags; it parses stdin commands (`position`, `go`, `setoption`, `stop`, `ponderhit`, etc.), turns `go` params into `SearchLimits` and hands off to `search::driver::start_search`. UCI options: `Hash`, `Threads`, `Ponder`.
- `src/engine/params.rs` — `EvalParams` / `SearchParams` structs, the `ep()` / `sp()` accessors every tunable value is read through, and `piece_value`. `PAWN_VALUE` (100) is a fixed const, not tunable — all eval terms are in centipawns relative to it.
- `src/engine/eval_heuristics.toml` — **tunable evaluation weights only**: material values, piece-square tables, king-safety/pawn-structure bonuses. Tuned by Texel tuning (`python/tuning/texel.py`).
- `src/engine/search_heuristics.toml` — **tunable search-algorithm constants only** (pruning margins/depths, time-management fractions, TT age factor, Lazy SMP skip rate). Tuned via SPRT/node-count testing, not Texel tuning — kept in a separate file from `eval_heuristics.toml` specifically because the two are tuned by different methods.
- `build.rs` — reads both TOMLs and generates `params_const.rs` in `OUT_DIR`, so a normal build bakes every param in as a `const` (no runtime lookup cost). `rerun-if-changed` on both TOMLs, so editing one triggers a rebuild.
- `src/bin/texel.rs` — tuning-only binary (`required-features = ["tuning"]`): reads FENs on stdin, prints `evaluate` (white-relative cp) per line.
- `src/engine/search/` — everything that looks ahead:
  - `mod.rs` — shared types: `SearchState` (stop/ponder flags), `RootBest`, `NodeCounter`, `Pv`, `MATE_SCORE`/`MATE_THRESHOLD`
  - `driver.rs` — `start_search` (Lazy SMP thread spawning, hard-limit stop timer, final info + `bestmove`), `iteratively_deepen` (per thread), `allocate_time` (time management for `go wtime/btime`), `DepthSkipper` (helper-thread depth skipping)
  - `negamax.rs` — `Searcher` (one thread's search state) and its `negamax` method, split into `probe_tt`, `quiesce`, `try_reverse_futility`, `try_null_move`, `search_child` (PVS)
  - `ordering.rs` — `reorder_moves`, `good_captures_only`, `KillerTable`
  - `see.rs` — static exchange evaluation (`see`, `capture_gains`, `unfold_gains`)
  - `tt.rs` — `TT`, `TTEntry`, `Bound`, packing, replacement policy, mate-score ply adjustment
- `src/engine/eval/` — static evaluation:
  - `mod.rs` — `evaluate`, `relative_evaluate`, `positional_mods`, per-piece terms (`piece_terms`)
  - `pawns.rs` — passed/isolated/backward pawn detection and their masks
  - `king.rs` — king zone, pawn shield, open-file weakness near the king

### Parameters: baked vs. tuning builds (`params.rs`)
- **Default build** (`#[cfg(not(feature = "tuning"))]`): `ep()`/`sp()` return the `build.rs`-generated consts. This is what ships and what SPRT tests.
- **`--features tuning` build**: params are parsed from the TOMLs at startup into `OnceLock`s (~5% NPS cost, so never ship or benchmark this build). `--params_path <absolute dir>` points it at a folder containing `eval_heuristics.toml` + `search_heuristics.toml` instead of `src/engine/` — this is how `texel.py` evaluates perturbed param sets from a temp dir.
- Adding a param means adding the field to the struct in `params.rs` **and** a `[name]` block (`value`/`step`/`min`/`max`) to the matching TOML — `build.rs` emits every TOML key as a struct field, so the two must match exactly.

### Search design (in `search/`)
- **Negamax formulation**: every node's returned score is from the perspective of the side to move *at that node*. A recursive call that makes a real move negates the child score and swaps `(alpha, beta)` to `(-beta, -alpha)`; a call that doesn't change the side to move (check-extension or quiescence dispatch) does neither.
- **`RootBest`** is the incrementally-published "best confirmed answer so far" at the root (ply 0) — updated as each root move completes at each depth, so a `stop` mid-depth still returns a valid move rather than nothing. `completed_depth` is the deepest iteration that ran to completion (set by `iteratively_deepen`, not `negamax`).
- **`SearchResult.completed`** means the subtree wasn't cut short by a stop signal. When `false`, the score is a meaningless sentinel — callers must propagate the incompletion, never treat it as a real result. `negamax` doesn't return a move: the root's best goes to `RootBest`.
- **Node kinds** (`NodeKind`): `Normal`, `CheckExtension`, `Quiescence`. Only `Normal` nodes run RFP/NMP and store to the TT.
- **Lazy SMP**: `Threads` N runs N `iteratively_deepen` searches sharing the TT. Only main (thread 0) plays its move, prints `info`, and sets `stop`; helpers only fill the TT, and skip depths via `DepthSkipper` (a renewal process with a linearly increasing hazard, `base_skip_rate`).
- **Node counting**: each thread's `NodeCounter` batches adds into a shared `AtomicU64` every 1024 nodes and flushes on drop, so the final `info` line (printed after all threads finish) counts every node.
- **Quiescence search** extends leaf nodes through capture sequences (bounded by `max_qdepth`), searching only SEE ≥ 0 captures (`good_captures_only`); check-extension searches one ply deeper on check instead of dropping to quiescence.
- **Move ordering** (`reorder_moves`): TT move, then SEE ≥ 0 captures (sorted by SEE), then killers, then quiets, then SEE < 0 captures last.
- **Pruning/reduction implemented**: reverse futility pruning (RFP), null move pruning (NMP), transposition table cutoffs, killer-move heuristic, principal variation search (PVS — null-window probe on non-first moves, full-window re-search only on fail-high), SEE pruning in qsearch. Not yet implemented: LMR, LMP, futility pruning, aspiration windows, history heuristic. Constants for the pruning margins/depths live in `search_heuristics.toml`.
- **TT slots** are two atomics: `key_xor_data` (zobrist key XOR packed data) and `data`. The XOR rejects torn reads between threads as misses (lockless hashing); the full key (not a truncated tag) avoids false-positive hits.

### Evaluation design (in `eval/` / `eval_heuristics.toml`)
- Material + piece-square tables, blended between middlegame and endgame weights via a phase value derived from remaining non-pawn material (`mg_phase_span`). Tables are written from white's side; black reads them at `sq.flipped()` (rank mirrored, file kept). Before 2026-11-27 black used a 180° rotation (files mirrored too) - the current tables were Texel-tuned under that bug, so a re-tune is due.
- Additional terms: king safety (attack-unit scoring against the king zone, pawn shield, open/semi-open file danger), pawn structure (passed/isolated/backward/doubled), mobility, bishop pair, rook on open/semi-open file, tempo.
- `relative_evaluate` returns the score from the side-to-move's perspective (what `negamax` needs); `evaluate` is the underlying absolute (white-positive) score.

### Benchmarking / SPRT (`python/benches/fastchess_sprt.py`)
Strength is measured with [fastchess](https://github.com/Disservin/fastchess), running the current `dev` build against a fresh clone+build of `main` under SPRT (elo0=0, elo1=10, alpha=0.05, beta=0.05) until statistical significance is reached, not a fixed game count.

- `python/benches/fastchess_sprt.py` is the single interactive entry point — it replaced the earlier family of `.zsh` scripts (there are no `.zsh` benchmark scripts left in this repo). It builds both binaries, then prompts for each tournament's SPRT bounds, opening suite (from `python/benches/test_suites/` — e.g. `UHO_Lichess_4852_v1.epd`, `endgames.epd`, `EigenmannEndgames.epd`, `8moves_v3.pgn`), concurrency, time control (or a fixed max depth instead), and max rounds. Multiple tournaments can be queued to run back-to-back in one invocation.
- **Quick, low-time-control runs are sanity checks only, not a merge decision** — same principle as before, it's just a prompted time control now rather than a separate `_quick` script. Only a run taken to full SPRT completion at a meaningful time control determines whether a change is validated for `main`.
- While a tournament runs, a live terminal dashboard (Rich `Live`) shows SPRT progress (Elo estimate, LOS, draw/pairs ratio, games/points, Ptnml, LLR vs bounds) alongside engine performance (avg NPS/depth/nodes/time for `dev` vs `main`) — the latter parsed live from the match PGN as fastchess writes it, no separate post-hoc analysis step.
- While running: `'s'` + Enter stops and skips to the next queued tournament, `'p'` + Enter pauses (sends SIGINT, then lets you skip or queue a resume from the saved config), `'r'` + Enter resumes a paused tournament.
- A previous run can be resumed from its saved `python/benches/tournament_configs/<timestamp>.json`.
- Outputs land under `python/benches/`: `results/<timestamp>.txt` (final dashboard snapshot), plus `tournament_logs/`, `tournament_pgns/`, `tournament_stderrs/`, `tournament_stdouts/`, and `tournament_configs/`.

### Texel tuning (`python/tuning/`)
- `texel.py` tunes `eval_heuristics.toml` against Stockfish evals from a random shard of the Lichess `chess-position-evaluations` HuggingFace dataset (deepest eval per FEN, mate scores dropped). Positions are filtered to quiet ones: not in check, no legal captures, no chess960 castling rights. Sample size is `DESIRED_SAMPLE_SIZE`.
- Loss is MSE between `sigmoid(cp * K)` of the Stockfish label and of the engine eval (`K = 1/400`).
- Optimizer is coordinate descent: each epoch perturbs every flattened param by ±1 (±0.01 for floats, `helper.STEP_SIZES`), keeps any improvement, and writes the TOML back to `src/engine/` after each epoch. Runs until an epoch changes nothing. The TOML's per-param `step`/`min`/`max` fields are loaded by `helper.flatten_params` but not currently used by the optimizer — bounds are not enforced.
- Evaluation goes through `target/release/texel` (must be built with `--features tuning` first), fed via `--params_path` to a temp dir per perturbation.
- `helper.py` handles TOML ↔ flat numpy array conversion.
- Each run draws a fresh random shard, so a resumed/restarted run tunes on different positions.

### Python tooling
`python/` is a uv project (`pyproject.toml` / `uv.lock`; deps: click, numpy, polars, python-chess, questionary, rich, tomli-w) shared by `benches/` and `tuning/`.

**Again: this SPRT tool is for a human to run, not Claude** — it holds CPU cores for hours and its result determines whether code merges to `main`.
