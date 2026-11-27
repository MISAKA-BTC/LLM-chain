#[path = "../src/qf1_cli/mod.rs"]
mod qf1_cli;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    qf1_cli::run()
}
