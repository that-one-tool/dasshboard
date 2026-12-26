/**
 * @vitest-environment happy-dom
 *
 * `SettingsController`'s settings dialog: live apply and save, close to tray,
 * tabs and the language choices.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { Settings } from "../ipc";

vi.mock("../ipc", () => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
}));

import { getSettings, saveSettings } from "../ipc";
import { applyDomTranslations, setLocale } from "../i18n";
import { fakeGrid, flush, makeController, settings } from "./settingsController.testing";

beforeEach(() => {
  document.body.innerHTML = '<button id="theme-btn"></button><button id="settings-btn"></button>';
  vi.mocked(getSettings).mockReset();
  vi.mocked(saveSettings).mockReset();
});

describe("SettingsController live-apply round trip", () => {
  it("clamps an out-of-range font size before applying it live or saving it", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const fontSizeInput = document.querySelector<HTMLInputElement>(".settings-font-size");
    if (!fontSizeInput) throw new Error("unreachable");

    fontSizeInput.value = "999";
    fontSizeInput.dispatchEvent(new Event("change"));
    await flush();

    expect(g.applyTerminalSettings).toHaveBeenCalledWith(expect.objectContaining({ fontSize: 40 }));
    expect(g.applyTerminalSettings).not.toHaveBeenCalledWith(expect.objectContaining({ fontSize: 999 }));
    expect(vi.mocked(saveSettings).mock.calls[0]?.[0].terminal.fontSize).toBe(40);
    expect(fontSizeInput.value).toBe("40");
    expect(controller.terminalSettings().fontSize).toBe(40);
  });

  // A number is committed on blur or Enter; Escape closed the dialog without
  // either, dropping what was typed.
  it("keeps a value still being typed when Escape closes the dialog", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    const fontSizeInput = document.querySelector<HTMLInputElement>(".settings-font-size");
    if (!fontSizeInput) throw new Error("unreachable");
    fontSizeInput.value = "20";
    fontSizeInput.dispatchEvent(new Event("input", { bubbles: true }));

    fontSizeInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flush();

    expect(document.querySelector(".settings-font-size")).toBeNull();
    expect(vi.mocked(saveSettings).mock.calls[0]?.[0].terminal.fontSize).toBe(20);
  });

  it("doesn't save anything on Escape when nothing was typed", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    document
      .querySelector(".settings-font-size")
      ?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flush();

    expect(saveSettings).not.toHaveBeenCalled();
  });

  it("adopts and live-applies the value the backend actually stored", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => ({
      ...s,
      terminal: { ...s.terminal, fontSize: 18 },
    }));

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    const fontSizeInput = document.querySelector<HTMLInputElement>(".settings-font-size");
    if (!fontSizeInput) throw new Error("unreachable");

    fontSizeInput.value = "20";
    fontSizeInput.dispatchEvent(new Event("change"));
    await flush();

    expect(g.applyTerminalSettings).toHaveBeenLastCalledWith(expect.objectContaining({ fontSize: 18 }));
    expect(fontSizeInput.value).toBe("18");
  });

  it("never sends a negative number to the backend", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    for (const field of [".settings-scrollback", ".settings-keepalive-interval", ".settings-keepalive-count", ".settings-sftp-idle"]) {
      const input = document.querySelector<HTMLInputElement>(field);
      if (!input) throw new Error(`missing ${field}`);
      input.value = "-5";
      input.dispatchEvent(new Event("change"));
      await flush();
    }

    const saved = vi.mocked(saveSettings).mock.calls.at(-1)?.[0];
    expect(saved?.terminal.scrollback).toBe(0);
    expect(saved?.keepalive).toEqual({ intervalSecs: 0, countMax: 1 });
    expect(saved?.sftp.idleDisconnectMins).toBe(0);
  });

  it("saves the editor command without touching the idle timeout", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => ({
      ...s,
      sftp: { ...s.sftp, editorCommand: s.sftp.editorCommand.trim() },
    }));
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    const input = document.querySelector<HTMLInputElement>(".settings-sftp-editor");
    if (!input) throw new Error("missing editor field");
    expect(input.value).toBe("");

    input.value = "  code --new-window ";
    input.dispatchEvent(new Event("change"));
    await flush();

    const saved = vi.mocked(saveSettings).mock.calls.at(-1)?.[0];
    expect(saved?.sftp).toEqual({ idleDisconnectMins: 10, editorCommand: "  code --new-window " });
    expect(controller.sftpSettings().editorCommand).toBe("code --new-window");
    expect(input.value).toBe("code --new-window");
  });

  it("keeps the editor command when the idle timeout changes", async () => {
    vi.mocked(getSettings).mockResolvedValue(
      settings({ sftp: { idleDisconnectMins: 10, editorCommand: "gedit" } }),
    );
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    const idle = document.querySelector<HTMLInputElement>(".settings-sftp-idle");
    if (!idle) throw new Error("missing idle field");

    idle.value = "3";
    idle.dispatchEvent(new Event("change"));
    await flush();

    const saved = vi.mocked(saveSettings).mock.calls.at(-1)?.[0];
    expect(saved?.sftp).toEqual({ idleDisconnectMins: 3, editorCommand: "gedit" });
  });

  it("keeps the current font size when the field is non-numeric", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(
      settings({
        terminal: { fontSize: 16, fontFamily: "Consolas", theme: "dark", scrollback: 1000 },
      }),
    );
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const fontSizeInput = document.querySelector<HTMLInputElement>(".settings-font-size");
    if (!fontSizeInput) throw new Error("unreachable");

    fontSizeInput.value = "not-a-number";
    fontSizeInput.dispatchEvent(new Event("change"));
    await flush();

    expect(g.applyTerminalSettings).toHaveBeenCalledWith(
      expect.objectContaining({ fontSize: 16 }),
    );
  });
});

describe("SettingsController close to tray", () => {
  it("reflects the setting in the dialog checkbox and persists a toggle", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const box = document.querySelector<HTMLInputElement>(".settings-close-to-tray");
    expect(box?.checked).toBe(false);
    if (!box) throw new Error("unreachable");
    box.checked = true;
    box.dispatchEvent(new Event("change"));
    await flush();

    expect(vi.mocked(saveSettings).mock.calls[0]?.[0]).toEqual(
      expect.objectContaining({ tray: { closeToTray: true } }),
    );
  });

  it("unticks the box and reports an error when the tray is unavailable", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    // The backend stores close-to-tray as off when it can't build the icon.
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => ({
      ...s,
      tray: { closeToTray: false },
    }));
    const onError = vi.fn();
    const controller = makeController(vi.fn(), onError);
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const box = document.querySelector<HTMLInputElement>(".settings-close-to-tray");
    if (!box) throw new Error("unreachable");
    box.checked = true;
    box.dispatchEvent(new Event("change"));
    await flush();

    expect(box.checked).toBe(false);
    expect(onError).toHaveBeenCalledWith("The system tray isn't available on this desktop.");
  });

  it("checks the box when the setting is stored on", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings({ tray: { closeToTray: true } }));
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    expect(document.querySelector<HTMLInputElement>(".settings-close-to-tray")?.checked).toBe(true);
  });
});

describe("SettingsController dialog tabs", () => {
  async function openDialog() {
    vi.mocked(getSettings).mockResolvedValue(settings());
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
  }

  /** The field classes a panel holds, in document order. */
  function fieldsIn(panel: string): string[] {
    const root = document.querySelector(`.settings-dialog [data-panel="${panel}"]`);
    return [...(root?.querySelectorAll<HTMLElement>("input, select") ?? [])].map((el) => el.className);
  }

  it("opens on General: language, font, font size, scrollback, update check, then close to tray", async () => {
    await openDialog();
    expect(fieldsIn("general")).toEqual([
      "settings-language",
      "settings-font-family",
      "settings-font-size",
      "settings-scrollback",
      "settings-check-updates",
      "settings-close-to-tray",
    ]);
    expect(document.querySelector<HTMLElement>('[data-panel="general"]')?.hidden).toBe(false);
    expect(document.querySelector<HTMLElement>('[data-panel="connections"]')?.hidden).toBe(true);
  });

  it("puts the connection settings in the Connections tab", async () => {
    await openDialog();
    expect(fieldsIn("connections")).toEqual([
      "settings-keepalive-interval",
      "settings-keepalive-count",
      "settings-sftp-idle",
      "settings-sftp-editor",
    ]);

    document.querySelector<HTMLButtonElement>('[data-tab="connections"]')?.click();

    expect(document.querySelector<HTMLElement>('[data-panel="connections"]')?.hidden).toBe(false);
    expect(document.querySelector<HTMLElement>('[data-panel="general"]')?.hidden).toBe(true);
  });
});

