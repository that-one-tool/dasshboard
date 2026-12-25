import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

vi.mock("../../ipc", () => ({ logToBackend: vi.fn(), warnThrottled: vi.fn() }));

import { TerminalConnection, type ConnectionHost } from "./terminalConnection";
import { FakeSessions, FakeTerminal } from "./fakeSessionsPort.testing";

describe("TerminalConnection latency", () => {
  let backend: FakeSessions;
  let onChange: ReturnType<typeof vi.fn<() => void>>;
  let host: ConnectionHost;
  let connection: TerminalConnection;

  beforeEach(async () => {
    vi.useFakeTimers();
    backend = new FakeSessions();
    onChange = vi.fn<() => void>();
    host = {
      deviceId: () => "dev-1",
      autoReconnectEnabled: () => true,
      deviceName: () => "NAS",
      recordTo: () => undefined,
      openTerminal: () => new FakeTerminal(),
      onAttempt: () => {},
      onError: () => {},
      onChange,
    };
    connection = new TerminalConnection(backend, host);
    await connection.listen();
  });

  afterEach(() => vi.useRealTimers());

  /** Opens `s1`: connect returns, then the backend reports it connected. */
  async function connected(): Promise<void> {
    const opening = connection.connect("dev-1");
    backend.last().resolve();
    await opening;
    backend.status(backend.last().sessionId, "connected");
  }

  const latency = (): number | null => connection.state().latencyMs;

  it("shows the connected session's latest value and reports each change", async () => {
    await connected();
    onChange.mockClear();

    backend.latency("s1", 23);
    expect(latency()).toBe(23);
    backend.latency("s1", 41);

    expect(latency()).toBe(41);
    expect(onChange).toHaveBeenCalledTimes(2);
  });

  it("ignores another session's value", async () => {
    await connected();
    backend.latency("other", 23);
    expect(latency()).toBeNull();
  });

  it("ignores a value that arrives before the session is connected", async () => {
    const opening = connection.connect("dev-1");
    backend.latency("s1", 23);
    backend.last().resolve();
    await opening;
    backend.status("s1", "connected");

    expect(latency()).toBeNull();
  });

  it("keeps a value that arrives after connected but before connect() returned", async () => {
    const opening = connection.connect("dev-1");
    backend.status("s1", "connected");
    backend.latency("s1", 23);
    backend.last().resolve();
    await opening;

    expect(latency()).toBe(23);
  });

  it("clears the value on a drop, until the reconnected session measures one", async () => {
    await connected();
    backend.latency("s1", 23);
    backend.status("s1", "disconnected");
    expect(latency()).toBeNull();

    await vi.advanceTimersByTimeAsync(2000);
    backend.last().resolve();
    backend.status("s2", "connected");
    expect(latency()).toBeNull();
    backend.latency("s1", 99);
    expect(latency()).toBeNull();
    backend.latency("s2", 7);
    expect(latency()).toBe(7);
  });

  it("shows no value once the pane reads idle", async () => {
    await connected();
    backend.latency("s1", 23);
    connection.abandon();
    expect(latency()).toBeNull();
  });

  it("dispose() ends both subscriptions", () => {
    connection.dispose();
    expect(backend.listening).toBe(false);
    expect(backend.listeningToLatency).toBe(false);
  });

  it("ends the latency subscription that lands after dispose()", async () => {
    const fresh = new FakeSessions();
    const late = new TerminalConnection(fresh, host);
    const listening = late.listen();
    await Promise.resolve();
    late.dispose();
    await listening;

    expect(fresh.listening).toBe(false);
    expect(fresh.listeningToLatency).toBe(false);
  });
});
