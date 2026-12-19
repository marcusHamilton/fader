#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// A crash in a tray app is otherwise silent, so the reason goes in the log.
fn log_panics(log: fn(String)) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(format!("Fader stopped unexpectedly: {info}"));
        default(info);
    }));
}

#[cfg(windows)]
fn main() {
    log_panics(fader::win::util::log);
    std::process::exit(fader::win::app::run(std::env::args().skip(1).collect()));
}

#[cfg(target_os = "linux")]
fn main() {
    log_panics(fader::linux::util::log);
    std::process::exit(fader::linux::app::run(std::env::args().skip(1).collect()));
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("Fader runs on Windows and Linux.");
    std::process::exit(1);
}