describe("SettingsController live language switch", () => {
  const text = (selector: string): string | undefined =>
    document.querySelector(`.settings-dialog ${selector}`)?.textContent?.trim();

  async function openAndPick(language: string) {
    vi.mocked(getSettings).mockResolvedValue(settings({ language: "en" }));
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    const select = document.querySelector<HTMLSelectElement>(".settings-language");
    if (!select) throw new Error("unreachable");
    select.value = language;
    select.dispatchEvent(new Event("change"));
    await flush();
    return select;
  }

  it("re-translates the open dialog as soon as a language is picked", async () => {
    try {
      const select = await openAndPick("fr");

      expect(text("h2")).toBe("Paramètres");
      expect(text('[data-tab="general"]')).toBe("Général");
      expect(text('[data-tab="connections"]')).toBe("Connexions");
      expect(text(".form-field span")).toBe("Langue");
      expect(text(".form-hint")).toBe("Lignes d'historique conservées par terminal (0–100000).");
      expect(text(".form-group-checkbox label")).toBe("Rechercher les mises à jour au démarrage");
      expect(text('[data-action="close"]')).toBe("Fermer");
      // Named in the OS language (English in the tests), not the picked one.
      expect(text('.settings-language option[value=""]')).toBe("System default");
      // The controls themselves survive: same element, choice kept, checkbox intact.
      expect(select.isConnected).toBe(true);
      expect(select.value).toBe("fr");
      expect(document.querySelector(".settings-check-updates")).not.toBeNull();
    } finally {
      setLocale("en");
    }
  });

  it("stops listening once the dialog is closed", async () => {
    try {
      await openAndPick("fr");
      document.querySelector<HTMLButtonElement>('.settings-dialog [data-action="close"]')?.click();
      expect(() => setLocale("de")).not.toThrow();
      expect(document.querySelector(".settings-dialog")).toBeNull();
    } finally {
      setLocale("en");
    }
  });
});

