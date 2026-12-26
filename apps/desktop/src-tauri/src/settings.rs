//! App settings (`settings.json`): terminal appearance
//! (font size/family, dark/light theme) applied live to all terminals, plus the
//! id of the last-used profile, reloaded on start when no default profile is
//! set. Holds no secrets. Loads/saves with atomic writes and recovers from a
//! missing or corrupt file, like the device/profile stores.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::atomic_file;
use crate::error::AppError;
use crate::store_cell::StoreCell;

const SETTINGS_FILE: &str = "settings.json";
const CURRENT_VERSION: u32 = 1;

/// Font size is clamped to this range on save so a bad value can't make every
/// terminal unreadable.
const MIN_FONT_SIZE: u32 = 6;
const MAX_FONT_SIZE: u32 = 40;
const DEFAULT_FONT_SIZE: u32 = 14;
// User-facing default: the text font only. The bundled icon font is NOT stored
// here — the frontend injects it into the live render chain at terminal-creation
// time (see `withIconFont` in terminalSettings.ts), so icons work regardless of
// what font the user has saved or later picks.
const DEFAULT_FONT_FAMILY: &str = "\"Cascadia Mono\", Consolas, monospace";

/// Scrollback is clamped to this range on save so a hand-edited/stale value can't
/// make a terminal drop all history (below 0) or exhaust memory (absurdly high).
/// `0` is a valid setting (no scrollback); the default matches xterm.js's own.
const MIN_SCROLLBACK: u32 = 0;
const MAX_SCROLLBACK: u32 = 100_000;
const DEFAULT_SCROLLBACK: u32 = 1000;

/// SSH keepalive is clamped on save. Interval is seconds between pings; `0`
/// disables keepalive entirely. Count-max is the number of consecutive
/// unanswered pings tolerated before the connection is declared dead (russh
/// drops it, which then feeds auto-reconnect). Defaults preserve the historic
/// hard-coded 30 s cadence.
const MIN_KEEPALIVE_INTERVAL: u32 = 0;
const MAX_KEEPALIVE_INTERVAL: u32 = 3600;
const DEFAULT_KEEPALIVE_INTERVAL: u32 = 30;
const MIN_KEEPALIVE_COUNT_MAX: u32 = 1;
const MAX_KEEPALIVE_COUNT_MAX: u32 = 10;
const DEFAULT_KEEPALIVE_COUNT_MAX: u32 = 3;

/// The SFTP browser disconnects an idle (collapsed) connection after this many
/// minutes. `0` disables the idle timeout entirely (the connection then lives
/// until the panel is closed or the app quits). Clamped on save; the default
/// balances "still connected when you come back" against not leaking an SSH
/// session that has sat untouched for the afternoon.
const MIN_SFTP_IDLE_DISCONNECT_MINS: u32 = 0;
const MAX_SFTP_IDLE_DISCONNECT_MINS: u32 = 1440;
const DEFAULT_SFTP_IDLE_DISCONNECT_MINS: u32 = 10;

/// Which built-in xterm theme to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TerminalTheme {
    #[default]
    Dark,
    Light,
}

/// Terminal appearance settings, applied live to every terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSettings {
    pub font_size: u32,
    pub font_family: String,
    pub theme: TerminalTheme,
    /// Lines of scrollback xterm.js retains above the viewport. `#[serde(default)]`
    /// so a `settings.json` written before this field existed still loads.
    #[serde(default = "default_scrollback")]
    pub scrollback: u32,
}

fn default_scrollback() -> u32 {
    DEFAULT_SCROLLBACK
}

/// SSH keepalive settings, applied when a shell session or tunnel connects.
/// App-wide, not per-device. Serial and local-shell sessions
/// ignore these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepaliveSettings {
    /// Seconds between keepalive pings; `0` disables keepalive.
    pub interval_secs: u32,
    /// Consecutive unanswered pings before the connection is dropped.
    pub count_max: u32,
}

impl Default for KeepaliveSettings {
    fn default() -> Self {
        KeepaliveSettings {
            interval_secs: DEFAULT_KEEPALIVE_INTERVAL,
            count_max: DEFAULT_KEEPALIVE_COUNT_MAX,
        }
    }
}

/// SFTP file-browser behavior. App-wide, not per-device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpSettings {
    /// Minutes an idle (collapsed) SFTP connection lives before it is
    /// auto-disconnected; `0` disables the idle timeout. Enforced by the
    /// frontend (the backend keeps a connection until told to drop it).
    pub idle_disconnect_mins: u32,
    /// The command that opens a file for edit-in-place (`{file}` marks where
    /// the path goes, else it is appended); empty means the OS default app.
    /// See `editor.rs`.
    #[serde(default)]
    pub editor_command: String,
}

impl Default for SftpSettings {
    fn default() -> Self {
        SftpSettings {
            idle_disconnect_mins: DEFAULT_SFTP_IDLE_DISCONNECT_MINS,
            editor_command: String::new(),
        }
    }
}

/// Update-check behavior. Off by default: the app contacts the update server
/// only when the user asks (About → Check for updates) or opts in here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Check for a new version once, at app start.
    pub check_on_launch: bool,
}

/// System-tray behavior. Off by default: closing the window quits the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TraySettings {
    /// Closing the window hides it to the tray; live sessions keep running
    /// until Quit is chosen from the tray menu.
    pub close_to_tray: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        TerminalSettings {
            font_size: DEFAULT_FONT_SIZE,
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            theme: TerminalTheme::default(),
            scrollback: DEFAULT_SCROLLBACK,
        }
    }
}

