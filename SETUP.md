# Setting up Fader

## Windows

### Install

Run `Fader-<version>-setup.exe` from the newest release. It installs just for
you (no admin prompt) into `%LOCALAPPDATA%\Programs\Fader`, adds Fader to the
Start menu, and to Settings > Apps for uninstalling. Running a newer installer
updates in place.

Neither the installer nor the exe is code-signed yet, so SmartScreen warns the
first time: pick **More info > Run anyway**.

**Portable instead:** put `fader.exe` anywhere and run it. A `fader.toml` next
to it makes it fully portable; otherwise settings live in
`%APPDATA%\Fader\fader.toml`, made on first run.

### Switching over from Voicemeeter

1. Quit Voicemeeter.
2. In Fader's window, click the output pill at the top and pick the device you
   listen on most, like your headphones. This is Windows' default output, so
   it replaces "Voicemeeter Input" there.
3. In Discord, open User Settings > Voice & Video and set the **Output
   Device** to **Default**, so Discord follows step 2 even when Fader isn't
   running. With the Discord music bot switched on (below), Fader also moves
   Discord's voice along with the main output while it runs, when Discord
   was left on an earlier main output or on a Voicemeeter device; a headset
   you picked in Discord just for calls stays where it is.
   Fader also moves Windows' default for calls (the **Default Communication
   Device**, which Teams and Zoom use) off a Voicemeeter device, and with the
   main output after that, and gives the main output back to any app that
   Windows' Volume mixer still sends to Voicemeeter.
4. For headphones and speakers at once, click **Also on** on the Dual output
   card, pick your speakers, and it turns on.
5. Press F7 / F8. Everything else moves; Discord stays put.

Fader needs no virtual sound device: apps play on your real headphones, and
dual output copies that sound to the second device. If Fader isn't running,
your sound still works. Once you're happy, you can uninstall Voicemeeter from
Settings > Apps to remove its virtual devices.

Fader runs in the tray, next to the clock. Double-click it to open the window,
right-click it for the menu. Running Fader again from the Start menu opens the
window of the copy that's already running.

### Uninstall

Settings > Apps > Fader > Uninstall. Your settings are kept unless you tick
**Also remove my settings**. Uninstalling also stops it starting with Windows.

## Linux

Needs a 64-bit distribution from 2022 or newer (glibc 2.35: Ubuntu 22.04,
Debian 12, Fedora 36, any current Arch or CachyOS), PipeWire (with
`pipewire-pulse`) or PulseAudio, and `pactl` (`libpulse` on Arch and
CachyOS, `pulseaudio-utils` on Debian, Ubuntu and Fedora). If `pactl` or the
sound server is missing, Fader's window says so, with the command for your
distro. The window needs `libxkbcommon-x11`, which nearly every desktop
already has.

### Install

1. Download **Fader-…-linux-x86_64.tar.gz** from the newest release and
   open it (Dolphin, Files or Ark can, or `tar xf` in a terminal).
2. Double-click `fader` in the Fader folder. Its window opens.
3. Click **Install** on the card at the top. Fader copies itself to
   `~/.local/bin/fader`, adds itself to your app menu with its icon, and
   restarts from there. No password is needed, and updates keep working
   because the program sits in your own folder. The downloaded copy can go.

From a terminal it's `./fader --install`. `fader --uninstall` takes it out
of the app menu again and keeps your settings.

**Start when you log in** (on the Settings page) adds
`~/.config/autostart/fader.desktop`, which starts it in the background.
Settings: `~/.config/fader/fader.toml`. Log: `~/.local/state/fader/fader.log`.

### Tray icon

