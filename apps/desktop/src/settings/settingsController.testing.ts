/** Shared helpers and the settings fixture of the `SettingsController` tests. */

import { vi } from "vitest";
import type { Settings, TerminalSettings } from "../ipc";
import { SettingsController } from "./settingsController";

export function makeController(
  applyTerminalSettings: (s: TerminalSettings) => void,
  onError: (message: string) => void,
): SettingsController {
  const controller = new SettingsController({ onError });
  controller.onTerminalSettingsChange(applyTerminalSettings);
  return controller;
}

export function fakeGrid(): {
  applyTerminalSettings: ReturnType<typeof vi.fn<(s: TerminalSettings) => void>>;
} {
  return { applyTerminalSettings: vi.fn<(s: TerminalSettings) => void>() };
}

export function settings(overrides: Partial<Settings> = {}): Settings {
  return {
    version: 1,
    terminal: { fontSize: 14, fontFamily: "Consolas", theme: "dark", scrollback: 1000 },
    lastProfileId: null,
    language: null,
    keepalive: { intervalSecs: 30, countMax: 3 },
    sftp: { idleDisconnectMins: 10, editorCommand: "" },
    updates: { checkOnLaunch: false },
    tray: { closeToTray: false },
    ...overrides,
  };
}

export async function flush(): Promise<void> {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}
