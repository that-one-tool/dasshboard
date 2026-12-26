/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Settings } from "../ipc";
import { openSettingsDialog, type SettingsEditor } from "./settingsDialog";
import { flush, settings } from "./settingsController.testing";

/** Stores what it is given; `sanitize` stands for what the backend changes. */
function fakeEditor(sanitize: (next: Settings) => Settings = (next) => next) {
  let stored = settings();
  const store = async (change: Partial<Settings>): Promise<void> => {
    stored = sanitize({ ...stored, ...change });
  };
  return {
    current: () => stored,
    applyTerminal: vi.fn((terminal) => store({ terminal })),
    applyKeepalive: vi.fn((keepalive) => store({ keepalive })),
    applySftp: vi.fn((sftp) => store({ sftp })),
    applyLanguage: vi.fn((value: string) => store({ language: value || null })),
    applyCheckOnLaunch: vi.fn((checkOnLaunch) => store({ updates: { checkOnLaunch } })),
    applyCloseToTray: vi.fn((closeToTray) => store({ tray: { closeToTray } })),
  } satisfies SettingsEditor;
}

function field(selector: string): HTMLInputElement {
  const input = document.querySelector<HTMLInputElement>(selector);
  if (!input) throw new Error(`missing ${selector}`);
  return input;
}

async function change(selector: string, value: string): Promise<void> {
  field(selector).value = value;
  field(selector).dispatchEvent(new Event("change"));
  await flush();
}

beforeEach(() => {
  document.body.innerHTML = '<button id="opener"></button>';
});

describe("openSettingsDialog", () => {
  it("clamps a value out of range", async () => {
    const editor = fakeEditor();
    openSettingsDialog(editor);
    await change(".settings-keepalive-count", "99");
    expect(editor.applyKeepalive).toHaveBeenCalledWith({ intervalSecs: 30, countMax: 10 });
    expect(field(".settings-keepalive-count").value).toBe("10");
  });

  it("keeps the current value for a non-number", async () => {
    const editor = fakeEditor();
    openSettingsDialog(editor);
    await change(".settings-sftp-idle", "");
    expect(editor.applySftp).toHaveBeenCalledWith({ idleDisconnectMins: 10, editorCommand: "" });
    expect(field(".settings-sftp-idle").value).toBe("10");
  });

  it("shows the stored value after the save, but leaves the font family as typed", async () => {
    const editor = fakeEditor((next) => ({
      ...next,
      terminal: { ...next.terminal, scrollback: 500, fontFamily: "monospace" },
    }));
    openSettingsDialog(editor);
    await change(".settings-font-family", "Fira");
    expect(field(".settings-scrollback").value).toBe("500");
    expect(field(".settings-font-family").value).toBe("Fira");
  });

  it("commits the field being typed in when Escape closes it", () => {
    const editor = fakeEditor();
    openSettingsDialog(editor);
    const fontSize = field(".settings-font-size");
    fontSize.value = "20";
    fontSize.dispatchEvent(new Event("input", { bubbles: true }));
    fontSize.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(editor.applyTerminal).toHaveBeenCalledWith(expect.objectContaining({ fontSize: 20 }));
    expect(document.querySelector(".settings-dialog")).toBeNull();
  });

  it.each(['[data-action="close"]', ".dialog-overlay"])("returns the focus when %s closes it", (selector) => {
    const opener = field("#opener");
    opener.focus();
    openSettingsDialog(fakeEditor());
    expect(document.activeElement).toBe(field(".settings-language"));
    field(selector).click();
    expect(document.activeElement).toBe(opener);
  });
});
