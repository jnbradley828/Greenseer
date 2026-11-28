use crate::chess::{KING, KNIGHT, PAWN};
use serde::Deserialize;
use serde_big_array::BigArray;

// search-algorithm constants, tuned via SPRT/node counts - not eval weights (see EvalParams).
#[derive(Deserialize, Debug)]
pub struct SearchParams {
    pub max_qdepth: u8,

    pub move_overhead: u32, // ms reserved off the clock before time-management math

    // time management (driver::allocate_time)
    pub panic_threshold_ms: u32, // below this, skip budgeting and move instantly
    pub single_legal_move_time_ms: u32, // forced move - no thinking needed
    pub time_divisor: u32,       // base move time = time_remaining / time_divisor
    pub inc_fraction_num: u32,   // fraction of increment folded into the base budget
    pub inc_fraction_denom: u32,
    pub max_time_fraction: f32, // ceiling on remaining time a move can use

    // reverse futility pruning: prune when static_eval - margin >= beta. margin = C * depth + B.
    pub rfp_margin_per_depth: i16,
    pub rfp_margin_base: i16,
    pub rfp_max_depth: u8,

    pub nmp_min_depth: u8, // null move pruning: skipping your move still scores >= beta
    pub nmp_reduction: u8,

    pub tt_age_factor: i16, // TT replacement: entry age penalty, in depth units per age step

    // lazy smp: helper threads skip a depth with probability base_skip_rate * depths_since_last_skip.
    pub base_skip_rate: f32,
}

// pawn is the fixed unit of material - not tunable, so it lives outside piece_values.
pub const PAWN_VALUE: i16 = 100;

// piece_type 0-5 = pawn, knight, bishop, rook, queen, king. the king is worth 0 - it's never
// actually captured, so it never counts as material.
pub fn piece_value(ep: &EvalParams, piece_type: u8) -> i16 {
    match piece_type {
        PAWN => PAWN_VALUE,
        KING => 0,
        _ => ep.piece_values[(piece_type - KNIGHT) as usize],
    }
}

// tunable evaluation weights.
#[derive(Deserialize, Debug)]
pub struct EvalParams {
    pub piece_values: [i16; 4], // [n, b, r, q] - pawn is PAWN_VALUE
    pub mg_phase_span: i16,     // non-pawn material span for mg/eg phase blend

    pub early_queen_factor: i16,
    pub open_file_rook: i16,
    pub semiopen_file_rook: i16,
    pub tempo_bonus: i16,
    pub trade_incentive_factor: f32, // scales net/total material ratio: trade down when ahead, keep material when behind
    pub mg_bishop_pair_bonus: i16,
    pub eg_bishop_pair_bonus: i16,
    pub mobility_bonus: [i16; 4], // knight, bishop, rook, queen
    pub mg_doubled_pawn_penalty: i16,
    pub eg_doubled_pawn_penalty: i16,
    pub mg_isolated_pawn_penalty: i16,
    pub eg_isolated_pawn_penalty: i16,
    pub mg_backward_pawn_penalty: i16,
    pub eg_backward_pawn_penalty: i16,
    pub mg_pawn_shield_bonus: [i16; 3], // 1 rank ahead, 2 ranks ahead, weak

    // king safety: king_attack_weight[piece_type] per attacked square in the enemy king zone.
    pub king_attack_weight: [i16; 5], // pawn, knight, bishop, rook, queen
    pub king_attack_linear: f32,      // danger = linear*units + quadratic*units^2
    pub king_attack_quadratic: f32,
    pub max_king_attack_units: i16, // clamp before the curve is applied
    pub king_open_file_mult: f32,   // danger multiplier per open/semi-open file near king
    pub king_semiopen_file_mult: f32,
    pub mg_passed_pawn_bonus: [i16; 5], // ranks 2-6 (rank 7 in mg_pawn_mod)
    pub eg_passed_pawn_bonus: [i16; 5],

    // piece-square tables
    #[serde(with = "BigArray")]
    pub mg_pawn_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub mg_knight_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub mg_bishop_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub mg_rook_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub mg_queen_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub mg_king_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_pawn_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_knight_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_bishop_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_rook_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_queen_mod: [i16; 64],
    #[serde(with = "BigArray")]
    pub eg_king_mod: [i16; 64],
}

// texel.py writes floats at full f64 precision - harmless when baked into f32 consts.
#[cfg(not(feature = "tuning"))]
#[allow(clippy::excessive_precision)]
mod baked_params {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/params_const.rs"));

    pub fn initialize_params() {}
    pub fn sp() -> &'static SearchParams {
        &SEARCH_PARAMS
    }
    pub fn ep() -> &'static EvalParams {
        &EVAL_PARAMS
    }
}

#[cfg(not(feature = "tuning"))]
pub use baked_params::*;

// tuning-only build: params are parsed from the tomls at startup instead of baked in as consts.
// the runtime lookups cost roughly 5% nps, so never ship or benchmark this build.
#[cfg(feature = "tuning")]
mod tuning {
    use super::*;
    use serde::de::DeserializeOwned;
    use std::sync::OnceLock;

    static SEARCH_PARAMS: OnceLock<SearchParams> = OnceLock::new();
    static EVAL_PARAMS: OnceLock<EvalParams> = OnceLock::new();

    const DEFAULT_PARAMS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/engine");

    // fills both params from the tomls. called once by main; the getters also call it if still
    // empty (e.g. under cargo test, where main never runs). `--params_path <absolute dir>` reads
    // both tomls from that folder instead of src/engine/.
    pub fn initialize_params() {
        let args: Vec<String> = std::env::args().collect();
        let params_dir = match args.iter().position(|a| a == "--params_path") {
            Some(i) => {
                let dir = args
                    .get(i + 1)
                    .expect("--params_path needs a path to a folder after it");
                if std::path::Path::new(dir).is_relative() {
                    panic!("--params_path must be absolute.");
                }
                dir.as_str()
            }
            None => DEFAULT_PARAMS_DIR,
        };

        // set() fails if already filled - fine to ignore, since parallel test threads can race here.
        let _ = EVAL_PARAMS.set(load_params(&format!("{params_dir}/eval_heuristics.toml")));
        let _ = SEARCH_PARAMS.set(load_params(&format!("{params_dir}/search_heuristics.toml")));
    }

    pub fn sp() -> &'static SearchParams {
        SEARCH_PARAMS.get().unwrap_or_else(|| {
            initialize_params();
            SEARCH_PARAMS.get().unwrap()
        })
    }

    pub fn ep() -> &'static EvalParams {
        EVAL_PARAMS.get().unwrap_or_else(|| {
            initialize_params();
            EVAL_PARAMS.get().unwrap()
        })
    }

    // each toml key is a [name] block with value/step/min/max - only `value` is a param.
    fn load_params<T: DeserializeOwned>(path: &str) -> T {
        let toml_text = std::fs::read_to_string(path).unwrap();
        let table: toml::Table = toml::from_str(&toml_text).unwrap();
        let values: toml::Table = table
            .into_iter()
            .map(|(name, entry)| (name, entry["value"].clone()))
            .collect();
        values.try_into().unwrap()
    }
}

#[cfg(feature = "tuning")]
pub use tuning::*;
