// `TerminalConnection` auto-reconnect: when a drop or a failed attempt is retried, and when not.

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

vi.mock("../../ipc", () => ({ logToBackend: vi.fn(), warnThrottled: vi.fn() }));

import { TerminalConnection, type ConnectionHost } from "./terminalConnection";
import { FakeSessions, FakeTerminal } from "./fakeSessionsPort.testing";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};

describe("TerminalConnection", () => {
  let backend: FakeSessions;
  let host: ConnectionHost & {
    device: string | null;
    autoReconnect: boolean;
    terminals: FakeTerminal[];
    errors: string[];
    attempts: string[];
    changes: number;
  };
  let connection: TerminalConnection;

  beforeEach(async () => {
    vi.useFakeTimers();
    backend = new FakeSessions();
    host = {
      device: "dev-1",
      autoReconnect: true,
      terminals: [],
      errors: [],
      attempts: [],
      changes: 0,
      deviceId: () => host.device,
      autoReconnectEnabled: () => host.autoReconnect,
      deviceName: () => "NAS",
      recordTo: () => undefined,
      openTerminal: () => {
        const terminal = new FakeTerminal();
        host.terminals.push(terminal);
        return terminal;
      },
      onAttempt: (deviceId) => host.attempts.push(deviceId),
      onError: (message) => host.errors.push(message),
      onChange: () => (host.changes += 1),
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

  async function connectedThenDropped(): Promise<void> {
    await connected();
    backend.status("s1", "disconnected");
  }

  /** The reconnect timer fires: its attempt is opening, not yet returned. */
  async function reconnectFires(): Promise<void> {
    await vi.advanceTimersByTimeAsync(2000);
    await flush();
  }

  async function staysDown(): Promise<void> {
    const before = backend.connects.length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(backend.connects.length).toBe(before);
  }

  describe("auto-reconnect", () => {
    it("schedules a backoff reconnect on an unexpected drop and retries when it fires", async () => {
      await connectedThenDropped();
      expect(connection.state()).toMatchObject({
        status: "connecting",
        open: false,
        notice: { kind: "reconnecting", attempt: 1 },
      });

      await reconnectFires();
      expect(backend.connects).toHaveLength(2);
      expect(backend.last().deviceId).toBe("dev-1");
    });

    it("does not reconnect a device that didn't opt in", async () => {
      host.autoReconnect = false;
      await connectedThenDropped();

      expect(connection.state().notice).toEqual({ kind: "status", status: "disconnected" });
      await staysDown();
    });

    it("does not reconnect a wrong password or a rejected host key (lockout, re-prompts)", async () => {
      for (const code of ["SshAuth", "HostKeyRejected"] as const) {
        const opening = connection.connect("dev-1");
        backend.last().resolve();
        await opening;
        backend.status(backend.last().sessionId, "error", "it failed", code);

        expect(connection.state().notice, code).toEqual({
          kind: "status",
          status: "error",
          message: "it failed",
        });
        await staysDown();
      }
    });

    it("retries a first connect that couldn't reach the server (e.g. down at launch)", async () => {
      const opening = connection.connect("dev-1");
      backend.last().reject({ code: "SshConnect", message: "refused" });
      await opening;

      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 1 });
    });

    it("retries a keychain failure once, then stops", async () => {
      void connection.connect("dev-1");
      backend.status("s1", "error", "locked", "Keyring");
      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 1 });

      await reconnectFires();
      backend.status("s2", "error", "locked", "Keyring");

      await staysDown();
    });

    it("keeps reconnecting when a reconnect attempt can't reach the server", async () => {
      await connectedThenDropped();
      await reconnectFires();
      backend.status("s2", "error", "refused", "SshConnect");

      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 2 });
    });

    it("the backend's own connecting status keeps the attempt on show", async () => {
      await connectedThenDropped();
      await reconnectFires();
      backend.status("s2", "connecting");

      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 1 });
    });

    it("stops reconnecting when an attempt is refused by the server's auth", async () => {
      await connectedThenDropped();
      await reconnectFires();
      backend.status("s2", "error", "auth failed", "SshAuth");

      await staysDown();
    });

    it("gives a later drop a full budget once back up", async () => {
      await connectedThenDropped();
      await reconnectFires();
      backend.last().resolve();
      await flush();
      backend.status("s2", "connected");
      backend.status("s2", "disconnected");

      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 1 });
    });

    it("does not reconnect a shell that exited on its own (exit / logout)", async () => {
      await connected();
      backend.status("s1", "exited");

      expect(connection.state()).toMatchObject({
        status: "exited",
        live: false,
        notice: { kind: "status", status: "exited" },
      });
      await staysDown();
    });

    it("does not reconnect a user-initiated disconnect", async () => {
      await connected();
      await connection.disconnect();
      backend.status("s1", "disconnected");

      expect(backend.closed).toEqual(["s1"]);
      expect(connection.state().notice).toEqual({ kind: "status", status: "disconnected" });
      await staysDown();
    });

    it("reconnects a later unexpected drop after a user disconnect", async () => {
      await connected();
      await connection.disconnect();
      backend.status("s1", "disconnected");
      await connected();
      backend.status("s2", "disconnected");

      expect(connection.state().notice).toEqual({ kind: "reconnecting", attempt: 1 });
    });

    it("a manual connect during the reconnect wait replaces the pending attempt", async () => {
      await connectedThenDropped();

      void connection.connect("dev-1");
      await vi.advanceTimersByTimeAsync(10_000);

      expect(backend.connects).toHaveLength(2);
    });

    it("a reconnect whose device was unassigned says so instead of connecting", async () => {
      await connectedThenDropped();
      host.device = null;
      await reconnectFires();

      expect(backend.connects).toHaveLength(1);
      expect(connection.state().notice).toEqual({ kind: "deviceGone" });
      expect(connection.state().locked).toBe(false);
      await staysDown();
    });

    it("dispose() cancels a pending reconnect (no attempt after teardown)", async () => {
      await connectedThenDropped();
      connection.dispose();
      await staysDown();
    });

    it("abandoning the device closes the session still opening instead of adopting it", async () => {
      const attempt = connection.connect("dev-1");
      const { sessionId, resolve } = backend.last();

      connection.abandon();
      expect(backend.closed).toContain(sessionId);

      resolve();
      await attempt;
      backend.status(sessionId, "connected");
      expect(connection.state()).toMatchObject({ status: "idle", live: false, connected: false });
    });

    it("abandoning the device cancels a reconnect and ends idle", async () => {
      await connectedThenDropped();
      connection.abandon();

      expect(connection.state()).toMatchObject({ status: "idle", notice: { kind: "hidden" } });
      await staysDown();
    });
  });
});