describe("the system language entry", () => {
  function systemOption(): HTMLOptionElement | null {
    return document.querySelector<HTMLOptionElement>('.settings-language option[value=""]');
  }

  async function openWithOsLanguages(languages: string[]): Promise<void> {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(languages);
    vi.mocked(getSettings).mockResolvedValue(settings({ language: "fr" }));
    await makeController(vi.fn(), vi.fn()).init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
  }

  afterEach(() => {
    vi.restoreAllMocks();
    setLocale("en");
  });

  it("is named in the OS language, and stays so when the UI language changes", async () => {
    await openWithOsLanguages(["de-DE"]);
    expect(systemOption()?.textContent).toBe("Systemsprache");

    setLocale("ja");
    applyDomTranslations(document);

    expect(systemOption()?.textContent).toBe("Systemsprache");
  });

  it("tells screen readers each entry's language", async () => {
    await openWithOsLanguages(["de-DE"]);
    const langs = [...document.querySelectorAll<HTMLOptionElement>(".settings-language option")].map((o) => [
      o.value,
      o.lang,
    ]);
    expect(langs).toEqual([
      ["", "de"],
      ["en", "en"],
      ["fr", "fr"],
      ["es", "es"],
      ["de", "de"],
      ["it", "it"],
      ["pt", "pt"],
      ["zh", "zh"],
      ["ja", "ja"],
    ]);
  });

  it("is in English when the app doesn't ship the OS language", async () => {
    await openWithOsLanguages(["ko-KR"]);
    expect(systemOption()?.textContent).toBe("System default");
  });
});
