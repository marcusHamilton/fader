# Fader

A small Windows (and Linux) tray app that does the three Voicemeeter Banana
jobs most gamers use it for, without a virtual audio driver:

- **Separate volume groups**, e.g. everything on one level and Discord on
  another, changed with hotkeys (bare F keys or combos) while you play.
- **Dual output**: everything on your headphones also plays on your speakers,
  with its own level, switched on and off with a hotkey.
- **Split output**: send an app (say Discord) to one device and everything
  else to another.

It's one ~900 KB exe (or a Windows installer), uses no driver, adds nothing to the sound path unless
dual output is on, and idles at close to zero CPU.

## The window

Double-click the tray icon (or right-click > Open Fader) for a small panel
above the tray, drawn with Windows' own Direct2D so it stays light:

- **Mixer:** a slider and mute button per group, showing which apps are in it
  right now and its hotkeys. Scroll over a group to nudge it. The pill at the
  top switches your output device; dual output has its own switch and level.
- **Settings:** start with Windows, the level popup, the settings file, and
  **Export / Import** to back up your setup or move it to another PC.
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
| Per-app volume | Sets each app's own level in the Windows mixer (WASAPI sessions), so it's the same slider you'd see in Volume mixer. It doesn't touch a game's own in-game volume setting; the two multiply. No extra processing. |
| Hotkeys | Windows global hotkeys (`RegisterHotKey`). They work over games, held keys repeat. |
| Dual output | Records what the main device is playing (WASAPI loopback, as screen recorders do) and plays it on the second device. A small self-correcting buffer keeps the two sound cards' clocks from drifting apart, and it uses Windows' low-latency mode where the driver allows it. |
| Split output | The per-app "Output device" setting from Settings > Sound > Volume mixer, set for you. |
| Switch default device | The same call the Sound control panel makes. |

## Where it differs from Voicemeeter

- **No virtual inputs or cables.** You can't route a mic through it, mix your
  mic into a stream, or add EQ or compression. If you use Voicemeeter for
  your mic, keep that part (or use your mic's own software).
- **The second device in dual output is a little behind the first:** about
  25 ms with drivers that support Windows' low-latency mode, about 35 ms
  otherwise (planned figures; measure on your own hardware). Fine for speakers
  in the room while you wear headphones.
- **Split output uses an undocumented Windows setting** (the one EarTrumpet and
  SoundSwitch use). It's been stable since Windows 10 1803, but Microsoft
  could change it. Some apps only move after they restart.
- **The level popup** shows over borderless and windowed games. Exclusive
  fullscreen games draw over everything, so there you won't see it; the
  hotkeys still work.

## Try it

**Installer:** run `Fader-<version>-setup.exe`. It installs just for you (no
admin prompt) into `%LOCALAPPDATA%\Programs\Fader`, adds Fader to the Start
menu and to Settings > Apps for uninstalling. Running a newer installer
updates in place and keeps your settings (they live in `%APPDATA%\Fader`).
Uninstalling keeps them too, unless you tick the box to remove them.

**Portable:**

1. Put `fader.exe` anywhere (a `fader.toml` next to it makes it portable;
   otherwise settings live in `%APPDATA%\Fader\fader.toml`, made on first run).
2. Run `fader.exe --devices` in a terminal to see your device names.
3. Run `fader.exe`. A tray icon with three little faders appears. Right-click
   it for levels, dual output, the output device list and **Edit settings**.
4. Turn Voicemeeter off and set your real headphones as the Windows default
   (Fader's tray menu > Output device does this), and set Discord's output
   device to Default.

Neither the exe nor the installer is code-signed, so SmartScreen will warn the
first time (More info > Run anyway).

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

### Moving your setup

Settings > Export saves your groups, hotkeys and devices to one file; Import
on another PC (Windows or Linux) checks it and uses it, keeping the settings
it replaces as `fader.backup.toml`. From a terminal:
`fader --export my-setup.toml` and `fader --import my-setup.toml`.

### Checking dual output

Set `[mirror] to = "part of your speakers' name"`, then run
`fader.exe --check-mirror`. It opens both devices the way dual output does and
tells you if anything is wrong, without playing anything.

## Linux

The same app and window on Linux with PipeWire or PulseAudio:

- **Levels** are each app's own volume in the sound server (what
  `pavucontrol` shows), set with `pactl`.
- **Hotkeys** work on X11 desktops. Wayland doesn't let apps grab keys, so
  there you bind keys in your desktop's keyboard shortcuts to commands like
  `fader do "up Everything"` or `fader do "down Everything; up Discord"`.
  `@focused` (the window in front) also needs X11.
- **Dual output** makes a combined device that plays to both outputs; the
  sound server keeps them in step, so there's no extra delay to tune.
- **Settings** live in `~/.config/fader/fader.toml`, the log in
  `~/.local/state/fader/fader.log`. Start when you log in adds
  `~/.config/autostart/fader.desktop`.

Run `fader` to start it and open the window, `fader open` to open it again,
`fader --background` to start without it, `fader quit` to stop. Export and
import use your desktop's file dialog (zenity or kdialog). It uses about 8 MB
in the background and 27 MB with the window open.

## Building

```
cargo test                      # the core logic, on any OS
cargo build --release           # on Windows, or the Linux app on Linux
cargo build --release --target x86_64-pc-windows-gnu   # Windows exe from Linux with mingw-w64
makensis -DVERSION=0.1.0 installer/fader.nsi            # the Windows installer
```

`src/core` holds everything that doesn't touch the OS: settings, hotkey
parsing, which app belongs to which group, the dual-output drift buffer, and
the whole window's layout and behaviour (what each click, drag and key does).
It's tested on any OS. `src/win` and `src/linux` are thin layers that read
what's playing, set levels and draw the layout; `src/skia.rs` draws it on
Linux and for the preview screenshots.

Logs go to `%APPDATA%\Fader\fader.log`.
