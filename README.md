<h1 align="center">DaSSHboard</h1>

<p align="center">
  <img src="./apps/desktop/app-icon.svg" width="128" height="128" alt="DaSSHboard icon"/>
</p>

<p align="center">
  A desktop dashboard for your SSH devices: save them once, arrange live terminals
  in a grid, and reload the whole workspace with a click.
</p>

## Features

- **Devices** — SSH (password, key file or SSH agent / hardware token), serial/COM
  ports, and local shells. Tags (collapsible sections), search, and import/export
  (JSON or `~/.ssh/config`).
- **Grid & tabs** — split each tab into up to 3×2 resizable panes, and resize the
  Files panel; duplicate a tab (Ctrl+Shift+D) or jump to one (Ctrl+1–8, Ctrl+9
  for the last; Cmd on macOS); tabs and layouts are restored on launch.
- **Side menu** — resize it, or collapse it (Ctrl+Shift+B, Cmd+B on macOS) to a
  thin bar showing the connected devices and running port forwards.
- **Profiles** — save a workspace of one or more tabs and set a default that
  reconnects every pane on launch.
- **Two-factor login** — answers a server's keyboard-interactive questions
  (one-time codes, PAM prompts) in a dialog; a saved password fills in the
  password question by itself.
- **SSH extras** — jump hosts (`-J`, for shells, SFTP and tunnels), agent
  forwarding (`-A`), X11 forwarding (`-X`/`-Y`), named local (`-L`), remote
  (`-R`) and dynamic SOCKS (`-D`) port forwards, started one by one or all at
  once, that resume as you left them (or auto-start), keepalive and
  auto-reconnect (terminals and tunnels).
- **Latency** — SSH terminals and tunnels show their latest latency, when
  keepalive is on.
- **SFTP browser** — docked file panel with folder transfers, a background queue,
  bulk actions, bookmarks and chmod.
- **Edit remote files** — open a remote file in your editor; every save is
  uploaded back, with a warning if the file changed on the server meanwhile.
  Edits not uploaded when the app closes are kept; the next launch says where.
- **Commands on connect** — a per-device snippet typed in as soon as the shell opens.
- **Command library** — saved commands sent with a click to the focused pane, or
  to every broadcasting pane; import/export as JSON.
- **Broadcast input** — type into several panes at once.
- **Edited devices** — a live terminal or Files panel shows "Settings changed —
  reconnect to apply" when its device's or jump host's connection settings change.
- **In the terminal** — find text in the scrollback (Ctrl+Shift+F, Cmd+F on
  macOS), Ctrl+click (Cmd+click) a URL to open it, save a pane's output to
  a text file, or record everything a session prints to a log file.
- **System tray** — opt in to keep running in the tray when the window is closed,
  with connections still live.
- **Dark & light themes** with a one-click toggle in the top bar, configurable
  terminal font and scrollback.
- **Connection logs** — the top bar's Logs button lists connects, drops and
  their causes, slow requests and stalls since launch, to copy into a bug
  report (never passwords or terminal content).
- **8 languages** — English, French, Spanish, German, Italian, Portuguese, Chinese, Japanese.
- **Signed updates** — check from About (or opt in to a check at startup), then
  Install & restart on Windows, macOS and the Linux AppImage.

## Security

- Local-only: no account, no cloud, no telemetry. The app connects only to the
  hosts you open, and all your data stays on your machine. It contacts the
  update server only when you check for updates, or at startup if you opt in.
- Passwords and passphrases live only in the OS keychain, never in config files
  or exports.
- Host keys are trusted on first use; a changed key blocks the connection until
  you explicitly accept it.
- With SSH agent auth, private keys never enter the app.
- X11 forwarding gives the server a fake cookie; your real X cookie never
  leaves your machine. Untrusted mode (`-X`) limits what remote programs can
  do to your display.
- Importing a devices file first lists any settings that act on your machine
  (agent or X11 forwarding, forwards that start on their own, local shell
  commands) or run commands on your servers, for you to confirm.
- Strict CSP, no remote content.

## Download

Windows, macOS (Intel and Apple Silicon) and Linux builds are on
[CrabNebula Cloud](https://web.crabnebula.cloud/that-one-tool/dasshboard/releases/)
and the [website](https://that-one-tool.github.io/dasshboard/).

On Linux you can also install the Flatpak, which then updates with `flatpak update`:

```sh
flatpak install --user https://that-one-tool.github.io/dasshboard/flatpak/dasshboard.flatpakref
```

The macOS app isn't notarized by Apple, so the first launch is blocked. Move
DaSSHboard to Applications, then either open it once and click **Open Anyway**
in System Settings → Privacy & Security, or run:

```sh
xattr -dr com.apple.quarantine /Applications/DaSSHboard.app
```

Because the app isn't signed with an Apple Developer ID, macOS asks again for
Keychain access to your saved passwords after each update. Serial ports are
the `/dev/cu.*` devices.

Your devices, profiles and settings are saved as JSON files in the app-config
directory (`%APPDATA%\com.dasshboard.app\` on Windows,
`~/Library/Application Support/com.dasshboard.app/` on macOS). These files
contain no secrets, so you can back them up safely.

## Development

Requires [Node.js](https://nodejs.org/) 24+, stable [Rust](https://rustup.rs/),
and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```sh
npm --prefix apps/desktop ci
npm run tauri dev     # run with hot-reload
npm run check         # typecheck, tests, fmt, clippy
npm run tauri build   # installers in apps/desktop/src-tauri/target/release/bundle/
```

The repo holds the [desktop app](apps/desktop/README.md) (Tauri 2 + TypeScript +
xterm.js) and the [website](apps/website/README.md).
Commits scoped `(site)` touch only the website and never cut a desktop release.

## License

[MIT](LICENSE)