/// The whole `settings.json` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub terminal: TerminalSettings,
    /// The id of the most recently loaded profile, reloaded on start when no
    /// default profile is set. `None` until a profile has been
    /// loaded at least once (a referenced profile that no longer exists is
    /// simply ignored on start).
    #[serde(default)]
    pub last_profile_id: Option<String>,
    /// UI language as a locale code (e.g. `"en"`, `"fr"`). `None` means "follow
    /// the operating system", which the frontend resolves at startup. The
    /// backend stores it verbatim and does not validate the code — the frontend
    /// owns the list of shipped locales and falls back to English for any it
    /// doesn't recognize.
    #[serde(default)]
    pub language: Option<String>,
    /// SSH keepalive cadence + dead-peer threshold. `#[serde(default)]` so a
    /// `settings.json` written before this group existed still loads.
    #[serde(default)]
    pub keepalive: KeepaliveSettings,
    /// SFTP browser behavior. `#[serde(default)]` so a `settings.json` written
    /// before this group existed still loads.
    #[serde(default)]
    pub sftp: SftpSettings,
    /// Update-check behavior. `#[serde(default)]` so a `settings.json` written
    /// before this group existed still loads (with the launch check off).
    #[serde(default)]
    pub updates: UpdateSettings,
    /// System-tray behavior. `#[serde(default)]` so a `settings.json` written
    /// before this group existed still loads (with close-to-tray off).
    #[serde(default)]
    pub tray: TraySettings,
}

fn default_version() -> u32 {
    CURRENT_VERSION
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: CURRENT_VERSION,
            terminal: TerminalSettings::default(),
            last_profile_id: None,
            language: None,
            keepalive: KeepaliveSettings::default(),
            sftp: SftpSettings::default(),
            updates: UpdateSettings::default(),
            tray: TraySettings::default(),
        }
    }
}

impl Settings {
    /// Clamp/sanitize incoming settings so a bad value can't be persisted:
    /// font size into `[MIN_FONT_SIZE, MAX_FONT_SIZE]`, empty font family back to
    /// the default. Called on every save.
    fn sanitized(mut self) -> Self {
        self.version = CURRENT_VERSION;
        self.terminal.font_size = self.terminal.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.terminal.scrollback = self
            .terminal
            .scrollback
            .clamp(MIN_SCROLLBACK, MAX_SCROLLBACK);
        if self.terminal.font_family.trim().is_empty() {
            self.terminal.font_family = DEFAULT_FONT_FAMILY.to_string();
        }
        self.keepalive.interval_secs = self
            .keepalive
            .interval_secs
            .clamp(MIN_KEEPALIVE_INTERVAL, MAX_KEEPALIVE_INTERVAL);
        self.keepalive.count_max = self
            .keepalive
            .count_max
            .clamp(MIN_KEEPALIVE_COUNT_MAX, MAX_KEEPALIVE_COUNT_MAX);
        self.sftp.idle_disconnect_mins = self
            .sftp
            .idle_disconnect_mins
            .clamp(MIN_SFTP_IDLE_DISCONNECT_MINS, MAX_SFTP_IDLE_DISCONNECT_MINS);
        self.sftp.editor_command = self.sftp.editor_command.trim().to_string();
        self
    }
}

pub struct SettingsStore {
    dir: PathBuf,
    settings: StoreCell<Settings>,
}

impl SettingsStore {
    /// Loads `dir/settings.json`. Never panics or errors: a missing file yields
    /// defaults (created on first save); a corrupt one is backed up to
    /// `settings.json.corrupt-<unix-seconds>`; an unreadable one is not saved
    /// over until it can be read.
    pub fn load(dir: PathBuf) -> Self {
        let settings = StoreCell::from_read(Self::read_from_disk(&dir), Settings::default());
        SettingsStore { dir, settings }
    }

    /// Re-reads `settings.json` from disk, replacing the in-memory settings.
    /// Lets a second running app instance pick up terminal appearance another
    /// instance changed (see `reload_config`). Same recovery semantics as
    /// [`load`](Self::load): a missing file yields defaults and a corrupt file
    /// is backed up and defaults are used; an unreadable one keeps the current
    /// settings.
    pub fn reload(&self) {
        let turn = self.settings.begin_write();
        if let Some(settings) = Self::read_from_disk(&self.dir) {
            turn.commit(settings);
        }
    }

    /// The read shared by `load`, `reload` and saving (see
    /// [`atomic_file::reread_recovering`]); `None` when unreadable. The `map`
    /// sanitizes, so a hand-edited or stale file can't persist a bad value.
    fn read_from_disk(dir: &Path) -> Option<Settings> {
        atomic_file::reread_recovering::<Settings, _>(
            dir,
            SETTINGS_FILE,
            Settings::sanitized,
            Settings::default,
        )
    }

    /// The current settings (`get_settings`).
    pub fn get(&self) -> Settings {
        self.settings.get()
    }

    /// Replace the settings wholesale, sanitizing first, and persist atomically
    /// (`save_settings`). Returns the stored (sanitized) settings.
    pub fn save(&self, settings: Settings) -> Result<Settings, AppError> {
        // Persist-then-commit (mirrors `DeviceStore::upsert`).
        let sanitized = settings.sanitized();
        let reread = || Self::read_from_disk(&self.dir);
        let turn = self.settings.begin_loaded_write(SETTINGS_FILE, reread)?;
        self.persist(&sanitized)?;
        turn.commit(sanitized.clone());
        Ok(sanitized)
    }

    /// Atomically persists the settings (see [`atomic_file::write_json`]).
    /// `Settings` carries its own `version` field, so it is written directly
    /// rather than inside a separate on-disk envelope.
    fn persist(&self, settings: &Settings) -> Result<(), AppError> {
        atomic_file::write_json(&self.dir, SETTINGS_FILE, settings)
    }
}

#[cfg(test)]
mod tests;
