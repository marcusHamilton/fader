# AGENTS.md

How to work on Fader, for people and AI coding agents. Read it before you
change anything. When a rule here and a habit of yours disagree, the rule wins.

## What Fader is

A tray app that sets per-app volume in groups, with global hotkeys, dual
output and split output, for Windows and Linux. No virtual audio driver, no
background CPU to speak of, one small binary. Every feature is judged against
that: if it needs a driver, a service, a web view or a runtime, it doesn't
belong here.

## Layout

```
src/core/        platform-free logic, all of it tested
  config/        the settings file: its types, parse and check fader.toml
  edit/          changes made in the window, and writing the file back
  hotkey.rs      key names, combos, Windows key codes, X11 keysyms
  hotkey_fallback.rs  hotkey presses heard as keys, for games that turn
                 hotkeys off; each press counts once
  mixer.rs       which app belongs to which group; level steps
  levels.rs      each group's last level, kept through a restart in levels.toml
  drift.rs       the dual-output ring buffer and its clock correction
  devices.rs     picking a device by name; Follow headphones' choice of output
  headset/       asking headset dongles whether they're on; Follow headphones
  discord/       the Discord link: curve, readings, sign-in, worker, groups,
                 and keeping its voice output on the main output
  view/          the window: layout primitives, widgets, one file per page
  controller/    what every click, drag, wheel and key does; the text boxes
  screens.rs     turning settings plus what's playing into screens
  update/        release manifest, version checks, download checks
  settings.rs    the settings file on disk: guarded saves, import, export
  cli.rs         the command-line commands both platforms share
  install.rs     Linux install places, desktop entries, missing-pactl advice
src/win/         Windows: WASAPI, RegisterHotKey, Direct2D drawing, tray, WinHTTP, HID
src/linux/       Linux: pactl, X11 grabs, winit + softbuffer window, curl, hidraw
  dbus/          a small session-bus client (no D-Bus library)
  tray.rs        the tray icon (StatusNotifierItem) and its menu
  shortcuts.rs   Wayland hotkeys through the GlobalShortcuts portal
  session.rs     starts both on the session bus
  install.rs     copies Fader into ~/.local and writes its menu entry
  app/           on both: the app's state, poll, settings, outputs, actions
src/skia/        draws a core layout with tiny-skia (Linux and previews)
tests/           garbled-input tests and the real command line
installer/       NSIS script and icon
examples/        preview.rs renders every screen to PNG
```

## The one big rule: logic lives in core

Platform folders only do what needs the OS: read what's playing, set a level,
grab a key, draw a rectangle, fetch a URL, swap a file. Anything that decides
something (what a key does, which apps a group holds, what the window shows,
whether an update is newer or a download is good) goes in `src/core` with a
test. Windows and Linux then behave the same because they run the same code.

If you find yourself writing the same `match` in `win/` and `linux/`, move it
to core.

## Performance and memory budgets

| | Budget |
| --- | --- |
| Windows exe | under 2 MB release (MSVC build); speed comes before size, so it stays at opt-level 3 with LTO |
| Linux binary | under 5 MB release |
| Idle CPU | nothing between polls; the poll runs every 1.5 s and must stay cheap |
| Background memory | under 10 MB on Linux; Windows similar |
| Hotkey to level change | under 50 ms |
| Window open | under 100 ms; first frame complete, no flicker |

Habits that keep it there:

- No new dependency without a reason that fits in one sentence. Prefer what
  the OS already has (WinHTTP, `pactl`, `curl`) over crates that bundle a
  stack. Check `cargo tree` and the release size before and after.
- No async runtime, no thread pools. A plain `std::thread` for anything slow
  (network, file dialogs) that posts its result back to the UI thread.
- Nothing allocates in the audio path (`drift.rs` push and pull).
- Never block the UI thread on the network or a child process that can hang.
- Drop what the closed window used; Linux trims the heap after closing.

## UI rules

- Every screen is built by `core::view::layout` from a plain `Screen` value.
  No platform draws its own widgets.
- Width is 360 DIP. Cards are rounded 10, buttons are pills, 12 DIP padding,
  8 DIP gaps. Use the theme's colours, never literals, except `DANGER`
  and `ON_ACCENT`.
