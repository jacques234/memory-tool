fn main() {
    if let Err(error) = memory_tool::cli::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
