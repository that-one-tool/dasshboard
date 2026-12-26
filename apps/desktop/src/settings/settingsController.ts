/**
 * Settings controller: loads `settings.json`, owns the current
 * in-memory settings, opens the settings dialog, applies terminal appearance
 * live to every pane, and persists the id of the last-used profile. Thin glue
 * over the settings IPC; the pure bits (theme mapping, defaults) live in
 * `../terminal/terminalSettings`. Terminal appearance is pushed to the
 * listeners registered with `onTerminalSettingsChange` (`main.ts` fans it
 * across every tab's grid) rather than a direct `Grid` reference, so it stays
 * correct as the active tab changes.
 */

import {
  getSettings,
  saveSettings,
  type KeepaliveSettings,
  type Settings,
  type SftpSettings,
  type TerminalSettings,
} from "../ipc";
import { DEFAULT_TERMINAL_SETTINGS } from "../terminal/terminalSettings";
import { renderThemeToggle } from "./themeToggle";
import { openSettingsDialog, type SettingsEditor } from "./settingsDialog";
import { applyDomTranslations, resolveLocale, setLocale, t } from "../i18n";
import { getErrorMessage } from "../ui/errorMessage";

export interface SettingsControllerOptions {
  onError: (message: string) => void;
}

/** Matches the backend `KeepaliveSettings` defaults. */
export const DEFAULT_KEEPALIVE_SETTINGS = {
  intervalSecs: 30,
  countMax: 3,
} as const;

/** Matches the backend `SftpSettings` defaults. */
export const DEFAULT_SFTP_SETTINGS = {
  idleDisconnectMins: 10,
  editorCommand: "",
} as const;

const FALLBACK_SETTINGS: Settings = {
  version: 1,
  terminal: DEFAULT_TERMINAL_SETTINGS,
  lastProfileId: null,
  language: null,
  keepalive: { ...DEFAULT_KEEPALIVE_SETTINGS },
  sftp: { ...DEFAULT_SFTP_SETTINGS },
  updates: { checkOnLaunch: false },
  tray: { closeToTray: false },
};

export class SettingsController {
  private readonly terminalListeners: ((settings: TerminalSettings) => void)[] = [];
  private readonly sftpListeners: ((settings: SftpSettings) => void)[] = [];
  private onError: (message: string) => void;
  private settings: Settings = FALLBACK_SETTINGS;
  private saving: Promise<void> = Promise.resolve();

  constructor(options: SettingsControllerOptions) {
    this.onError = options.onError;
  }

  /** Terminal appearance changed: apply it to the live terminals. */
  onTerminalSettingsChange(listener: (settings: TerminalSettings) => void): void {
    this.terminalListeners.push(listener);
  }

  /** SFTP behavior changed (e.g. the idle timeout the Files panel re-arms with). */
  onSftpSettingsChange(listener: (settings: SftpSettings) => void): void {
    this.sftpListeners.push(listener);
  }

  private applyTerminalSettings(settings: TerminalSettings): void {
    for (const listener of this.terminalListeners) listener(settings);
  }

  private notifySftpSettings(settings: SftpSettings): void {
    for (const listener of this.sftpListeners) listener(settings);
  }

  /** Loads persisted settings and wires the toolbar/header settings button. */
  async init(): Promise<void> {
    try {
      this.settings = await getSettings();
    } catch (err) {
      this.settings = FALLBACK_SETTINGS;
      this.onError(getErrorMessage(err));
    }
    // Apply the app-wide appearance (light/dark) before anything paints, so the
    // chrome never flashes the wrong theme. Shares the terminal's theme setting.
    this.applyAppTheme(this.settings.terminal.theme);
    // Resolve and apply the UI language before any other surface renders (this
    // runs first in `initApp`): a stored language wins, else the OS locale, else
    // English. `applyDomTranslations` translates the static `index.html` chrome;
    // views built afterwards read the now-current locale directly.
    setLocale(resolveLocale(this.settings.language));
    applyDomTranslations(document);
    document
      .querySelector<HTMLButtonElement>("#settings-btn")
      ?.addEventListener("click", () => openSettingsDialog(this.createEditor()));
    document
      .querySelector<HTMLButtonElement>("#theme-btn")
      ?.addEventListener("click", () => void this.toggleTheme());
  }

  /**
   * Re-reads settings from disk and applies terminal appearance live, without
   * writing anything back. Used by the config-reload path (multi-instance
   * sync): another running instance may have changed the font/theme, so adopt
   * whatever is now on disk. Deliberately does NOT persist — it only reflects
   * disk truth — so it can never clobber another instance's just-saved value.
   * It takes its turn with the saves: read during one, disk could still hold
   * the value before it.
   */
  reloadFromDisk(): Promise<void> {
    this.saving = this.saving.then(() => this.reloadNow());
    return this.saving;
  }

  private async reloadNow(): Promise<void> {
    const before = this.settings;
    try {
      const fresh = await getSettings();
      // A change made meanwhile wins: its save, queued behind, persists it.
      if (this.settings !== before) return;
      this.adoptFromDisk(fresh);
    } catch (err) {
      this.onError(getErrorMessage(err));
    }
  }

  private adoptFromDisk(fresh: Settings): void {
    this.settings = fresh;
    this.applyAppTheme(fresh.terminal.theme);
    this.applyTerminalSettings(fresh.terminal);
    this.notifySftpSettings(fresh.sftp);
    // Another instance may have changed the language; adopt it. `setLocale`
    // is a no-op when unchanged, and otherwise notifies the locale listeners
    // (wired in `main.ts`) to re-render every view.
    setLocale(resolveLocale(fresh.language));
  }

