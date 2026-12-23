# Contributing

Thanks for helping. Fader stays useful by staying small, so the bar for a
change is "does this make it better for someone gaming with a headset on"
rather than "could it also do this". Read [AGENTS.md](AGENTS.md) before your
first change; it's short and it's the house style.

## Build and test

You need stable Rust (`rustup`).

```sh
cargo test                       # the shared core, on any OS
cargo clippy --all-targets -- -D warnings
cargo fmt
cargo build --release            # the app for the OS you're on
```

Windows exe from Linux (needs `mingw-w64` and the target):

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```

Installer (needs NSIS's `makensis`):

```sh
makensis -DVERSION=1.0.0 installer/fader.nsi
```

Screens as PNG, for checking a design change on any OS:

```sh
cargo run --example preview -- <regular font> <semibold font> <out dir>
```

The README's screenshots use Inter, on Debian and Ubuntu from `fonts-inter`:

```sh
cargo run --release --example preview -- \
  /usr/share/fonts/opentype/inter/Inter-Regular.otf \
  /usr/share/fonts/opentype/inter/Inter-SemiBold.otf docs/screenshots
```

## Trying it on Linux without speakers

The Linux side can be driven end to end with null devices and a virtual screen.
Start a sound server first (`pipewire & pipewire-pulse &`, or
`pulseaudio --start`), and install `Xvfb` and `xdotool`:

```sh
pactl load-module module-null-sink sink_name=headphones sink_properties=device.description=Headphones
pactl load-module module-null-sink sink_name=speakers sink_properties=device.description=Speakers
Xvfb :99 &  DISPLAY=:99 ./target/debug/fader
DISPLAY=:99 xdotool key F7          # a hotkey
./target/debug/fader do "up Discord" # a command
```

## Sending a change

1. Branch from `main`. Keep each branch to one change.
2. Add or update tests in `src/core` for any behaviour change. If it can't be
   tested there, say how you tried it.
3. `cargo fmt`, clippy clean on Linux and Windows, `cargo test` green.
4. Open a pull request with a before/after description and screenshots for
   anything you can see.
5. CI runs the checks on Linux and a real Windows machine. `main` must
   always be shippable.

## Releasing

A release is a new version on `main`. In one change, raise `version` in
`Cargo.toml` (fix: 1.0.0 to 1.0.1, new feature: 1.0.0 to 1.1.0, a change that
breaks how people use Fader: 2.0.0) and add a `## <version>` section to
`CHANGELOG.md`. Its first line is what Fader shows when it offers the update;
the rest are the release notes. Once that's on `main` and CI is green, CI
publishes the release tagged `v<version>`, and installed copies pick it up.
Changes merged without a new version wait for the next one.

## Commit messages

Imperative, about the effect, first line under ~70 characters:
"Keep Discord's level when it restarts", not "fix bug" or "update app.rs".
Explain the why in the body when it isn't obvious.

## Reporting a problem

Say what you pressed, what you expected and what happened, which OS and sound
devices, and attach the log (see [SETUP.md](SETUP.md#logs)). Take out anything
personal first.
