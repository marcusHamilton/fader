#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(fader::win::app::run(std::env::args().skip(1).collect()));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Fader runs on Windows. On other systems only the tests build.");
    std::process::exit(1);
}
