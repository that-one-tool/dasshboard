---
name: desktop-frontend
description: Module map and conventions of the DaSSHboard desktop frontend (apps/desktop/src, vanilla TypeScript). Use when finding, changing or adding frontend code: terminal panes, grid, tabs, dialogs, sidebar cards, styles, UI text, or IPC calls.
---

# Desktop frontend (`apps/desktop/src/`)

Vite + vanilla TypeScript (no framework), xterm.js. Vitest + happy-dom.
Test fakes and helpers go in `*.testing.ts`; mocks loaded by `vi.mock` factories
go in `*.mocks.testing.ts`, which therefore never imports the code under test.

## Wiring

- `main.ts` bootstraps. Later parts register with earlier parts (listeners),
  not with late-bound callbacks.
- `app/liveViews` lists the long-lived views. Config reloads and language
  changes go to these views.
- `devices/deviceCatalog` is the window's one device list, built in `main.ts`.
  Views read it and `subscribe` (`{devices, changedIds}`); they never fetch
  devices themselves. A view's device is deleted when the list lacks it. Device
  writes and config reloads call `refresh()` (one fetch at a time, coalesced; a
  failure keeps the last list and is reported once).
  A throwing listener is logged and skipped. `changedIds`: connection settings
  edited (`connectionSettings.ts`), or what a hop uses of the jump host's (one
  hop); a pane or the SFTP panel then shows `ui/settingsNotice` (Reconnect, only
  to that device), once connected.

## Modules

- `grid.ts`, `gridModel.ts` — the pane grid. Its parts in `grid/`: toolbar,
  splitters, `splitterDragger` (one splitter drag), `gridCells` (starting and
  tearing down cells), `gridSnapshot` (workspace snapshots), `paneFocus` (the
  focused pane).
- `terminal/` — terminal pane. `pane.ts` only renders and wires; its parts
  live in `pane/`: overlay, paste, host-key and auth-prompt dialogs, search
  bar, links, status chip, terminal view, output file, output recording. A pane
  that connects takes focus only as `pane/focusOnConnect` allows: no dialog
  open, and focus already in it, or nowhere while it is the grid's focused
  pane. `connection/terminalConnection`
  (DOM-free) owns the session: connect, disconnect, cancel, send, resize,
  dispose → `onChange`, `state()`; adopt/stale sessions (`sessionSlot`),
  user vs unexpected drop, reconnect budget. It talks to the backend through
  `connection/sessionsPort` (`ipcSessionsPort`; tests use a fake). Test its
  rules there, not through the DOM. `inputQueue` and `outputReader` keep input
  and output in order. A send late past 10 s stalls `inputQueue` (chip: Not
  responding; keys wait and go out in order if it answers); one that fails
  or hangs past 30 s stops input for good (chip asks to reconnect; later keys
  are dropped, a new session gets a new queue). `timeout` (`withTimeout`)
  bounds a read. Latency arrives in its own events, not as a status.
- `devices/` — device editor, validation, port-forward editor, import risks.
  `deviceManager` only wires its parts in `manager/`; `form/` reads, fills and
  builds the device dialog's form. `deviceCatalog` behind `devicesPort`
  (`ipcDevicesPort`; tests use `FakeDevicesPort`). A late answer checks
  `DeviceDialog.opening` before it touches the dialog.
- `tunnels/` — Tunnels sidebar card. `tunnelSupervisor` (DOM-free) runs
  start/stop, status, edits and reconnect, and emits "changed", with its parts
  `tunnelCalls` (backend calls queued per device, undone on failure),
  `tunnelLauncher` (opens a tunnel, handles the answer) and `deviceEdits`
  (what a new device list does to running tunnels);
  `tunnelsPanel` renders cards on it, passes clicks, and keeps each tunnel's
  latency (from its own events, updated in place, no redraw). Backend behind
  `tunnelsPort` (`ipcTunnelsPort`; tests use `FakeTunnelsPort` from
  `fakeTunnelsPort.testing.ts`).
- `sftp/` — Files panel (browser, transfer queue, bookmarks, edit in place).
  `sftpPanel` only wires its parts in `sftp/panel/` (`deviceChanges`: what a
  new device list means for the connection; `panelActions`: what each
  `data-action` control does). Open edits
  (`panel/panelEdits`) survive a lost link and upload after a reconnect (the
  backend reports a conflict when the device now points elsewhere);
  `sftp/recoveredEdits` tells at launch which ones were kept at quit.
  After every await in panel code, check that the device and directory are
  still the ones asked for (`PanelSession.isConnectedTo`,
  `DirectoryBrowser.isAt`) before applying the answer or a cleanup. An
  operation on the listing runs through `DirectoryBrowser.applyInPlace`
  (inside that class, `holdBusy`), never a bare `setBusy`; only
  `panelConnection` sets busy itself.
- `tabs/` — each tab keeps its `Grid` and sessions alive. `tabStrip`,
  `tabRename`: strip buttons and inline rename. `tabManager`'s parts: `tabList`
  (tab order, shown tab, profile links; no DOM), `tabElements` (strip and
  panels), `tabKeys` (keyboard shortcuts), `workspaceSaver` (debounced save of
  the tab set).
- `profiles/` — saved workspaces. `profileList` renders the sidebar list;
  `profileFiles` exports and imports profiles.
- `commandLibrary/` — Commands card and editor. A command goes to the focused
  pane, or to all connected panes during broadcast.
- `settings/` — settings dialog (`settingsDialog`: its behaviour;
  `settingsDialogTemplate`: its markup), theme toggle, known-hosts dialog,
  `logsDialog` (header button; `logsPanel` lists the backend's diagnostic log).
- `tray/` — sends translated tray labels to the backend.
- `updates/` — update check and install, About dialog badge.
- `layout/` — resizable sidebar and its collapsed bar.
- `ui/` — shared dialogs (`modalDialog`: their open/answer/close lifecycle;
  `sessionTeardown`: the close-live-sessions confirm),
  toasts, DOM helpers (`remToPx`), splitter, shortcut keys, dialog stack (only
  the newest dialog gets Escape/Enter). A new Enter/Escape handler of a text
  field checks `isImeKey` (`ui/dialogStack`) first.

## Styles

- `styles.css` (linked from `index.html`) only `@import`s the parts in
  `styles/`, one per feature or concern (tokens, buttons, dialog, sftp, …).
- Import order is cascade order: later parts win specificity ties. Keep a
  moved rule's relative order; `styles.test.ts` pins the list.

## Backend mirrors

- `ipc/` — typed `invoke` wrappers, one module per domain. Import them from the
  `ipc/index.ts` barrel. `frontendLog` puts frontend lines in the backend's
  diagnostic log (`logToBackend`, throttled `warnThrottled`); never terminal
  data. Each payload type equals its Rust `serde` struct
  (camelCase).
- Device validation and settings clamps mirror backend rules. Change both sides
  together.

## UI text

`i18n/` exports `t`/`tp`; `i18n/<locale>.ts` merges
`i18n/<locale>/{app,sidebar,files}.ts`. Adding text:
`apps/desktop/README.md` (Adding things).
