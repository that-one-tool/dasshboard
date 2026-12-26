# DaSSHboard desktop

This is the desktop app: [Tauri 2](https://tauri.app/) with a Rust backend, and a
vanilla TypeScript + Vite frontend (no framework) that renders terminals with
[xterm.js](https://xtermjs.org/). It targets Windows, macOS and Linux.

## Getting started

Prerequisites:

- [Node.js](https://nodejs.org/) 24+
- [Rust](https://rustup.rs/) 1.90 or newer, stable (MSVC toolchain on Windows); `rust-version` in `src-tauri/Cargo.toml`
- The [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS
  (WebView2 and MSVC build tools on Windows; webkit2gtk and related packages on
  Linux)

You don't need a system NASM install: `aws-lc-rs` uses its `prebuilt-nasm` feature.

```sh
npm ci
npm run tauri dev     # full app with hot-reload
npm run dev           # Vite frontend only, without the backend
npm run check         # the gate: file sizes, tsc, ESLint, Vitest + coverage, cargo fmt --check, cargo test, clippy -D warnings
npm run coverage      # Vitest with coverage (HTML report in coverage/)
npm run tauri build   # installers in src-tauri/target/release/bundle/ (NSIS + MSI, .app + dmg, or deb + rpm)
```

From the repo root, `npm run tauri dev` and `npm run check` delegate here.

## Architecture

```
src/  (TypeScript UI)  ──invoke──▶  src-tauri/src/commands/    ──▶  domain modules
                       ◀──events──  session_status, host_key_prompt,
                                    host_key_prompt_closed, tunnel_status,
                                    sftp_progress, sftp_edit_changed,
                                    config_changed
```

- **Frontend (`src/`)**: one folder per feature: `terminal/`, `devices/`, `tabs/`,
  `tunnels/`, `sftp/`, `profiles/`, `settings/`, `i18n/`, plus `ui/` for shared
  widgets. `grid.ts` holds the pane grid and `main.ts` wires everything together.
- **IPC (`src/ipc/`)**: typed wrappers for every command and event, one module per domain behind the `ipc/index.ts` barrel. Payload
  types mirror the Rust `serde` structs and are camelCase on the wire.
- **Backend (`src-tauri/src/`)**: `commands/` holds the handlers, one file per domain
  (registered in `lib.rs`), and each concern has its own module:
    - `ssh`: the connect, auth and host-key path over `russh`, shared by
      `session` (SSH shells), `tunnel`, `sftp` and `agent`; `tunnel`'s dynamic forwards speak SOCKS
      via `socks`, and its remote forwards route the server's connections
      through `remote_forward`.
    - `sftp_edit` and `editor`: edit in place. A private copy in the app cache
      dir (`sftp-edit/<id>/`, swept at startup after 24 h), watched for saves
      and uploaded back over the original, opened with the editor command from
      settings or a text editor (never the file's own default action).
    - `serial` and `local_shell`: plug into the same `SessionSink`/`SessionStatus`
      seam as SSH shells.
    - `*_store`: JSON stores built on `atomic_file` (atomic writes, recovery from
      corrupt files).
    - `secret`: the OS keychain.

The `desktop-frontend` and `desktop-backend` skills in `.claude/skills/` describe
the layout module by module.

## Testing

- **Frontend**: Vitest, with happy-dom for the DOM tests. Tests sit next to
  the code as `*.test.ts`; a large one is split by topic
  (`pane.paste.test.ts`), with shared mocks and helpers beside it in
  `*.mocks.testing.ts` and `*.testing.ts`.
- **Backend**: unit tests sit at the bottom of their module, or in
  `<module>/tests.rs` when the file would otherwise exceed 20,000 bytes.
  `src-tauri/tests/ssh_it/`, `sftp_it/`, `latency_it.rs` and `endings_it.rs`
  run integration tests against an in-process `russh` server, so you don't need
  Docker or an SSH daemon.
  `abandoned_connect_it.rs` connects to a server that goes silent.
- The serial byte pump is tested against an in-memory pipe, so you don't need a
  COM port. Local-shell tests spawn a real `cmd.exe` or `/bin/sh`.
- **Ratchets**: source files stay at most 20,000 bytes, without exceptions
  (`scripts/check-file-sizes.mjs`); split a larger one by responsibility. ESLint caps functions at complexity 3 and 20 lines; older
  violations are frozen in `eslint-suppressions.json` (shrink it with
  `npx eslint . --prune-suppressions` after a fix). Clippy's limits live in
  `src-tauri/clippy.toml`, and the coverage floor in `vite.config.ts`: lower
  the limits and raise the floor as code improves, never the reverse.
- **CI**: `desktop-check.yml` runs the whole gate on Linux, and clippy and
  `cargo test` on macOS and Windows, for each pull request and before each
  release. Warnings are errors there, so a helper or import used only by
  `cfg(unix)` tests must be `cfg(unix)` itself.

## Adding things

- **A backend command**: add the handler in its `commands/<domain>.rs`, register it in
  `lib.rs`, add a typed wrapper in its `ipc/<domain>.ts`, and keep the payload types in sync
  on both sides. A command that writes files, uses the keychain or starts a process is
  `async` and runs that work through `commands/blocking.rs`: a sync command runs on the
  main thread, which on Linux carries every IPC reply.
- **UI text**: add the key to the fitting part of `i18n/en/` (`app`; `sidebar` for
  devices, validation, forwards, profiles, commands and tunnels; `files` for
  SFTP), then translate it in the same part of the other seven locales. English
  stays the source of truth, which types the keys.

## Data

The app stores its data in the Tauri app-config directory
(`%APPDATA%\com.dasshboard.app\` on Windows,
`~/Library/Application Support/com.dasshboard.app/` on macOS,
`~/.config/com.dasshboard.app/` on Linux,
`~/.var/app/io.github.that_one_tool.DaSSHboard/config/com.dasshboard.app/` in
the Flatpak):

| File                   | Contents                                                                  |
| ---------------------- | ------------------------------------------------------------------------- |
| `devices.json`         | Saved devices (never secrets)                                             |
| `profiles.json`        | Profiles (one or more tabs each) and the default profile id               |
| `settings.json`        | Terminal appearance, language, keepalive, SFTP idle timeout and editor command, last profile, update check on launch, close to tray |
| `known_hosts.json`     | Trusted host keys (TOFU), and `resetAt` when it replaced a damaged file (unknown hosts warn until dismissed in Trusted hosts) |
| `sftp_bookmarks.json`  | SFTP bookmarks for each device                                            |
| `commands.json`        | The command library (name, command, whether it runs with Enter)           |
| `workspace_state.json` | Open tabs, Files panel and side-menu widths, side menu collapsed, tunnels left running/stopped, collapsed device sections. Shared by all running instances but not synced between them: the last save wins |

None of these files is overwritten while it can't be read. Edited remote files
not uploaded when the app closed are kept in `recovered-edits` in the app data
directory (`%APPDATA%\com.dasshboard.app\` on Windows,
`~/Library/Application Support/com.dasshboard.app/` on macOS,
`~/.local/share/com.dasshboard.app/` on Linux,
`~/.var/app/io.github.that_one_tool.DaSSHboard/data/com.dasshboard.app/` in the
Flatpak). One that could not be moved there stays in the app cache folder
(`sftp-edit/`) until a later launch can move it; it is never swept.

When another running instance changes `devices.json`, `profiles.json`,
`settings.json`, `known_hosts.json`, `sftp_bookmarks.json` or `commands.json`, a file watcher
reloads them. Passwords and passphrases are stored only in the OS keychain, under the
service `DaSSHboard` and keyed by device id. The backend never sends them back
to the frontend.

## Releasing

A push to `main` that touches `apps/desktop/**` runs `desktop-release.yml`. It
builds on Windows, Linux and macOS (separate Intel and Apple Silicon builds)
and publishes to CrabNebula Cloud when the commit
is a `feat`, `fix` or `perf`, a breaking change, or a `Release vX.Y.Z` commit.
`.github/scripts/release-gate.sh` makes that decision. Before a release, bump
the version in `package.json`, `src-tauri/tauri.conf.json` and
`src-tauri/Cargo.toml`. CI fails if the three don't match.

CI signs the updater artifacts with `TAURI_SIGNING_PRIVATE_KEY`, and
CrabNebula serves them at the `plugins.updater` endpoints in `tauri.conf.json`.
The first endpoint asks for the installed bundle type (so an MSI install gets
the MSI); the second is the fallback for bundles CrabNebula has no entry for.
`requireSignedVersion` makes the app reject a signature that doesn't carry the
release version, which `@tauri-apps/cli` writes from 2.11.5 on, so keep the CLI
at 2.11.5 or later. The app checks for updates only on demand (About) or at
startup when the user opts in. The NSIS/MSI installers, the macOS `.app` and
the Linux AppImage install updates in place; `.deb`/`.rpm` installs only get a
link to the download page, and the Flatpak points to `flatpak update`.

## Flatpak

`flatpak/` holds the manifest, `.desktop` file and metainfo of the Flatpak
(app id `io.github.that_one_tool.DaSSHboard`). It differs from the Tauri
identifier (`com.dasshboard.app`) on purpose: Flatpak forbids hyphens in
`that-one-tool` and Tauri forbids underscores, and changing the Tauri identifier
would move every existing install's config folder. `flatpak/build-repo.sh` repackages
a release `.deb` on the GNOME runtime into a signed OSTree repo plus the
`dasshboard.flatpakref`/`.flatpakrepo` files. In `desktop-release.yml` the
`flatpak` job runs it with the `FLATPAK_GPG_PRIVATE_KEY` secret (a dedicated,
passphrase-less key), and `flatpak-upload` attaches the result to the GitHub
release as `dasshboard-flatpak.tar.gz`. `site-deploy` unpacks the newest one into
the website, which serves it at `https://that-one-tool.github.io/dasshboard/flatpak/`.
There is one commit per release; the repo keeps no history.

To try a local build (needs `flatpak-builder` or the `org.flatpak.Builder`
Flatpak; no GPG key means an unsigned repo):

```sh
npm run tauri build -- --bundles deb --no-sign   # the updater key lives only in CI
flatpak/build-repo.sh src-tauri/target/release/bundle/deb/*.deb ~/.cache/dasshboard-flatpak/out
flatpak --user remote-add --no-gpg-verify dasshboard-local ~/.cache/dasshboard-flatpak/out/repo
flatpak --user install dasshboard-local io.github.that_one_tool.DaSSHboard
```

Inside the sandbox, local shells run on the host through `flatpak-spawn --host`.
The PTY must not become the sandbox side's controlling terminal, so the host
shell can claim it (`set_controlling_tty(false)`); otherwise it gets no job
control or resize signals. The tray icon image goes to `$XDG_RUNTIME_DIR/app/<id>`,
the only runtime directory the host's panel can read.

On Linux (all bundles, not just the Flatpak) the app sets
`__NV_DISABLE_EXPLICIT_SYNC=1` at startup, unless already set: without it
WebKitGTK on NVIDIA under Wayland dies with "Error 71 (Protocol error)". Under
Wayland it also doesn't save or restore the window size and position
(`wayland.rs`). The
window-state plugin restores a physical size before the window is on a screen,
so on a scaled screen the window doubled every launch, until GDK's buffer size
overflowed and the app segfaulted. Maximized and fullscreen are still remembered.

The window's app_id (and X11 WM_CLASS) is the `.desktop` file name: the Flatpak
id in the sandbox, else `DaSSHboard` (the bundler names the `.deb`/`.rpm` file
after `productName`; `src-tauri/linux/app.desktop` is its template). KDE takes
the window icon from that file; a mismatch shows the generic Wayland icon.

macOS builds are ad-hoc signed (`bundle.macOS.signingIdentity: "-"`), not
Developer ID signed or notarized, so Gatekeeper blocks the first launch of a
downloaded copy; the root README tells users how to clear it. An ad-hoc
signature changes with every build, so after an update macOS asks again for
Keychain access to saved secrets.

On macOS the app replaces Tauri's default menu bar (`app_menu.rs`) to drop
Close Window, so Cmd+W closes a tab instead; quitting (Cmd+Q) closes sessions
from the `RunEvent::Exit` handler, since it skips `CloseRequested`. The default
local shell runs as a login shell (`-l`) with a UTF-8 `LANG` fallback, like
Terminal.app, because a Finder-launched app gets launchd's bare environment.
