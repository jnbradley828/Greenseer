// uci protocol: reads commands from stdin, keeps the game/options state, and hands searches off
// to the driver. every search runs on its own thread, so commands like stop keep being read.
use crate::chess::Color;
use crate::chess::game::{ChessGame, GameResult};
use crate::engine::search::SearchState;
use crate::engine::search::driver::{SearchLimits, allocate_time, start_search};
use crate::engine::search::tt::TT;
use std::io::{self, BufRead};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub fn run() {
    let mut uci = UciState::new();
    for line in io::stdin().lock().lines() {
        uci.handle_command(&line.unwrap());
    }
}

// everything that persists between commands.
struct UciState {
    game: ChessGame,
    search: Arc<SearchState>, // stop/ponder flags shared with the running search
    tt: TT,
    threads: usize,
    ponder_enabled: bool,
}

impl UciState {
    fn new() -> Self {
        Self {
            game: ChessGame::startpos(),
            search: Arc::new(SearchState::new()),
            tt: TT::new(128),
            threads: 1,
            ponder_enabled: true,
        }
    }

    fn handle_command(&mut self, line: &str) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(&command) = parts.first() else {
            return;
        };
        match command {
            "uci" => print_id_and_options(),
            "setoption" => self.set_option(&parts),
            "isready" => println!("readyok"),
            "ucinewgame" => {
                self.game = ChessGame::startpos();
                self.tt.clear();
            }
            "position" => self.set_position(&parts),
            "go" => self.go(&parts),
            "quit" => std::process::exit(0),
            "stop" => self.search.stop.store(true, Ordering::Relaxed),
            "ponderhit" => self.search.ponder.store(false, Ordering::Relaxed),
            _ => {}
        }
    }

    // setoption name <name> value <value>
    fn set_option(&mut self, parts: &[&str]) {
        let (Some(&"name"), Some(&name), Some(&"value"), Some(&value)) =
            (parts.get(1), parts.get(2), parts.get(3), parts.get(4))
        else {
            return;
        };
        match name {
            "Hash" => {
                if let Ok(size_mb) = value.parse::<usize>() {
                    self.tt = TT::new(size_mb);
                }
            }
            "Threads" => {
                if let Ok(n) = value.parse::<usize>() {
                    self.threads = n.max(1);
                }
            }
            "Ponder" => self.ponder_enabled = value == "true",
            _ => {}
        }
    }

    // position startpos [moves ...] | position fen <6 fields> [moves ...]
    fn set_position(&mut self, parts: &[&str]) {
        let game = match parts.get(1) {
            Some(&"startpos") => ChessGame::startpos(),
            Some(&"fen") => {
                // the fen is parts[2..8] (6 fields), clipped if the command is shorter
                let fen = parts[2..parts.len().min(8)].join(" ");
                match ChessGame::from_fen(&fen) {
                    Ok(game) => game,
                    Err(_) => {
                        println!("info string invalid fen: {fen}");
                        return;
                    }
                }
            }
            _ => return,
        };
        self.game = game;

        if let Some(moves_start) = parts.iter().position(|&p| p == "moves") {
            for uci_move in &parts[moves_start + 1..] {
                let _ = self.game.make_move_from_uci(uci_move);
            }
        }
    }

    fn go(&mut self, parts: &[&str]) {
        if self.game.result != GameResult::InProgress {
            println!("bestmove 0000");
            return;
        }
        self.search.stop.store(false, Ordering::Relaxed);
        self.search
            .ponder
            .store(parts.contains(&"ponder"), Ordering::Relaxed);

        let Some(limits) = self.search_limits(parts) else {
            println!("bestmove 0000");
            return;
        };
        start_search(
            &self.game,
            &self.tt,
            Arc::clone(&self.search),
            self.threads,
            limits,
            self.ponder_enabled,
        );
    }

    // movetime, then depth (without clock params), then the clock. None if none of them apply.
    fn search_limits(&self, parts: &[&str]) -> Option<SearchLimits> {
        let param = |name| parse_go_param::<u32>(parts, name);
        let depth = parse_go_param::<u8>(parts, "depth");
        let (wtime, btime, winc, binc) =
            (param("wtime"), param("btime"), param("winc"), param("binc"));

        if let Some(movetime) = param("movetime") {
            return Some(SearchLimits {
                max_depth: u8::MAX,
                soft_ms: None,
                hard_ms: Some(movetime),
            });
        }
        if let Some(depth) = depth
            && (wtime, btime, winc, binc) == (None, None, None, None)
        {
            return Some(SearchLimits {
                max_depth: depth,
                soft_ms: None,
                hard_ms: None,
            });
        }
        let (Some(wtime), Some(btime)) = (wtime, btime) else {
            return None;
        };
        let (own_time, own_inc, opponent_time) = match self.game.board.side_to_move {
            Color::White => (wtime, winc.unwrap_or(0), btime),
            Color::Black => (btime, binc.unwrap_or(0), wtime),
        };
        let budget = allocate_time(
            own_time,
            own_inc,
            opponent_time,
            self.game.legal_moves.len(),
        );
        Some(SearchLimits {
            max_depth: u8::MAX,
            soft_ms: budget.soft_ms,
            hard_ms: Some(budget.hard_ms),
        })
    }
}

fn print_id_and_options() {
    println!("id name Greenseer 0.1");
    println!("id author Joshua Bradley");
    println!("option name Hash type spin default 128 min 1 max 65536");
    println!("option name Threads type spin default 1 min 1 max 1024");
    println!("option name Ponder type check default true");
    println!("uciok");
}

// looks up a "<name> <value>" pair anywhere in a "go" command's parts and parses the value.
fn parse_go_param<T: std::str::FromStr>(parts: &[&str], name: &str) -> Option<T> {
    parts
        .iter()
        .position(|&p| p == name)
        .and_then(|i| parts.get(i + 1))
        .and_then(|value| value.parse::<T>().ok())
}
