// TunnelSupervisor: auto-reconnect after a tunnel drops.

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { AppError, Device, ForwardStatus, SshDevice, TunnelStatusEvent } from "../ipc";
import { MAX_RECONNECT_ATTEMPTS } from "../terminal/reconnect";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { FakeDevicesPort } from "../devices/fakeDevicesPort.testing";
import type { TunnelRunState } from "./tunnelForwards";
import { TunnelSupervisor } from "./tunnelSupervisor";
import { bound, oneForward, twoForwards, flush } from "./tunnelSupervisor.testing";

describe("TunnelSupervisor", () => {
  let port: FakeTunnelsPort;
  let devicesPort: FakeDevicesPort;
  let catalog: DeviceCatalog;
  let onError: ReturnType<typeof vi.fn<(error: AppError) => void>>;
  let onPersist: ReturnType<typeof vi.fn<() => void>>;
  let supervisor: TunnelSupervisor;

  beforeEach(() => {
    port = new FakeTunnelsPort();
    devicesPort = new FakeDevicesPort();
    catalog = new DeviceCatalog(devicesPort);
    devicesPort.devices = [oneForward()];
    onError = vi.fn();
    onPersist = vi.fn();
  });

  afterEach(() => supervisor?.dispose());

  function create(initialState?: TunnelRunState): TunnelSupervisor {
    supervisor = new TunnelSupervisor(port, catalog, { initialState, onError, onPersist });
    return supervisor;
  }

  async function launch(initialState?: TunnelRunState): Promise<TunnelSupervisor> {
    await catalog.refresh();
    create(initialState);
    await supervisor.init();
    await flush();
    return supervisor;
  }

  function device(): SshDevice {
    return supervisor.tunnelableDevices()[0]!;
  }

  async function startAll(): Promise<void> {
    supervisor.startDevice(device());
    await flush();
  }

  async function click(action: () => void): Promise<void> {
    action();
    await flush();
  }

  function listening(...forwards: ForwardStatus[]): void {
    port.emit({ tunnelId: port.lastTunnelId(), status: "listening", forwards });
  }

  function ended(tunnelId: string, status: "disconnected" | "error" = "disconnected", code?: string): void {
    port.emit({ tunnelId, status, message: "lost", code, forwards: [] } as TunnelStatusEvent);
  }

  function status(): string {
    return supervisor.activeState("dev-1")?.status ?? "stopped";
  }

  describe("auto-reconnect", () => {
    const reconnecting = (): Device => ({ ...oneForward(), autoReconnect: true }) as Device;

    async function runningTunnel(): Promise<void> {
      await launch();
      await startAll();
      listening(bound("f1"));
      port.calls.length = 0;
    }

    function lost(code = "SshConnect"): void {
      ended(port.lastTunnelId(), "error", code);
    }

    beforeEach(() => {
      vi.useFakeTimers();
      devicesPort.devices = [reconnecting()];
    });
    afterEach(() => vi.useRealTimers());

    it("reconnects a dropped tunnel of a device that opted in, with the same forwards", async () => {
      await runningTunnel();
      lost();
      expect(status()).toBe("connecting");
      expect(onError).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(port.calls).toEqual(["start dev-1 t2 f1"]);
    });

    it("leaves a dropped tunnel stopped when its device did not opt in", async () => {
      devicesPort.devices = [oneForward()];
      await runningTunnel();
      lost();
      await vi.runAllTimersAsync();
      expect(port.calls).toEqual([]);
      expect(onError).toHaveBeenCalled();
      expect(status()).toBe("stopped");
    });

    it("never retries a tunnel the server refused to authenticate", async () => {
      await runningTunnel();
      lost("SshAuth");
      await vi.runAllTimersAsync();
      expect(port.calls).toEqual([]);
      expect(onError).toHaveBeenCalled();
    });

    it("ignores later events of the dropped tunnel while waiting", async () => {
      await runningTunnel();
      lost();
      listening(bound("f1"));
      expect(status()).toBe("connecting");
    });

    it("a Stop while waiting to reconnect keeps the tunnel stopped", async () => {
      await runningTunnel();
      lost();
      supervisor.stopDevice("dev-1");
      await vi.runAllTimersAsync();
      await flush();
      expect(port.calls.filter((call) => call.startsWith("start"))).toEqual([]);
      expect(status()).toBe("stopped");
    });

    it("a forward stopped while waiting is left out of the reconnect", async () => {
      devicesPort.devices = [{ ...twoForwards(), autoReconnect: true } as Device];
      await launch();
      await startAll();
      listening(bound("f1"), bound("f2"));
      port.calls.length = 0;

      lost();
      supervisor.stopForward("dev-1", "f2");
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(port.calls).toEqual(["start dev-1 t2 f1"]);
    });

    it("a forward started while waiting joins the reconnect", async () => {
      devicesPort.devices = [{ ...twoForwards(), autoReconnect: true } as Device];
      await launch();
      await click(() => supervisor.startForward("dev-1", "f1"));
      listening(bound("f1"));
      port.calls.length = 0;

      lost();
      supervisor.startForward("dev-1", "f2");
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(port.calls).toEqual(["start dev-1 t2 f1,f2"]);
    });

    it("a device deleted while waiting is not reopened", async () => {
      await runningTunnel();
      lost();
      supervisor.setDevices([]);
      await vi.runAllTimersAsync();
      await flush();
      expect(port.calls.filter((call) => call.startsWith("start"))).toEqual([]);
      expect(supervisor.activeState("dev-1")).toBeUndefined();
    });

    it("a reconnect the backend rejects for good is not remembered as a stop", async () => {
      await runningTunnel();
      port.failNext("startTunnel", { code: "NotFound", message: "gone" });
      lost();
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1"] });
    });

    it("a reconnect the backend rejects with a passing error waits to retry", async () => {
      await runningTunnel();
      port.failNext("startTunnel", { code: "SshConnect", message: "down" });
      lost();
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(status()).toBe("connecting");
      expect(onError).not.toHaveBeenCalled();
    });

    it("Stop all then Start all while waiting starts one tunnel, not two", async () => {
      await runningTunnel();
      lost();
      await click(() => supervisor.stopDevice("dev-1"));
      await startAll();
      await vi.runAllTimersAsync();
      await flush();
      expect(port.calls.filter((call) => call.startsWith("start"))).toHaveLength(1);
    });

    it("a connection edit while waiting is picked up by the reconnect, not a restart", async () => {
      await runningTunnel();
      lost();
      await click(() => supervisor.setDevices([{ ...reconnecting(), host: "10.0.0.2" } as Device]));
      expect(port.calls).toEqual([]);
      await vi.advanceTimersByTimeAsync(2000);
      await flush();
      expect(port.calls).toEqual(["start dev-1 t2 f1"]);
    });

    it("dispose cancels a pending reconnect", async () => {
      await runningTunnel();
      lost();
      supervisor.dispose();
      await vi.runAllTimersAsync();
      expect(port.calls).toEqual([]);
    });

    it("keeps retrying while the server stays unreachable, then reports it", async () => {
      await runningTunnel();
      for (let attempt = 0; attempt <= MAX_RECONNECT_ATTEMPTS; attempt++) {
        lost();
        await vi.runAllTimersAsync();
        await flush();
      }
      expect(port.calls).toHaveLength(MAX_RECONNECT_ATTEMPTS);
      expect(onError).toHaveBeenCalledTimes(1);
      expect(status()).toBe("stopped");
    });

    it("a tunnel back up gets a full budget for its next drop", async () => {
      await runningTunnel();
      for (let round = 0; round < 2 * MAX_RECONNECT_ATTEMPTS; round++) {
        lost();
        await vi.runAllTimersAsync();
        await flush();
        listening(bound("f1"));
      }
      port.calls.length = 0;
      lost();
      await vi.runAllTimersAsync();
      expect(port.calls).toHaveLength(1);
    });
  });
});
