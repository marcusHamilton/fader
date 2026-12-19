#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(fader::win::app::run(std::env::args().skip(1).collect()));
}

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(fader::linux::app::run(std::env::args().skip(1).collect()));
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("Fader runs on Windows and Linux.");
    std::process::exit(1);
}
