# Fader

A small Windows tray app that does the three Voicemeeter Banana jobs most
gamers use it for, without a virtual audio driver:

- **Separate volume groups**, e.g. everything on one level and Discord on
  another, changed with hotkeys (bare F keys or combos) while you play.
- **Dual output**: everything on your headphones also plays on your speakers,
  with its own level, switched on and off with a hotkey.
- **Split output**: send an app (say Discord) to one device and everything
  else to another.

It's one ~900 KB exe, uses no driver, adds nothing to the sound path unless
dual output is on, and idles at close to zero CPU.

## The window

Double-click the tray icon (or right-click > Open Fader) for a small panel
above the tray, drawn with Windows' own Direct2D so it stays light:

- **Mixer:** a slider and mute button per group, showing which apps are in it
  right now and its hotkeys. Scroll over a group to nudge it. The pill at the
  top switches your output device; dual output has its own switch and level.
- **Edit groups:** make, rename and delete groups; add apps from what's
  playing now, from an exe file, or a catch-all (everything else, the window
  in front, Windows sounds); click a hotkey and press the new keys; set a
  start level. Changes save as you make them.

It follows Windows' light or dark mode and closes when you click away.

`cargo run --example preview -- <regular font> <semibold font> <out dir>`
draws the screens to PNG with the same layout code, for checking the design
on any OS.

## How it works

| Job | How Fader does it |
| --- | --- |
| Per-app volume | Sets each app's own level in the Windows mixer (WASAPI sessions), so it's the same slider you'd see in Volume mixer. No extra processing. |
| Hotkeys | Windows global hotkeys (`RegisterHotKey`). They work over games, held keys repeat. |
| Dual output | Records what the main device is playing (WASAPI loopback, as screen recorders do) and plays it on the second device. A small self-correcting buffer keeps the two sound cards' clocks from drifting apart. |
| Split output | The per-app "Output device" setting from Settings > Sound > Volume mixer, set for you. |
| Switch default device | The same call the Sound control panel makes. |

## Where it differs from Voicemeeter

- **No virtual inputs or cables.** You can't route a mic through it, mix your
  mic into a stream, or add EQ or compression. If you use Voicemeeter for
  your mic, keep that part (or use your mic's own software).
- **The second device in dual output is about 40 to 60 ms behind the first.**
  Fine for speakers in the room while you wear headphones; you'd notice it if
  you listened to both closely at once. Voicemeeter's own buffering is in the
  same range.
- **Split output uses an undocumented Windows setting** (the one EarTrumpet and
  SoundSwitch use). It's been stable since Windows 10 1803, but Microsoft
  could change it. Some apps only move after they restart.
- **The level popup** shows over borderless and windowed games. Exclusive
  fullscreen games draw over everything, so there you won't see it; the
  hotkeys still work.

## Try it

1. Put `fader.exe` anywhere (a `fader.toml` next to it makes it portable;
   otherwise settings live in `%APPDATA%\Fader\fader.toml`, made on first run).
2. Run `fader.exe --devices` in a terminal to see your device names.
3. Run `fader.exe`. A tray icon with three little faders appears. Right-click
   it for levels, dual output, the output device list and **Edit settings**.
4. Turn Voicemeeter off and set your real headphones as the Windows default
   (Fader's tray menu > Output device does this), and set Discord's output
   device to Default.

The exe isn't code-signed, so SmartScreen will warn the first time.

### Default groups and hotkeys

Two groups to start: **Everything** (every app plus Windows sounds) and
**Discord**. Apps that open later join their group at its current level.

| Keys | Does |
| --- | --- |
| F7 / F8 | Everything quieter / louder |
| Shift+F7 / Shift+F8 | Discord quieter / louder |
| Ctrl+F7 / Ctrl+F8 | Mute Everything / mute Discord |
| Ctrl+Alt+Left | Everything down, Discord up (hear your team) |
| Ctrl+Alt+Right | Everything up, Discord down |
| Ctrl+Alt+D | Dual output on or off |
| Ctrl+Alt+O | Next output device in your list |
| Ctrl+Alt+R | Reload settings |

A bare F key is taken from every app while Fader runs, so pick ones your
games don't use. `up master`, `down master` and `mute master` change the
Windows volume itself (which moves Discord too).

Everything is also in `fader.toml`, which explains itself. Saving from the
window rewrites that file without your own comments, and keeps the version
before as `fader.backup.toml`. If you've edited the file by hand since it was
loaded, the window won't save over it until you pick Reload settings.

The window's Settings page has **Start with Windows** (off at first) and the
level popup switch. `fader.exe --check`
tells you if a change has a mistake, and `fader.exe --apps` shows what's
playing and which channel each app is in.

### Checking dual output

Set `[mirror] to = "part of your speakers' name"`, then run
`fader.exe --check-mirror`. It opens both devices the way dual output does and
tells you if anything is wrong, without playing anything.

## Building

```
cargo test                      # the core logic, on any OS
cargo build --release           # on Windows
cargo build --release --target x86_64-pc-windows-gnu   # from Linux with mingw-w64
```

`src/core` holds everything that doesn't touch Windows (settings, hotkey
parsing, which app belongs to which channel, the dual-output drift buffer) and
is tested on any OS. `src/win` is the Windows side.

Logs go to `%APPDATA%\Fader\fader.log`.
