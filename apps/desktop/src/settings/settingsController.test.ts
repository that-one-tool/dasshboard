/**
 * @vitest-environment happy-dom
 *
 * Unit tests for `SettingsController` (previously no colocated test).
 * `../ipc` is mocked; terminal appearance reaches the listener registered
 * with `onTerminalSettingsChange` (in the app, `main.ts` fans it across every
 * tab's grid), so the tests register a plain spy.
 *
 * Covers: settings load + fallback on failure, the `persistLastProfileId`
 * skip-if-unchanged optimization, the theme toggle and save ordering.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Settings } from "../ipc";

vi.mock("../ipc", () => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
}));

import { SettingsController } from "./settingsController";
import { getSettings, saveSettings } from "../ipc";
import { fakeGrid, flush, makeController, settings } from "./settingsController.testing";

beforeEach(() => {
  document.body.innerHTML = '<button id="theme-btn"></button><button id="settings-btn"></button>';
  vi.mocked(getSettings).mockReset();
  vi.mocked(saveSettings).mockReset();
});

describe("SettingsController.init", () => {
  it("loads persisted settings and exposes them via terminalSettings()", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(
      settings({
        terminal: { fontSize: 20, fontFamily: "Fira Code", theme: "light", scrollback: 5000 },
      }),
    );

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();

    expect(controller.terminalSettings()).toEqual({
      fontSize: 20,
      fontFamily: "Fira Code",
      theme: "light",
      scrollback: 5000,
    });
  });

  it("falls back to defaults and reports the error when getSettings rejects", async () => {
    const g = fakeGrid();
    const onError = vi.fn();
    vi.mocked(getSettings).mockRejectedValue({ code: "Io", message: "disk error" });

    const controller = makeController(g.applyTerminalSettings, onError);
    await controller.init();

    expect(onError).toHaveBeenCalledWith("disk error");
    expect(controller.terminalSettings()).toEqual({
      fontSize: 14,
      fontFamily: '"Cascadia Mono", Consolas, monospace',
      theme: "dark",
      scrollback: 1000,
    });
    expect(controller.lastProfileId()).toBeNull();
  });

  it("wires the settings button to open the dialog", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings());

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();

    expect(document.querySelector(".settings-dialog")).toBeNull();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    expect(document.querySelector(".settings-dialog")).not.toBeNull();
  });

  it("names the dialog by its title and links the update checkbox to its hint", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const dialog = document.querySelector(".settings-dialog");
    const titleId = dialog?.getAttribute("aria-labelledby") ?? "";
    expect(document.getElementById(titleId)?.textContent).toBe("Settings");
    const box = document.querySelector(".settings-check-updates");
    const hintId = box?.getAttribute("aria-describedby") ?? "";
    expect(document.getElementById(hintId)?.textContent).toContain("update server");
  });

  it("puts the fields in a scroll body between the fixed header and footer", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const body = document.querySelector(".settings-content > .settings-body");
    expect(body).not.toBeNull();
    expect(body?.querySelector(".settings-font-size")).toBeInstanceOf(HTMLElement);
    expect(body?.querySelector(".settings-check-updates")).toBeInstanceOf(HTMLElement);
    expect(document.querySelector(".settings-content > .dialog-header")).not.toBeNull();
    expect(document.querySelector(".settings-content > .form-actions")).not.toBeNull();
  });
});

describe("SettingsController.persistLastProfileId", () => {
  it("skips the save when the id is unchanged", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings({ lastProfileId: null }));

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();

    await controller.persistLastProfileId(null);

    expect(saveSettings).not.toHaveBeenCalled();
    expect(controller.lastProfileId()).toBeNull();
  });

  it("saves when the id changes, then skips a repeat of the new id", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings({ lastProfileId: null }));
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();

    await controller.persistLastProfileId("profile-1");
    expect(saveSettings).toHaveBeenCalledTimes(1);
    expect(vi.mocked(saveSettings).mock.calls[0]?.[0]).toEqual(
      expect.objectContaining({ lastProfileId: "profile-1" }),
    );
    expect(controller.lastProfileId()).toBe("profile-1");

    // Same id again: the optimization must skip a redundant write.
    await controller.persistLastProfileId("profile-1");
    expect(saveSettings).toHaveBeenCalledTimes(1);
  });

  it("saves again when the id changes a second time", async () => {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(settings({ lastProfileId: null }));
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);

    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();

    await controller.persistLastProfileId("profile-1");
    await controller.persistLastProfileId("profile-2");

    expect(saveSettings).toHaveBeenCalledTimes(2);
    expect(controller.lastProfileId()).toBe("profile-2");
  });
});

describe("SettingsController update check on launch", () => {
  it("exposes the stored opt-in", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings({ updates: { checkOnLaunch: true } }));
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    expect(controller.checkUpdatesOnLaunch()).toBe(true);
  });

  it("is off when settings fail to load", async () => {
    vi.mocked(getSettings).mockRejectedValue({ code: "Io", message: "disk error" });
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    expect(controller.checkUpdatesOnLaunch()).toBe(false);
  });

  it("reflects the setting in the dialog checkbox and persists a toggle", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(vi.fn(), vi.fn());
    await controller.init();
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();

    const box = document.querySelector<HTMLInputElement>(".settings-check-updates");
    expect(box?.checked).toBe(false);
    if (!box) throw new Error("unreachable");
    box.checked = true;
    box.dispatchEvent(new Event("change"));
    await flush();

    expect(vi.mocked(saveSettings).mock.calls[0]?.[0]).toEqual(
      expect.objectContaining({ updates: { checkOnLaunch: true } }),
    );
    expect(controller.checkUpdatesOnLaunch()).toBe(true);
  });
});

describe("SettingsController theme toggle", () => {
  async function initWith(theme: "dark" | "light") {
    const g = fakeGrid();
    vi.mocked(getSettings).mockResolvedValue(
      settings({ terminal: { fontSize: 14, fontFamily: "Consolas", theme, scrollback: 1000 } }),
    );
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(g.applyTerminalSettings, vi.fn());
    await controller.init();
    const button = document.querySelector<HTMLButtonElement>("#theme-btn");
    if (!button) throw new Error("unreachable");
    return { g, controller, button };
  }

  it("renders the button for the loaded theme", async () => {
    const { button } = await initWith("dark");
    expect(button.getAttribute("aria-label")).toBe("Switch to light theme");
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("switches dark to light live, persists it, and flips the button", async () => {
    const { g, controller, button } = await initWith("dark");

    button.click();
    await flush();

    expect(document.documentElement.dataset.theme).toBe("light");
    expect(g.applyTerminalSettings).toHaveBeenCalledWith(expect.objectContaining({ theme: "light" }));
    expect(vi.mocked(saveSettings).mock.calls[0]?.[0]).toEqual(
      expect.objectContaining({ terminal: expect.objectContaining({ theme: "light", fontSize: 14 }) }),
    );
    expect(controller.terminalSettings().theme).toBe("light");
    expect(button.getAttribute("aria-label")).toBe("Switch to dark theme");
  });

  it("switches light back to dark", async () => {
    const { button } = await initWith("light");
    button.click();
    await flush();
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(button.getAttribute("aria-label")).toBe("Switch to light theme");
  });

  it("follows a theme another instance saved", async () => {
    const { button, controller } = await initWith("dark");
    vi.mocked(getSettings).mockResolvedValue(
      settings({ terminal: { fontSize: 14, fontFamily: "Consolas", theme: "light", scrollback: 1000 } }),
    );
    await controller.reloadFromDisk();
    expect(button.getAttribute("aria-label")).toBe("Switch to dark theme");
  });

  it("is no longer part of the Settings dialog", async () => {
    await initWith("dark");
    document.querySelector<HTMLButtonElement>("#settings-btn")?.click();
    expect(document.querySelector(".settings-dialog")).not.toBeNull();
    expect(document.querySelector(".settings-theme")).toBeNull();
  });
});

describe("SettingsController listeners", () => {
  it("passes settings another instance saved to every registered listener", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings());
    const controller = new SettingsController({ onError: vi.fn() });
    const terminalListeners = [vi.fn(), vi.fn()];
    const onSftp = vi.fn();
    terminalListeners.forEach((listener) => controller.onTerminalSettingsChange(listener));
    controller.onSftpSettingsChange(onSftp);
    await controller.init();
    vi.mocked(getSettings).mockResolvedValue(settings({ sftp: { idleDisconnectMins: 3, editorCommand: "" } }));

    await controller.reloadFromDisk();

    for (const listener of terminalListeners) expect(listener).toHaveBeenCalledOnce();
    expect(onSftp).toHaveBeenCalledWith({ idleDisconnectMins: 3, editorCommand: "" });
  });
});

describe("SettingsController concurrent saves", () => {
  it("sends one save at a time, the later one with every change, and keeps the newest choice", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings({ lastProfileId: null }));
    const replies: Array<() => void> = [];
    vi.mocked(saveSettings).mockImplementation(
      (s: Settings) => new Promise<Settings>((resolve) => replies.push(() => resolve(s))),
    );
    const controller = makeController(fakeGrid().applyTerminalSettings, vi.fn());
    await controller.init();

    const first = controller.persistLastProfileId("profile-1");
    const second = controller.persistLastProfileId("profile-2");
    await flush();
    expect(saveSettings).toHaveBeenCalledTimes(1);

    replies[0]?.();
    await flush();
    expect(controller.lastProfileId()).toBe("profile-2");
    expect(saveSettings).toHaveBeenCalledTimes(2);
    expect(vi.mocked(saveSettings).mock.calls[1]?.[0].lastProfileId).toBe("profile-2");
    replies[1]?.();
    await Promise.all([first, second]);
    expect(controller.lastProfileId()).toBe("profile-2");
  });
});

describe("SettingsController reload during a save", () => {
  it("reads disk only after the save in flight, so the saved choice stays", async () => {
    let disk = settings({ lastProfileId: null });
    vi.mocked(getSettings).mockImplementation(async () => disk);
    let reply = (): void => {};
    vi.mocked(saveSettings).mockImplementation(
      (s: Settings) =>
        new Promise<Settings>((resolve) => {
          reply = () => {
            disk = s;
            resolve(s);
          };
        }),
    );
    const controller = makeController(fakeGrid().applyTerminalSettings, vi.fn());
    await controller.init();

    const saving = controller.persistLastProfileId("profile-1");
    await flush();
    const reloading = controller.reloadFromDisk();
    await flush();
    reply();
    await Promise.all([saving, reloading]);

    expect(controller.lastProfileId()).toBe("profile-1");
  });

  it("keeps a change made while the reload reads disk", async () => {
    vi.mocked(getSettings).mockResolvedValue(settings({ lastProfileId: null }));
    vi.mocked(saveSettings).mockImplementation(async (s: Settings) => s);
    const controller = makeController(fakeGrid().applyTerminalSettings, vi.fn());
    await controller.init();
    let read = (): void => {};
    vi.mocked(getSettings).mockImplementation(
      () => new Promise<Settings>((resolve) => (read = () => resolve(settings({ lastProfileId: null })))),
    );

    const reloading = controller.reloadFromDisk();
    await flush();
    const saving = controller.persistLastProfileId("profile-2");
    read();
    await Promise.all([reloading, saving]);

    expect(controller.lastProfileId()).toBe("profile-2");
    expect(vi.mocked(saveSettings).mock.lastCall?.[0].lastProfileId).toBe("profile-2");
  });
});
