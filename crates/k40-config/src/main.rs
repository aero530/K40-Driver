#[cfg(all(feature = "gui", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    k40_config::gui::main()
}

#[cfg(not(all(feature = "gui", target_os = "linux")))]
fn main() {
    eprintln!("k40-config needs Linux and the \"gui\" feature");
    std::process::exit(1);
}
