use Greenseer::engine::params::initialize_params;

fn main() {
    initialize_params();
    Greenseer::uci::run();
}
