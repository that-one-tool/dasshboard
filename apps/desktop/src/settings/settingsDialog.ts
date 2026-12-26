/**
 * The settings dialog: shows the stored settings, passes each change to its
 * `SettingsEditor`, and handles closing and focus.
 */

import type {
  KeepaliveSettings,
  Settings,
  SftpSettings,
  TerminalSettings,
} from "../ipc";
import { wireSettingsTabs } from "./settingsTabs";
import { settingsDialogHtml } from "./settingsDialogTemplate";
import {
  FONT_SIZE,
  KEEPALIVE_COUNT,
  KEEPALIVE_INTERVAL,
  SCROLLBACK,
  SFTP_IDLE_MINS,
  parseBounded,
} from "./settingsBounds";
import { applyDomTranslations, onLocaleChange } from "../i18n";
import { requireEl } from "../ui/dom";

/** What the dialog may read and change. Each apply* resolves after its save. */
export interface SettingsEditor {
  current(): Settings;
  applyTerminal(terminal: TerminalSettings): Promise<void>;
  applyKeepalive(keepalive: KeepaliveSettings): Promise<void>;
  applySftp(sftp: SftpSettings): Promise<void>;
  applyLanguage(value: string): Promise<void>; // "" follows the system
  applyCheckOnLaunch(checkOnLaunch: boolean): Promise<void>;
  applyCloseToTray(closeToTray: boolean): Promise<void>;
}

interface TerminalFields {
  fontSize: HTMLInputElement;
  fontFamily: HTMLInputElement;
  scrollback: HTMLInputElement;
}

interface KeepaliveFields {
  interval: HTMLInputElement;
  count: HTMLInputElement;
}

export function openSettingsDialog(editor: SettingsEditor): void {
  const root = createDialogRoot();
  wireLanguage(root, editor);
  wireTerminalFields(root, editor);
  wireKeepaliveFields(root, editor);
  wireSftpIdle(root, editor);
  wireEditorCommand(root, editor);
  wireUpdateCheckbox(root, editor);
  wireTrayCheckbox(root, editor);
  wireSettingsTabs(root);
  showDialog(root);
}

function createDialogRoot(): HTMLElement {
  const root = document.createElement("div");
  root.className = "dialog settings-dialog";
  root.setAttribute("role", "dialog");
  root.setAttribute("aria-modal", "true");
  root.setAttribute("aria-labelledby", "settings-title");
  root.innerHTML = settingsDialogHtml();
  return root;
}

/** Reflects the *stored* language (null/unsupported ⇒ "System default"), not
 * the resolved one, so the picker shows what the user chose. */
function wireLanguage(root: HTMLElement, editor: SettingsEditor): void {
  const language = requireEl<HTMLSelectElement>(root, ".settings-language");
  language.value = editor.current().language ?? "";
  language.addEventListener("change", () => void editor.applyLanguage(language.value));
}

/** Live-apply on every change, clamped into range (see `settingsBounds`); a
 * non-numeric field keeps the current value. The stored (sanitized) values
 * are reflected back into the fields. */
function wireTerminalFields(root: HTMLElement, editor: SettingsEditor): void {
  const fields: TerminalFields = {
    fontSize: requireEl(root, ".settings-font-size"),
    fontFamily: requireEl(root, ".settings-font-family"),
    scrollback: requireEl(root, ".settings-scrollback"),
  };
  showTerminalNumbers(fields, editor.current().terminal);
  fields.fontFamily.value = editor.current().terminal.fontFamily;
  const apply = async (): Promise<void> => {
    await editor.applyTerminal(readTerminal(fields, editor.current().terminal));
    showTerminalNumbers(fields, editor.current().terminal);
  };
  for (const field of Object.values(fields)) field.addEventListener("change", () => void apply());
}

function readTerminal(fields: TerminalFields, current: TerminalSettings): TerminalSettings {
  return {
    fontSize: parseBounded(fields.fontSize.value, current.fontSize, FONT_SIZE),
    fontFamily: fields.fontFamily.value,
    scrollback: parseBounded(fields.scrollback.value, current.scrollback, SCROLLBACK),
    theme: current.theme,
  };
}

function showTerminalNumbers(fields: TerminalFields, terminal: TerminalSettings): void {
  fields.fontSize.value = String(terminal.fontSize);
  fields.scrollback.value = String(terminal.scrollback);
}

/** Keepalive doesn't affect live terminals (it applies to connections opened
 * afterwards), so it only needs to be persisted — clamped, and reflected back. */