Fader puts an icon in the tray where the desktop shows tray icons: KDE
Plasma (CachyOS's default), and GNOME with the AppIndicator extension
(Ubuntu has it on). Click it to open the window; its menu opens the window or
quits Fader. Closing the window leaves Fader running. Without a tray, open
Fader from the app menu again, or run `fader open`.

### Hotkeys

**On Wayland** (KDE Plasma 5.27 and newer, GNOME 48 and newer, Hyprland),
Fader hands its hotkeys to the desktop's global shortcuts portal. The first
time, the desktop asks you to confirm them; on KDE they then show under
System Settings > Shortcuts > Fader, where you can change the keys. Each
press does one step, so hold-to-repeat doesn't apply there.

**On X11** Fader grabs its keys itself, as on Windows.

**Without the portal** (an older desktop), bind keys in your desktop's
keyboard shortcuts (GNOME: Settings > Keyboard > Custom Shortcuts; KDE:
Shortcuts > Custom) to commands such as:

```sh
fader do "down Everything"
fader do "up Discord"
fader do "down Everything; up Discord"
fader do mirror
```

The "window in front" group needs to know which window is in front, which
only X11 tells. The window follows GNOME's light or dark style; on other
desktops it's dark.

Export and import use your desktop's file dialog (zenity or kdialog). Without
either, export saves to `~/fader-settings.toml` and import reads from there.

## Groups and hotkeys

Two groups to start: **Everything** (every app plus system sounds) and
**Discord**.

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

Change them in the window: double-click a group (or **Edit groups** and pick
one), click a key and press the new one. A bare key is taken from every app
while Fader runs, so bare keys are limited to F keys, media keys, Pause and
Scroll Lock; anything else needs Ctrl or Alt.

Some games, such as League of Legends, stop Windows' hotkeys from reaching
other apps while they're in front. Fader also listens for the keys of its
hotkeys, so they work there too: the key press still reaches the game, and
each press counts once. A game that runs as administrator keeps every key
from apps that don't; if hotkeys still do nothing in one, the log says
whether Fader runs as administrator (the line starting `Hotkeys:`).

Apps that start later join their group at the level you last set it to, by
hotkey, slider or in Discord, muted or not. Fader keeps those levels through a
restart, in `levels.toml` beside the settings file, so after you sign in again
the apps already playing and any you open join at them.

Turn on **Set this level when an app opens** in a group to give it a starting
level for when you haven't set one yet. Changing that starting level puts the
group back on it, in place of the last level you set. A group for the window
in front isn't kept: each game keeps its own level. Renaming a group keeps its
level, deleting one forgets it, and `levels.toml` is safe to delete.

## Dual output

Click **Also on** on the Dual output card, or **Dual output also plays on** in
Settings, and pick the second device. The list leaves out your main output,
since copying a device to itself would loop. With only one output plugged in,
dual output just stays off. The choice is saved in the settings file:

```toml
[mirror]
from = "default"   # what you're listening on
to = "Speakers"    # part of the second device's name
volume = 100       # its own level
```

If you switch the main output to the device dual output was copying to (by
the output pill, the next-output hotkey or Follow headphones), the two swap:
dual output then plays on the device you were listening on before, and the
settings file says so. Switching to any other device leaves your choice alone.

Turn it on or off from the window or with Ctrl+Alt+D. `fader --devices` lists
the names. On Windows, `fader --check-mirror` opens both devices the way dual
output does and says if anything's wrong, without playing a sound.

On Windows the second device runs a little behind the first: planned at about
25 ms with drivers that support Windows' low-latency mode, about 35 ms
otherwise. On Linux the sound server keeps both in step.

## Follow headphones

Turn on **Follow headphones** in Settings (or in the tray menu on Windows).
Plugging in headphones then makes them the main output, with a popup saying
so, and unplugging them switches back to the last other output you used.
That holds whether Fader switched to the headphones, you picked them
yourself, or they were already playing when Fader started. If you moved to
another output yourself in between, Fader leaves that alone. A device counts
as headphones when its name says so: headphones, a headset, earphones,
earbuds, AirPods or SteelSeries Arctis. For Bluetooth headphones that show up
twice, the stereo one wins over the hands-free one for calls, and a gaming
headset's game output wins over its chat output. Discord and other call apps
go along too, unless you keep a separate headset as Windows' default for
calls.

### Wireless headsets with a USB dongle

A wireless headset's dongle usually stays listed as an output after you
switch the headset off, so neither Windows nor Fader can tell it's gone. For
the models below, Fader asks the dongle every 3 seconds whether the headset
is on, and switching it off counts as unplugging it; switching it on counts as
plugging it in. Two answers in a row have to agree first, so it takes about
6 seconds. If the dongle doesn't answer, Fader treats the headset as on, as
before. It only asks for the headset's status and changes none of its
settings, and SteelSeries GG keeps working alongside. Fader only asks while
Follow headphones is on and the dongle is plugged in.

- SteelSeries Arctis Nova 5 and Nova 5X

Every other headset works as before: it follows when its output appears or
disappears. Fader's log (see [Logs](#logs)) says what each new answer from
the dongle was, for checking it works with yours.

On Linux, reading the dongle needs permission that only root has by default.
This udev rule gives it to whoever is logged in at the computer:

```
echo 'KERNEL=="hidraw*", ATTRS{idVendor}=="1038", ATTRS{idProduct}=="2232|2253", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-fader-headset.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Without it, the log says permission was denied, and the headset follows as
before.

In the settings file it's `follow_headphones = true` under `[outputs]`.

## A Discord music bot as its own group

Fader can turn one person in your Discord voice channel up and down, such as
the music bot, without touching your friends. It sets the same per-user
volume as right-clicking them in Discord, so nobody else hears a change.

1. Turn on **Discord music bot** in Fader's Settings, with Discord open.
2. Discord asks you to let Fader in. Approve it. Settings then shows
   **Connected**.
3. Join a voice channel with the bot, open a group (or make a "Music bot"
   one), click **Add app**, and pick the bot. It's listed under **Playing
   now**, beside your apps. Give the group its own keys.

The bot's level in Fader is the number on Discord's User Volume slider for
them, so the two match, and 100% is Discord's normal. If you turn someone
above 100% in Discord, Fader shows them at 100%. (Discord's slider runs on a
curve; Fader's match to it was checked from 25% to 100%, and carried on
below that.) In the settings file a person is `"discord:<username>"`, as in
`apps = ["discord:rythm"]`. If Discord is closed, or the switch is off, a
Discord group just shows as not playing; every other group and hotkey works
as usual.

Changing someone's volume or muting them in Discord itself shows in Fader
within about 2 seconds, and becomes the group's level: the next hotkey press
steps from there. Someone who joins your voice channel (or is there when
Fader connects) takes their group's level, as an app that starts does.

While connected, Fader also keeps Discord's own voice on the main output.
If Discord's Output Device is set to a device rather than **Default**, and
that device was an earlier main output or a Voicemeeter one, Fader switches
Discord to the main output whenever the main output changes, such as when
Follow headphones moves to your headset. Discord goes back to its own
choice when Fader disconnects, so setting it to **Default** is still best.

### Connect Discord with your own app

Fader comes with a Discord app that Discord only opens to the people its owner
has added. If Settings shows **Connect Discord** instead, make your own. It's
free, takes about five minutes, and you only do it once. You don't need a
bot, you don't add anything to a server, and you never need a client secret:
the app only lets Fader on your own computer talk to your own Discord.

1. Open the [Discord Developer Portal](https://discord.com/developers/applications)
   and sign in with your Discord account.
2. Click **New Application**, name it Fader, accept Discord's developer terms
   and click **Create**.
3. On **General Information**, copy the **Application ID** (a long number).
4. Open the **OAuth2** page:
   - under **Redirects**, click **Add Redirect** and enter `http://localhost`;
   - turn on **Public Client**;
   - click **Save Changes**.
5. In Fader's Settings, turn on **Discord music bot**, paste the Application
   ID into the box under **Connect Discord**, and press Enter. (Or put it in
   the settings file under `[discord]` as `client_id = "your ID"`, then
   reload the settings.)
6. Discord asks you to let Fader in. Approve it, and Settings shows
   **Connected**.

If Discord still says no, open **App Testers** in the Developer Portal and add
your own Discord account. Turning the switch off and on asks Discord again.

If your app can't be a public client, put its client secret alone in a file
named `discord-secret` next to the settings file; Fader only reads it. The
sign-in is kept in `discord-token` there, only readable by you; delete it to
sign in again.

### Sharing your app with friends

Friends can use your app instead of making their own. In the Developer
Portal, open your app's **App Testers** page and add each friend's Discord
account (up to 50). They put your Application ID in the box under Connect
Discord (or turn the switch on, if your app is the one built into their
Fader) and approve the prompt. Each of them only changes what they hear.

## Sending one app somewhere else

```toml
[[route]]
app = "Discord.exe"
device = "Headset"
```

Windows uses the same per-app output setting as Settings > Sound > Volume
mixer. Some apps only move after they restart.

## The settings file

Everything above, and every hotkey action, is in `fader.toml`, which explains
itself. The window saves changes there as you make them and keeps the version
before as `fader.backup.toml`. If you edit the file by hand while Fader runs,
use **Reload settings** (tray menu, Ctrl+Alt+R, or `fader reload` on Linux);
the window won't save over hand edits it hasn't loaded.

`fader --check` tells you if the file has a mistake, and `fader --apps` lists
what's playing and which group each app is in. The last level of each group is
kept apart, in `levels.toml`, so `fader.toml` only changes when you change a
setting, and exports don't carry your levels.

## Moving your setup

**Settings > Export** saves your groups, hotkeys and devices to one file.
**Import** on another computer (Windows or Linux) checks the file first, then
uses it, keeping the settings it replaces as `fader.backup.toml`. An import
never changes where updates come from or whether Fader starts at login. From a
terminal: `fader --export my-setup.toml` and `fader --import my-setup.toml`.

## Updates

Every change merged into `main` that passes the checks becomes a release with
a `latest.json` listing each file's size and SHA-256. Fader looks for a newer
release a minute after it starts and every 6 hours, and **Check now** on the
Settings page looks right away. With **Update automatically** on, it downloads
the new version, checks it against `latest.json`, swaps its own program file
and restarts. Your settings aren't touched.

`fader --check-update` does the same check from a terminal without installing.

**From a private fork**, GitHub only hands out its releases with a token. Create a fine-grained personal access token at GitHub > Settings >
Developer settings, limited to this one repository with **Contents:
Read-only**, and save it as a plain text file:

- Windows: `%APPDATA%\Fader\update-token` (`update-token.txt` from Notepad works too)
- Linux: `~/.config/fader/update-token`

The token never goes into `fader.toml`, so exports don't carry it. To update
from a fork instead, set `repo = "you/fader"` under `[updates]`.

[SECURITY.md](SECURITY.md) says what the update check protects against and
what it doesn't.

Builds you make yourself say "local build" and don't check unless you set
`repo`.

## Logs

Windows: `%APPDATA%\Fader\fader.log`. Linux: `~/.local/state/fader/fader.log`.
Each is capped at 1 MB, with one older copy kept.

If Discord's sound doesn't follow the main output, the log says where each
part was: lines starting `Windows output:` give Windows' main and calls
defaults, `Discord: its voice output` gives Discord's own setting, and
`Windows sends Discord.exe to` means Windows' Volume mixer has a per-app
output set for Discord (Settings > System > Sound > Volume mixer).
