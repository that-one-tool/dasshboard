/** The `./ipc` mock shared by the `Grid` tests. */

import { vi } from "vitest";
import type { SessionStatusEvent } from "./ipc";

export const connectMock = vi.fn(
  async (_deviceId: string, _cols?: number, _rows?: number, _ch?: unknown): Promise<string> =>
    "sess-1",
);

export const ipcMock = {
  listDevices: vi.fn(async () => [
    { id: "dev-1", name: "A", host: "h", port: 22, username: "u", auth: { method: "password" } },
    { id: "dev-2", name: "B", host: "h", port: 22, username: "u", auth: { method: "password" } },
  ]),
  // The pane-chosen session id is dropped: these tests key off the device.
  connect: (_sessionId: string, deviceId: string, cols: number, rows: number, ch: unknown) =>
    connectMock(deviceId, cols, rows, ch),
  disconnect: vi.fn(async () => {}),
  writeStdin: vi.fn(async () => {}),
  writeStdinBinary: vi.fn(async () => {}),
  resizePty: vi.fn(async () => {}),
  readOutput: vi.fn(() => new Promise(() => {})),
  onSessionStatus: vi.fn(
    async (_handler: (e: SessionStatusEvent) => void) => () => {},
  ),
  onSessionLatency: vi.fn(async () => () => {}),
  onRecordingFailed: vi.fn(async () => () => {}),
};
