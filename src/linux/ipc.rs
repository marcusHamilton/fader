//! The command socket, so `fader do "up Everything"`, `fader open` and
//! friends reach the running Fader. Desktop keyboard shortcuts call these,
//! which is how hotkeys work on Wayland.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc;

/// One request and a way to answer it.
pub struct Request {
    pub line: String,
    pub reply: mpsc::Sender<String>,
}

/// Listens on `path` and hands each request line to `on_request`.
pub fn serve(path: &Path, on_request: impl Fn(Request) + Send + 'static) -> std::io::Result<()> {
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "Fader is already running",
        ));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::thread::Builder::new()
        .name("fader-ipc".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_err() || line.len() > 4096 {
                    continue;
                }
                let (tx, rx) = mpsc::channel();
                on_request(Request {
                    line: line.trim().to_string(),
                    reply: tx,
                });
                let answer = rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap_or_else(|_| "no answer".into());
                let mut w = &stream;
                let _ = writeln!(w, "{answer}");
            }
        })?;
    Ok(())
}

/// Sends one command to the running Fader and returns its answer.
pub fn send(path: &Path, line: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(path)?;
    writeln!(s, "{line}")?;
    let mut answer = String::new();
    BufReader::new(&s).read_line(&mut answer)?;
    Ok(answer.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("fader-ipc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        serve(&path, |r| {
            let _ = r.reply.send(format!("got {}", r.line));
        })
        .unwrap();
        assert_eq!(
            send(&path, "do up Everything").unwrap(),
            "got do up Everything"
        );
        assert!(serve(&path, |_| {}).is_err(), "only one Fader at a time");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