- One accent colour per group (`group_color`), Discord blurple for Discord.
- Words: plain, short, sentence case. Say what a control does ("Update
  automatically"), not how ("Enable auto-update daemon"). Errors say what
  happened and what to do next.
- The mouse wheel moves the slider under the pointer, and Esc goes back a
  page, then closes. Keep both working on every screen.
- Light and dark both have to look right. Run the preview example and look at
  both before you send a UI change.

## Settings file

- `fader.toml` must stay readable and hand-editable. New settings get a
  default, a comment in the default file, and a check in `Config::parse` with
  an error message that says how to fix it.
- `Config::to_toml` must read back to the same `Config` (there's a test).
- Never write over a file the user changed by hand; keep one backup.
- Secrets never go in `fader.toml` (exports would carry them). The update
  token lives in its own file.
- State that changes as you use Fader, like each group's last level, goes in
  its own file (`levels.toml`), never in `fader.toml`, and is written only once
  it stops changing.

## Safety and privacy

- No telemetry, no analytics, no network except the update check, which only
  talks to GitHub over HTTPS.
- Updates install only after the size and SHA-256 match `latest.json`, and
  only replace Fader's own program file.
- The update token is sent only to `api.github.com`, never to the host a
  download redirects to. Redirects must stay on HTTPS.
- An imported settings file never changes `[updates]` or `start_at_login`:
  a shared file must not be able to point Fader at someone else's builds.
- The command socket and anything Fader writes stay private to the user.
  [SECURITY.md](SECURITY.md) is the trust model; keep it true.
- No personal details in code, tests, fixtures, screenshots or commit
  messages. Test fixtures from a real machine get hostnames, user names and
  machine ids stripped.

## Versions and releases

- Every release has a version, `major.minor.patch`, set once in
  `Cargo.toml`. A fix raises the last number, a new feature the middle one,
  and a change that breaks how people use Fader (a settings file that needs
  editing, a command that's gone) the first.
- A release is made only when `main` gets a version that has no release yet:
  CI tags it `v<version>`, titles it "Fader <version>", and puts the version in
  the installer's and the Linux download's names. Pushes to `main` without a
  new version are built and tested, not released, so no two releases share a
  version. To release, raise the version and add its section to
  `CHANGELOG.md` in the same change; CI fails when that section is missing.
- The section's first line is what Fader shows when it offers the update, so
  it says what's new in plain words. The rest becomes the release notes.
- `fader.exe` and `fader` keep their names in every release: updates and the
  README's download links fetch them by name.
- `latest.json` keeps its `build` field. Copies from before version numbers
  compare builds, not versions, and must keep finding new releases.
- Never delete or re-tag a published release.

## Tests

- Every behaviour change in core comes with a test. Name tests for what they
  promise: `new_apps_join_at_the_group_level`, not `test_levels_2`.
- Platform code that can't be unit tested gets a CLI path (`--apps`,
  `--devices`, `--check-update`, `do "..."`) so it can be tried from a shell
  and in CI.
- Anything that reads outside input (settings, hotkeys, IPC, the update
  manifest) gets a garbled-input case in `tests/garbled_input.rs`: it may
  refuse the input, never panic.
- CI must stay green on Linux and Windows: fmt, clippy with `-D warnings`,
  docs, tests, release build, smoke test, core coverage of 90% or more, a
  check on the oldest supported Rust, and the dependency audit.

## Style

- `cargo fmt`, clippy clean on both targets.
- Comments say why, in plain words. Module docs say what the file is for.
- Names say what things are for users: `start_level`, `ToggleMirror`.
- Error strings are full sentences a user can act on.
- Commits: imperative, about the effect, small. `main` is always releasable,
  because every merge ships to installed copies.

## Clean code

- Functions do one thing and read top to bottom. If a function needs a
  comment to split it into parts, split it into functions instead.
- Pass a small struct, not a long list of arguments.
- Every Windows handle, COM pointer and GDI object has an owner that frees it
  on drop. No bare `CloseHandle` calls in app code.
- Every `unsafe` block has a `// SAFETY:` comment that says why it is sound.
  Lints enforce this, along with no `unwrap`, `expect`, `dbg!` or `todo!`
  outside tests. Fix the code rather than allowing a lint.
- A volume group is a "group" everywhere: code, settings, errors, UI. "Channel"
  means audio channels only.
- A refactor of drawing code must not change a pixel: render the previews
  before and after and compare the files.

## Before you finish

1. `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`
2. `cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings`
3. For UI changes: render the previews and look at light and dark. For
   drawing refactors, compare them with the previews from before (`cmp`).
4. Update SETUP.md for anything a user would do differently, and the default
   `fader.toml` comments for new settings.