  /** Current terminal appearance — read by panes when they create a terminal. */
  terminalSettings(): TerminalSettings {
    return this.settings.terminal;
  }

  /** Current SFTP browser behavior — read by the SFTP panel when it arms its
   * idle-disconnect timer. */
  sftpSettings(): SftpSettings {
    return this.settings.sftp;
  }

  /** Whether the user opted in to an update check at app start. */
  checkUpdatesOnLaunch(): boolean {
    return this.settings.updates.checkOnLaunch;
  }

  /** The persisted id of the last-used profile, if any (for app-start restore). */
  lastProfileId(): string | null {
    return this.settings.lastProfileId;
  }

  /**
   * Persist the id of the profile currently loaded into the workspace,
   * so it can be reloaded on the next start when no default profile is set.
   * Skips the write when the id is unchanged, so re-rendering the profile list
   * doesn't rewrite `settings.json` needlessly.
   */
  async persistLastProfileId(profileId: string | null): Promise<void> {
    if (this.settings.lastProfileId === profileId) return;
    this.settings = { ...this.settings, lastProfileId: profileId };
    await this.save();
  }

  private async applyTerminal(terminal: TerminalSettings): Promise<void> {
    this.settings = { ...this.settings, terminal };
    this.applyAppTheme(terminal.theme); // switch the chrome light/dark live
    this.applyTerminalSettings(terminal); // live to existing terminals
    await this.save();
    // The backend may sanitize further (e.g. an empty font family); keep live
    // terminals on what was actually stored.
    const stored = this.settings.terminal;
    if (!sameTerminalSettings(stored, terminal)) this.applyTerminalSettings(stored);
  }

  /**
   * Reflect the appearance choice onto the whole UI by toggling `data-theme` on
   * <html> (the CSS token layer keys light overrides off it). The terminal theme
   * and the chrome theme are one setting, so the app never looks half-lit.
   */
  private applyAppTheme(theme: TerminalSettings["theme"]): void {
    document.documentElement.dataset.theme = theme === "light" ? "light" : "dark";
    const toggle = document.querySelector<HTMLElement>("#theme-btn");
    if (toggle) renderThemeToggle(toggle, theme);
  }

  /** The header toggle: flip dark ⇄ light, live and persisted. */
  private async toggleTheme(): Promise<void> {
    const theme = this.settings.terminal.theme === "dark" ? "light" : "dark";
    await this.applyTerminal({ ...this.settings.terminal, theme });
  }

  private async applySftp(sftp: SftpSettings): Promise<void> {
    this.settings = { ...this.settings, sftp };
    this.notifySftpSettings(sftp);
    await this.save();
  }

  /**
   * Apply a language choice from the settings picker: `""` clears the stored
   * language back to "follow the OS", any other value stores that locale code.
   * `setLocale` re-resolves and, if the effective locale changed, notifies the
   * locale listeners (wired in `main.ts`) so every view re-renders live; the
   * choice is then persisted.
   */
  private async applyLanguage(value: string): Promise<void> {
    const language = value === "" ? null : value;
    this.settings = { ...this.settings, language };
    setLocale(resolveLocale(language));
    await this.save();
  }

  /** Saves one at a time, in order, each sending the settings current when
   * it starts, so an older save can't land after a newer one. */
  private save(): Promise<void> {
    this.saving = this.saving.then(() => this.saveNow());
    return this.saving;
  }

  private async saveNow(): Promise<void> {
    const sent = this.settings;
    try {
      // The backend sanitizes (clamps font size, defaults empty family) and
      // returns the stored value — adopt it so the UI reflects reality, unless
      // a newer change came in meanwhile (its own save follows).
      const stored = await saveSettings(sent);
      if (this.settings === sent) this.settings = stored;
    } catch (err) {
      this.onError(getErrorMessage(err));
    }
  }

  private async applyKeepalive(keepalive: KeepaliveSettings): Promise<void> {
    this.settings = { ...this.settings, keepalive };
    await this.save();
  }

  private applyCheckOnLaunch(checkOnLaunch: boolean): Promise<void> {
    this.settings = { ...this.settings, updates: { checkOnLaunch } };
    return this.save();
  }

  /** The backend stores the setting as off when it can't build the tray icon;
   * say why. */
  private async applyCloseToTray(closeToTray: boolean): Promise<void> {
    this.settings = { ...this.settings, tray: { closeToTray } };
    await this.save();
    if (closeToTray && !this.settings.tray.closeToTray) this.onError(t("settings.tray.unavailable"));
  }

  /** What the settings dialog may read and change. */
  private createEditor(): SettingsEditor {
    return {
      current: () => this.settings,
      applyTerminal: (terminal) => this.applyTerminal(terminal),
      applyKeepalive: (keepalive) => this.applyKeepalive(keepalive),
      applySftp: (sftp) => this.applySftp(sftp),
      applyLanguage: (value) => this.applyLanguage(value),
      applyCheckOnLaunch: (checkOnLaunch) => this.applyCheckOnLaunch(checkOnLaunch),
      applyCloseToTray: (closeToTray) => this.applyCloseToTray(closeToTray),
    };
  }
}

function sameTerminalSettings(a: TerminalSettings, b: TerminalSettings): boolean {
  return (
    a.fontSize === b.fontSize &&
    a.fontFamily === b.fontFamily &&
    a.scrollback === b.scrollback &&
    a.theme === b.theme
  );
}
