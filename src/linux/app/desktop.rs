//! Small desktop helpers: notifications, file dialogs, child processes.
use super::*;

/// Hands freed memory back to the system after the window closes, so Fader
/// sits at a few MB in the background again.
pub(super) fn give_back_memory() {
    #[cfg(target_env = "gnu")]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's malloc_trim only releases unused heap pages.
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Runs a program and forgets it (a thread waits so it doesn't linger).
pub(super) fn spawn_quiet(program: &str, args: &[&str]) {
    let child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut c) = child {
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

/// A desktop notification that replaces the previous one, so holding a
/// hotkey shows one popup that updates.
pub(super) fn osd(label: &str, value: &str, level: Option<f32>) {
    let mut args: Vec<String> = vec![
        "-a".into(),
        "Fader".into(),
        "-t".into(),
        "1500".into(),
        "-h".into(),
        "string:x-canonical-private-synchronous:fader".into(),
        "-h".into(),
        "string:x-dunst-stack-tag:fader".into(),
        "-h".into(),
        "boolean:transient:true".into(),
        "-i".into(),
        "audio-volume-high".into(),
    ];
    if let Some(l) = level {
        args.push("-h".into());
        args.push(format!("int:value:{}", percent(l)));
    }
    // After "--", a group named like an option is still just text.
    args.push("--".into());
    args.push(label.into());
    args.push(value.into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    spawn_quiet("notify-send", &refs);
}

pub(super) fn notify(title: &str, body: &str) {
    spawn_quiet(
        "notify-send",
        &["-a", "Fader", "-i", "audio-volume-high", "--", title, body],
    );
}

/// Asks where to export to or what to import, with the desktop's own file
/// dialog (zenity on GNOME, kdialog on KDE). The answer comes back as a message.
pub(super) fn file_dialog(export: bool, send: Post) {
    std::thread::spawn(move || {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let suggested = format!("{home}/fader-settings.toml");
        let tries: Vec<(&str, Vec<String>)> = if export {
            vec![
                (
                    "zenity",
                    vec![
                        "--file-selection".into(),
                        "--save".into(),
                        "--confirm-overwrite".into(),
                        "--title=Export Fader settings".into(),
                        format!("--filename={suggested}"),
                    ],
                ),
                (
                    "kdialog",
                    vec![
                        "--getsavefilename".into(),
                        suggested.clone(),
                        "*.toml".into(),
                    ],
                ),
            ]
        } else {
            vec![
                (
                    "zenity",
                    vec![
                        "--file-selection".into(),
                        "--title=Import Fader settings".into(),
                        "--file-filter=*.toml".into(),
                    ],
                ),
                (
                    "kdialog",
                    vec!["--getopenfilename".into(), home.clone(), "*.toml".into()],
                ),
            ]
        };
        for (program, args) in tries {
            match std::process::Command::new(program).args(&args).output() {
                Ok(out) => {
                    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    send(Msg::File(
                        export,
                        (out.status.success() && !p.is_empty()).then_some(p),
                    ));
                    return;
                }
                Err(_) => continue,
            }
        }
        // No dialog program: use the home folder and say so.
        if export {
            send(Msg::File(true, Some(suggested)));
        } else if std::path::Path::new(&suggested).is_file() {
            send(Msg::File(false, Some(suggested)));
        } else {
            notify(
                "No file dialog",
                "Install zenity or kdialog, or run: fader --import FILE",
            );
        }
    });
}
