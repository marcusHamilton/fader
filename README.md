<p align="center">
  <img src="docs/icon.png" width="96" alt="Fader icon: three sliders">
</p>

<h1 align="center">Fader</h1>

<p align="center">
  <b>Your game on one slider, Discord on another, hotkeys that work mid-match,<br>
  and your speakers joining in when you want them.</b><br>
  A tiny, driver-free alternative to Voicemeeter Banana for Windows and Linux, written in Rust.
</p>

<p align="center">
  <img src="docs/screenshots/mixer-dark.png" width="300" alt="The mixer: Everything and Discord groups with sliders, and dual output">
  &nbsp;
  <img src="docs/screenshots/mixer-light.png" width="300" alt="The same mixer in light mode">
</p>

---

## Why Fader?

Voicemeeter is brilliant, and it's also a virtual audio driver, a routing
matrix and a manual. Most gamers only want three things from it: keep Discord
loud and the game quiet (or the other way round), change that without
alt-tabbing, and hear it on the speakers too. Fader does exactly those three
things, in one small program that sits in your tray and stays out of the way.

## Features

- 🎚️ **Volume groups.** "Everything" and "Discord" out of the box; make your
  own (Game, Music, Browser…) and drop apps into them.
- ⌨️ **Hotkeys that work in game.** F7/F8 for everything, Shift+F7/F8 for
  Discord, Ctrl to mute, or any combo you like. Record a new one by pressing it.
- 🎮 **"Window in front" group.** Whatever game you're playing right now gets
  its own level, without naming it.
- 🔊 **Dual output.** Headphones and speakers at once, each with its own level.
  One hotkey to toggle.
- 🔀 **Split output.** Send one app to a different device (Discord to the
  headset, the game to the speakers).
- 🆕 **New apps join their group's level** the moment they start playing.
- 💾 **Export and import** your whole setup in one file, between PCs and
  between Windows and Linux.
- ⬆️ **Updates itself.** Every change to `main` becomes a release, and Fader
  installs it after checking the download's SHA-256.
- 🌗 **Light and dark**, following your system.
- 🐧 **Windows and Linux** (PipeWire or PulseAudio), same window, same settings.

<p align="center">
  <img src="docs/screenshots/groups-dark.png" width="250" alt="The groups list">
  <img src="docs/screenshots/group-dark.png" width="250" alt="Editing a group: apps, hotkeys, start level">
  <img src="docs/screenshots/settings-dark.png" width="250" alt="Settings: startup, popup, export and import, updates">
</p>

## Tech facts

| | |
| --- | --- |
| Language | Rust 2021, no async runtime, no GUI framework |
| Size | ~1.2 MB `.exe`, ~600 KB installer, ~3.5 MB Linux binary |
| Memory | ~8 MB in the background on Linux, more only while the window is open |
| CPU | Idle between hotkeys; a 1.5 s check for newly started apps |
| Windows audio | WASAPI sessions for per-app levels, loopback capture for dual output, low-latency `IAudioClient3` where the driver allows |
| Dual-output sync | Self-correcting ring buffer (Hermite resampling + PI controller), planned at ~25 ms behind the main device |
| Linux audio | `pactl` against PipeWire or PulseAudio; dual output is a combined device kept in step by the sound server |
| Window | Direct2D + DirectWrite on Windows; winit + softbuffer + tiny-skia on Linux. One shared layout engine draws both |
| Hotkeys | `RegisterHotKey` on Windows, X11 key grabs on Linux, `fader do "…"` for Wayland shortcuts |
| Updates | GitHub Releases + `latest.json` manifest, size and SHA-256 checked before the program file is swapped |
| Tests | ~85 unit tests on the shared core, run on Linux and Windows in CI |

<p align="center">
  <img src="docs/screenshots/linux-mixer.png" width="280" alt="Fader on Linux">
  <img src="docs/screenshots/linux-add-app.png" width="280" alt="Adding an app on Linux">
</p>

## Get going

Grab the newest build from Releases: `Fader-<version>-setup.exe` on Windows
(per-user, no admin prompt) or the `fader` binary on Linux. Then press F7 and
F8. **[SETUP.md](SETUP.md)** has the full walk-through: switching over from
Voicemeeter, dual output, Linux and Wayland, updates, and every setting.

## How it compares to Voicemeeter

Fader doesn't install a virtual audio device, so it can't mix your mic into a
stream, add EQ, or route through virtual cables. If you need those, keep
Voicemeeter for that part. In exchange there's nothing in the sound path
unless dual output is on, nothing to configure before it works, and nothing
left behind when you uninstall it.

## Working on it

Fader is small on purpose. **[CONTRIBUTING.md](CONTRIBUTING.md)** covers
building, testing and sending changes; **[AGENTS.md](AGENTS.md)** holds the
rules that keep it clean, fast and modern, for people and AI agents alike.
