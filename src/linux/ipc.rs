//! The command socket, so `fader do "up Everything"`, `fader open` and
//! friends reach the running Fader. Desktop keyboard shortcuts call these,
//! which is how hotkeys work on Wayland.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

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
    // Only you can talk to your Fader. The folder is private already, so the
    // moment before this applies doesn't matter.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new()
        .name("fader-ipc".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                // A client that never finishes its line can't hold up the others.
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let mut reader = BufReader::new((&stream).take(MAX_LINE));
                if reader.read_line(&mut line).is_err() || !line.ends_with('\n') {
                    continue;
                }
                let (tx, rx) = mpsc::channel();
                on_request(Request {
                    line: line.trim().to_string(),
                    reply: tx,
                });
                let answer = rx
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| "no answer".into());
                let mut w = &stream;
                let _ = writeln!(w, "{answer}");
            }
        })?;
    Ok(())
}

/// The longest command line accepted.
const MAX_LINE: u64 = 4096;
/// How long a command waits for the running copy's answer. The copy gives
/// itself 5 s to answer, so this is a little longer.
const ANSWER_WAIT: Duration = Duration::from_secs(6);

/// Sends one command to the running Fader and returns its answer.
pub fn send(path: &Path, line: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(path)?;
    // A copy that's stuck must not hang the command line or a new start.
    s.set_read_timeout(Some(ANSWER_WAIT))?;
    s.set_write_timeout(Some(ANSWER_WAIT))?;
    writeln!(s, "{line}")?;
    let mut answer = String::new();
    BufReader::new(&s).read_line(&mut answer)?;
    Ok(answer.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_reach_the_running_fader_and_only_it() {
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
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "only the owner can use the socket");
        // A client that never ends its line doesn't block the next one.
        let _stuck = UnixStream::connect(&path).unwrap();
        assert_eq!(send(&path, "ping").unwrap(), "got ping");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
