<p align="center">
  <img src="docs/icon.png" width="96" alt="Fader icon: three sliders">
</p>

<h1 align="center">Fader</h1>

<p align="center">
  <b>Your game on one slider, Discord on another, hotkeys that work mid-match,<br>
  and your speakers joining in when you want them.</b>
</p>

<p align="center">
  A tiny, driver-free alternative to Voicemeeter Banana for Windows and Linux, written in Rust.
</p>

<p align="center">
  <a href="../../releases/latest"><b>⬇️ Download</b></a> ·
  <a href="SETUP.md">Setup guide</a> ·
  <a href="#features">Features</a> ·
  <a href="#under-the-hood">Under the hood</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <img src="docs/screenshots/mixer-dark.png" width="300" alt="The mixer: Everything and Discord groups with sliders, and dual output">
  &nbsp;
  <img src="docs/screenshots/mixer-light.png" width="300" alt="The same mixer in light mode">
</p>

---

## Why Fader?

Voicemeeter is brilliant. It's also a virtual audio driver, a routing matrix
and a manual. Most gamers want three things from it:

1. Keep Discord loud and the game quiet, or the other way round.
2. Change that **without alt-tabbing** out of the match.
3. Hear it on the speakers too, sometimes.

Fader does exactly those three things, in one small program that sits in the
background and stays out of the way. Install it, press **F7** and **F8**, done.

## Features

- 🎚️ **Volume groups.** "Everything" and "Discord" out of the box. Make your
  own (Game, Music, Browser…) and drop apps into them with a click.
- ⌨️ **Hotkeys that work in game.** F7/F8 for everything, Shift+F7/F8 for
  Discord, Ctrl to mute, or any combo you like. Record a new one by pressing it.
- 🎮 **"Window in front" group.** Whatever game you're playing right now gets
  its own level, without naming it.
- 🔊 **Dual output.** Headphones and speakers at once, each with its own level,
  toggled with one hotkey. Pick the second device right on its card.
- 🔀 **Split output.** Send one app to a different device: Discord to the
  headset, the game to the speakers.
- 🆕 **New apps join their group's level** the moment they start playing.
- 💾 **Export and import** your whole setup in one file, between PCs and
  between Windows and Linux.
- ⬆️ **Keeps itself up to date.** Every change that passes the checks becomes
  a release, and Fader can install it for you.
- 🚀 **Starts at sign-in** if you want it to, quietly, straight to the
  background.
- 🌗 **Light and dark**, following your system.
- 🐧 **Windows and Linux** (PipeWire or PulseAudio), same window, same
  settings file.

<p align="center">
  <img src="docs/screenshots/groups-dark.png" width="250" alt="The groups list">
  <img src="docs/screenshots/group-dark.png" width="250" alt="Editing a group: apps, hotkeys, start level">
  <img src="docs/screenshots/settings-dark.png" width="250" alt="Settings: outputs, startup, popup, export and import, updates">
</p>

## Default hotkeys

| Keys | Does |
| --- | --- |
| **F7 / F8** | Everything quieter / louder |
| **Shift+F7 / Shift+F8** | Discord quieter / louder |
| **Ctrl+F7 / Ctrl+F8** | Mute Everything / mute Discord |
| **Ctrl+Alt+Left / Right** | Duck the game for your team, or the reverse |
| **Ctrl+Alt+D** | Dual output on or off |

Every one of them can be changed in the window. [SETUP.md](SETUP.md#groups-and-hotkeys)
has the full list.

## Get going

1. Download the newest build from **[Releases](../../releases/latest)**:
   `Fader-<version>-setup.exe` on Windows (installs just for you, no admin
   prompt) or the `fader` binary on Linux.
2. Run it. On Windows, double-click the tray icon to open the window.
3. Press F7 and F8.

**[SETUP.md](SETUP.md)** walks through switching over from Voicemeeter, dual
output, Linux and Wayland shortcuts, updates, and every setting.

## Where the volume changes

Fader doesn't touch your game's own volume setting. It moves each app's level
in your system's mixer, the same slider you'd find in the Windows volume mixer
or `pavucontrol`. So it works with every game and app, and if Fader quits,
your levels simply stay where they were.

## Windows and Linux

| | Windows | Linux |
| --- | --- | --- |
| Per-app groups | ✅ | ✅ |
| Hotkeys | ✅ anywhere | ✅ on X11; on Wayland, bind `fader do "…"` in your desktop's shortcuts |
| "Window in front" group | ✅ | ✅ on X11 |
| Dual output | ✅ Fader keeps the second device in step | ✅ the sound server keeps them in step |
| Split output | ✅ | ✅ |
| Tray icon | ✅ | — run `fader` again to open the window |
| Light and dark | ✅ follows Windows | ✅ follows GNOME, dark elsewhere |
| Installer | ✅ per-user, no admin | single binary |

## Under the hood

| | |
| --- | --- |
| Language | Rust 2021. No async runtime, no GUI framework, a handful of crates |
| Size | ~1.2 MB `.exe`, ~600 KB installer, ~3.5 MB Linux binary |
| Memory | ~8 MB in the background on Linux; the window's memory is handed back when it closes |
| CPU | Asleep between hotkeys, plus a light check every 1.5 s for newly started apps |
| Windows audio | WASAPI sessions for per-app levels, loopback capture for dual output, low-latency `IAudioClient3` where the driver allows |
| Dual-output sync | Self-correcting ring buffer with Hermite resampling and a PI controller, about 25 ms behind the main device, and it only grows the gap after real dropouts |
| Linux audio | `pactl` against PipeWire or PulseAudio, with timeouts so a stuck sound server never freezes the app |
| Window | Direct2D + DirectWrite on Windows; winit + softbuffer + tiny-skia on Linux. One shared layout engine draws both, so the screens match |
| Hotkeys | `RegisterHotKey` on Windows, X11 key grabs on Linux, a private Unix socket for `fader do` |
| Updates | GitHub Releases and a `latest.json` manifest; HTTPS only, size and SHA-256 checked, swapped in one step. [What that does and doesn't protect against](SECURITY.md) |
| Tests | 120+ tests: the shared core (over 90% of its lines covered), garbled-input fuzzing, the real command line, and smoke tests of both builds in CI |

The screenshots on this page are drawn by Fader's own layout code (the
`preview` example), so they match the app pixel for pixel in layout, with
example apps and devices.

<p align="center">
  <img src="docs/screenshots/linux-mixer.png" width="280" alt="Fader on Linux">
  <img src="docs/screenshots/linux-add-app.png" width="280" alt="Adding an app on Linux">
</p>

## How it compares to Voicemeeter

Fader doesn't install a virtual audio device, so it can't mix your mic into a
stream, add EQ, or route through virtual cables. If you need those, keep
Voicemeeter for that part. In exchange there's nothing in the sound path
unless dual output is on, nothing to set up before it works, and nothing left
behind when you uninstall it.

## Privacy

No accounts, no telemetry, no analytics. The only thing Fader sends over the
network is the update check to GitHub, which sends nothing about you or your setup.
[SECURITY.md](SECURITY.md) has the details.

## Working on it

Fader is small on purpose. **[CONTRIBUTING.md](CONTRIBUTING.md)** covers
building, testing and sending changes; **[AGENTS.md](AGENTS.md)** holds the
rules that keep it clean, fast and modern, for people and AI agents alike.
