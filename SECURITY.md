# Security

Fader is a small desktop program, but it updates itself and listens for
commands, so here is exactly what it trusts and why.

## What Fader touches

- **Audio settings only.** It changes per-app volume and mute the same way the
  Windows volume mixer or `pactl` does, and on Windows can set an app's output
  device. It never reads or records audio, except that dual output on Windows
  copies what's playing to the second device in memory.
- **No telemetry.** The only network traffic is the update check.
- **Local commands.** On Linux, `fader do …` talks to the running Fader over a
  Unix socket that only your user can open (mode 0600, in your runtime
  directory or, without one, in `~/.local/state/fader`, mode 0700). The log
  sits in that folder too, readable only by you. On Windows, commands go
  through window messages to Fader's own hidden window, so only programs in
  your session can send them.

## How updates are checked

Every push to `main` that passes CI becomes a GitHub release with a
`latest.json` listing each file's size and SHA-256. Fader downloads over HTTPS
only, refuses files over 64 MB, and installs a file only when its size and
hash match the manifest. The new file replaces the old one in a single step,
so a failed update leaves the working version in place.

**What this protects against:** broken or cut-off downloads, a file swapped on
the way to you, and redirects to anything but HTTPS. When a download is
redirected to another host, the update token is not sent along.

**What it doesn't:** the manifest and the files come from the same GitHub
release, so anyone who could publish a release on the repository could ship an
update. Builds aren't code-signed yet, which is also why Windows SmartScreen
warns on first run. Signing releases (and checking that signature before
installing) is the planned next step. Until then, keep **Update
automatically** off if that matters to you and update by hand.

Importing a settings file never changes where updates come from or whether
Fader starts at login.

## The update token

Only needed while the repository is private. It lives in its own file
(`update-token`, never in `fader.toml`, so exports don't carry it), is sent
only to `api.github.com`, and should be a fine-grained token with
**Contents: Read-only** on this one repository.

## Discord

Off until you turn on the Discord music bot switch. Then Fader talks to the
Discord app on this computer over its local connection (a named pipe on
Windows, a socket on Linux) and asks only to read your voice channel and set
per-user volumes, through the Discord app it comes with or your own. Signing
in uses PKCE, so no client secret is needed; the
token Discord gives back is sent only to `discord.com` and kept in
`discord-token` beside the settings, readable only by you, never in
`fader.toml`. An optional `discord-secret` file is only read, never written.

## Reporting a problem

Please report security problems privately rather than in a public issue:
through GitHub's **Report a vulnerability** button on the Security tab once
the repository is public and private reporting is turned on, or by asking
the owner directly until then.
