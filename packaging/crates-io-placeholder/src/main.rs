// Purpose: Explain how to install Jcode when the placeholder crate is run.
// Invariants: Print instructions on stderr and exit with failure without launching an installer.
// Outbound module/file tree:
// packaging/crates-io-placeholder/src/main.rs
// └── external: std [runtime]
fn main() {
    eprintln!("This crates.io package is a placeholder for jcode.");
    eprintln!();
    eprintln!("Install the real jcode with:");
    eprintln!("  macOS/Linux: curl -fsSL https://jcode.sh/install | bash");
    eprintln!("  Windows:     irm https://jcode.sh/install.ps1 | iex");
    eprintln!("  Homebrew:    brew install jcode");
    eprintln!();
    eprintln!("Docs: https://jcode.sh/docs");
    std::process::exit(1);
}
