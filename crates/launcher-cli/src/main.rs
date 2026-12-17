fn main() {
    std::process::exit(launcher_cli::run(&std::env::args().collect::<Vec<_>>()));
}
