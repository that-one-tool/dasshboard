/** The device stays locked for as long as an auto-reconnect may still use it. */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

vi.mock("../../ipc", () => ({ logToBackend: vi.fn(), warnThrottled: vi.fn() }));

import { TerminalConnection, type ConnectionHost } from "./terminalConnection";
import { FakeSessions, FakeTerminal } from "./fakeSessionsPort.testing";
import { MAX_RECONNECT_ATTEMPTS } from "../reconnect";

describe("TerminalConnection device lock", () => {
  let backend: FakeSessions;
  let device: string | null;
  let connection: TerminalConnection;

  beforeEach(async () => {
    vi.useFakeTimers();
    backend = new FakeSessions();
    device = "dev-1";
    const host: ConnectionHost = {
      deviceId: () => device,
      autoReconnectEnabled: () => true,
      deviceName: () => "NAS",
      recordTo: () => undefined,
      openTerminal: () => new FakeTerminal(),
      onAttempt: () => {},
      onError: () => {},
      onChange: () => {},
    };
    connection = new TerminalConnection(backend, host);
    await connection.listen();
    const opening = connection.connect("dev-1");
    backend.last().resolve();
    await opening;
    backend.status("s1", "connected");
    backend.status("s1", "disconnected");
  });

  afterEach(() => vi.useRealTimers());

  const isLocked = (): boolean => connection.state().locked;

  it("is locked through the backoff wait and the retry, until it succeeds", async () => {
    expect(isLocked()).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(isLocked()).toBe(true);
    backend.last().resolve();
    await vi.advanceTimersByTimeAsync(0);
    backend.status("s2", "connected");
    expect(connection.inputSessionId()).toBe("s2");
    backend.status("s2", "exited");
    expect(isLocked()).toBe(false);
    expect(connection.inputSessionId()).toBeNull();
  });

  it("unlocks on Cancel", () => {
    connection.cancel();
    expect(isLocked()).toBe(false);
  });

  it("unlocks once the retries run out", async () => {
    for (let attempt = 0; attempt < MAX_RECONNECT_ATTEMPTS; attempt++) {
      expect(isLocked()).toBe(true);
      await vi.advanceTimersByTimeAsync(8000);
      backend.last().reject(new Error("unreachable"));
      await vi.advanceTimersByTimeAsync(0);
    }
    expect(isLocked()).toBe(false);
  });

  it("unlocks when the device is deleted", () => {
    device = null;
    connection.abandon();
    expect(isLocked()).toBe(false);
  });
});
