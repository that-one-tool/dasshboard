/** Mock objects shared by the `TerminalPane` test files. */

import { vi } from "vitest";
import type { RecordingFailedEvent, SessionStatusEvent } from "../ipc";

const device = {
  id: "dev-1",
  name: "NAS",
  kind: "ssh" as const,
  host: "10.0.0.1",
  port: 22,
  username: "admin",
  auth: { method: "password" as const },
  forwards: [],
  tunnelAutoStart: false,
  proxyJump: null,
  forwardAgent: false,
  x11Forwarding: "off" as const,
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

export const h = {
  device,
  sessionId: "sess-1",
  statusHandler: null as ((event: SessionStatusEvent) => void) | null,
  recordingFailedHandler: null as ((event: RecordingFailedEvent) => void) | null,
};

export const ipcMock = {
  logToBackend: vi.fn(),
  warnThrottled: vi.fn(),
  listDevices: vi.fn(async () => [h.device]),
  connect: vi.fn(async () => h.sessionId),
  disconnect: vi.fn(async () => {}),
  writeStdin: vi.fn(async () => {}),
  writeStdinBinary: vi.fn(async () => {}),
  resizePty: vi.fn(async () => {}),
  saveTextFile: vi.fn(async () => {}),
  // No output unless a test scripts some.
  readOutput: vi.fn(() => new Promise(() => {})),
  onSessionStatus: vi.fn(async (handler: (e: SessionStatusEvent) => void) => {
    h.statusHandler = handler;
    return () => {};
  }),
  onSessionLatency: vi.fn(async () => () => {}),
  startRecording: vi.fn(async () => {}),
  stopRecording: vi.fn(async () => {}),
  onRecordingFailed: vi.fn(async (handler: (e: RecordingFailedEvent) => void) => {
    h.recordingFailedHandler = handler;
    return () => {};
  }),
};

export const confirmMock = vi.fn(async () => false);
export const pickTextSavePathMock = vi.fn(async (): Promise<string | null> => "/home/me/out.txt");
export const pickLogSavePathMock = vi.fn(async (): Promise<string | null> => "/home/me/rec.log");
export const showToastMock = vi.fn();
export const openUrlMock = vi.fn(async () => {});

export const confirmModuleMock = { confirm: confirmMock };
export const fileDialogMock = {
  pickTextSavePath: pickTextSavePathMock,
  pickLogSavePath: pickLogSavePathMock,
};
export const toastMock = { showToast: showToastMock };
export const openerMock = { openUrl: openUrlMock };
