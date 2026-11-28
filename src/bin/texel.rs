// tuning-only: reads FENs (without move counters) on stdin, prints each one's static eval in
// white-relative centipawns. driven by python/tuning/texel.py.
use Greenseer::chess::board::ChessBoard;
use Greenseer::engine::{eval::evaluate, params::initialize_params};
use std::io::{self, BufRead, Write};

fn main() {
    initialize_params();
    let mut out = io::BufWriter::new(io::stdout().lock());

    for line in io::stdin().lock().lines() {
        let fen = format!("{} 0 1", line.unwrap());
        let board = ChessBoard::from_fen(&fen).unwrap_or_else(|e| panic!("{e}: {fen}"));
        writeln!(out, "{}", evaluate(&board)).unwrap();
    }
}
