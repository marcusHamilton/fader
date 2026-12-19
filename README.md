# Fader

A small Windows tray app that does the three Voicemeeter Banana jobs most
gamers use it for, without a virtual audio driver:

- **Separate game and Discord volume**, changed with hotkeys while you play.
- **Dual output**: everything on your headphones also plays on your speakers,
  with its own level, switched on and off with a hotkey.
- **Split output**: send an app (say Discord) to one device and everything
  else to another.

It's one ~800 KB exe, uses no driver, adds nothing to the sound path unless
dual output is on, and idles at close to zero CPU.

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

### Default hotkeys

| Keys | Does |
| --- | --- |
| Ctrl+Alt+Up / Down | Game louder / quieter (the app in the front window) |
| Ctrl+Alt+PageUp / PageDown | Discord louder / quieter |
| Ctrl+Alt+Left | Game down, Discord up (hear your team) |
| Ctrl+Alt+Right | Game up, Discord down |
| Ctrl+Alt+Home / End | Mute game / mute Discord |
| Ctrl+Alt+D | Dual output on or off |
| Ctrl+Alt+O | Next output device in your list |
| Ctrl+Alt+R | Reload settings |

All of it is set in `fader.toml`, which explains itself. `fader.exe --check`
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