function wireKeepaliveFields(root: HTMLElement, editor: SettingsEditor): void {
  const fields: KeepaliveFields = {
    interval: requireEl(root, ".settings-keepalive-interval"),
    count: requireEl(root, ".settings-keepalive-count"),
  };
  showKeepalive(fields, editor.current().keepalive);
  const apply = async (): Promise<void> => {
    await editor.applyKeepalive(readKeepalive(fields, editor.current().keepalive));
    showKeepalive(fields, editor.current().keepalive);
  };
  for (const field of Object.values(fields)) field.addEventListener("change", () => void apply());
}

function readKeepalive(fields: KeepaliveFields, current: KeepaliveSettings): KeepaliveSettings {
  return {
    intervalSecs: parseBounded(fields.interval.value, current.intervalSecs, KEEPALIVE_INTERVAL),
    countMax: parseBounded(fields.count.value, current.countMax, KEEPALIVE_COUNT),
  };
}

function showKeepalive(fields: KeepaliveFields, keepalive: KeepaliveSettings): void {
  fields.interval.value = String(keepalive.intervalSecs);
  fields.count.value = String(keepalive.countMax);
}

/** SFTP idle-disconnect: clamped, and reflected back. */
function wireSftpIdle(root: HTMLElement, editor: SettingsEditor): void {
  const input = requireEl<HTMLInputElement>(root, ".settings-sftp-idle");
  const show = (): void => {
    input.value = String(editor.current().sftp.idleDisconnectMins);
  };
  show();
  const apply = async (): Promise<void> => {
    const current = editor.current().sftp;
    const idleDisconnectMins = parseBounded(input.value, current.idleDisconnectMins, SFTP_IDLE_MINS);
    await editor.applySftp({ ...current, idleDisconnectMins });
    show();
  };
  input.addEventListener("change", () => void apply());
}

/** The edit-in-place editor command: saved as typed, shown as stored (the
 * backend trims it). */
function wireEditorCommand(root: HTMLElement, editor: SettingsEditor): void {
  const input = requireEl<HTMLInputElement>(root, ".settings-sftp-editor");
  input.value = editor.current().sftp.editorCommand;
  input.addEventListener("change", async () => {
    await editor.applySftp({ ...editor.current().sftp, editorCommand: input.value });
    input.value = editor.current().sftp.editorCommand;
  });
}

/** Reflects and persists the opt-in launch update check. */
function wireUpdateCheckbox(root: HTMLElement, editor: SettingsEditor): void {
  const box = requireEl<HTMLInputElement>(root, ".settings-check-updates");
  box.checked = editor.current().updates.checkOnLaunch;
  box.addEventListener("change", () => void editor.applyCheckOnLaunch(box.checked));
}

/** Reflects and persists the opt-in close-to-tray (the backend shows or
 * hides the tray icon on save). */
function wireTrayCheckbox(root: HTMLElement, editor: SettingsEditor): void {
  const box = requireEl<HTMLInputElement>(root, ".settings-close-to-tray");
  box.checked = editor.current().tray.closeToTray;
  box.addEventListener("change", async () => {
    await editor.applyCloseToTray(box.checked);
    box.checked = editor.current().tray.closeToTray;
  });
}

function showDialog(root: HTMLElement): void {
  // Re-translate the open dialog the moment the language changes (its
  // strings carry `data-i18n` keys), rather than only on the next open.
  const stopRetranslating = onLocaleChange(() => applyDomTranslations(root));
  const previouslyFocused = document.activeElement;
  const commitPendingEdit = trackPendingEdit(root);
  wireDismiss(root, () => {
    commitPendingEdit();
    stopRetranslating();
    root.remove();
    restoreFocus(previouslyFocused);
  });
  document.body.appendChild(root);
  requireEl<HTMLElement>(root, ".settings-language").focus();
}

function wireDismiss(root: HTMLElement, close: () => void): void {
  root.addEventListener("click", (e) => {
    if (isDismissTarget(e.target)) close();
  });
  root.addEventListener("keydown", (e) => {
    if (e.key === "Escape") close();
  });
}

function isDismissTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.dataset.action === "close" || target.classList.contains("dialog-overlay");
}

function restoreFocus(element: Element | null): void {
  if (element instanceof HTMLElement && element.isConnected) element.focus();
}

/** Fields save on `change`, which fires on blur or Enter; closing the dialog
 * with Escape does neither. Returns a function that commits the field typed
 * into but not yet committed, if any. */
function trackPendingEdit(root: HTMLElement): () => void {
  let pending: EventTarget | null = null;
  root.addEventListener("input", (e) => (pending = e.target));
  root.addEventListener("change", () => (pending = null));
  return () => pending?.dispatchEvent(new Event("change", { bubbles: true }));
}
