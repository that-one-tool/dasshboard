// TunnelSupervisor: per-forward Start/Stop and what device edits do to tunnels.

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { AppError, Device, ForwardStatus, SshDevice, TunnelStatusEvent } from "../ipc";
import { t } from "../i18n";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { FakeDevicesPort } from "../devices/fakeDevicesPort.testing";
import { forwardState, type TunnelRunState } from "./tunnelForwards";
import { TunnelSupervisor } from "./tunnelSupervisor";
import { sshDevice, forward, bound, oneForward, twoForwards, flush } from "./tunnelSupervisor.testing";

const moved = (): Device => ({ ...twoForwards(), host: "10.0.0.2" }) as Device;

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

  function dot(forwardId: string): string {
    return forwardState(supervisor.activeState("dev-1"), forwardId);
  }

  function status(): string {
    return supervisor.activeState("dev-1")?.status ?? "stopped";
  }

  describe("per-forward Start/Stop", () => {
    beforeEach(() => {
      devicesPort.devices = [twoForwards()];
    });

    async function runningWith(...forwardIds: string[]): Promise<void> {
      await launch();
      if (forwardIds.length === 2) await startAll();
      else await click(() => supervisor.startForward("dev-1", forwardIds[0]!));
      listening(...forwardIds.map((id) => bound(id)));
      port.calls.length = 0;
    }

    it("starts a tunnel carrying only the forward started", async () => {
      await launch();
      await click(() => supervisor.startForward("dev-1", "f2"));
      expect(port.calls).toEqual(["start dev-1 t1 f2"]);
      expect(dot("f2")).toBe("connecting");
      expect(dot("f1")).toBe("stopped");
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f2"] });
    });

    it("binds a forward on the running tunnel instead of opening another", async () => {
      await runningWith("f1");
      await click(() => supervisor.startForward("dev-1", "f2"));
      expect(port.calls).toEqual(["bind t1 f2"]);
      expect(dot("f2")).toBe("connecting");
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1", "f2"] });
    });

    it("a re-bound forward shows connecting, not its stale bind state", async () => {
      await runningWith("f1", "f2");
      await click(() => supervisor.stopForward("dev-1", "f2"));
      await click(() => supervisor.startForward("dev-1", "f2"));
      expect(dot("f2")).toBe("connecting");
    });

    it("releases one forward and keeps the others running", async () => {
      await runningWith("f1", "f2");
      await click(() => supervisor.stopForward("dev-1", "f1"));
      expect(port.calls).toEqual(["unbind t1 f1"]);
      expect(dot("f1")).toBe("stopped");
      expect(supervisor.activeState("dev-1")).toBeDefined();
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f2"] });
    });

    it("stopping the last running forward stops the tunnel", async () => {
      await runningWith("f1");
      await click(() => supervisor.stopForward("dev-1", "f1"));
      expect(port.calls).toEqual(["stop t1"]);
      expect(supervisor.activeState("dev-1")).toBeUndefined();
      expect(supervisor.layoutState()).toEqual({ "dev-1": false });
    });

    it("Stop all stops the tunnel with every forward", async () => {
      await runningWith("f1");
      await click(() => supervisor.stopDevice("dev-1"));
      expect(port.calls).toEqual(["stop t1"]);
      expect(dot("f1")).toBe("stopped");
      expect(supervisor.layoutState()).toEqual({ "dev-1": false });
    });

    it("a Stop of a stopped device or forward does nothing", async () => {
      await launch();
      await click(() => supervisor.stopDevice("dev-1"));
      await click(() => supervisor.stopForward("dev-1", "f1"));
      expect(port.calls).toEqual([]);
      expect(onPersist).not.toHaveBeenCalled();
    });

    it("a forward started while the tunnel is still starting is bound once it has", async () => {
      await launch();
      const start = port.hold("startTunnel");
      await click(() => supervisor.startForward("dev-1", "f1"));
      await click(() => supervisor.startForward("dev-1", "f2"));
      expect(port.calls).toEqual(["start dev-1 t1 f1"]);
      start.release();
      await flush();
      expect(port.calls).toEqual(["start dev-1 t1 f1", "bind t1 f2"]);
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1", "f2"] });
    });

    it("a forward stopped while the tunnel is still starting is released once it has", async () => {
      await launch();
      const start = port.hold("startTunnel");
      await startAll();
      await click(() => supervisor.stopForward("dev-1", "f1"));
      start.release();
      await flush();
      expect(port.calls).toEqual(["start dev-1 t1 f1,f2", "unbind t1 f1"]);
    });

    it("a forward the backend refuses to bind goes back to stopped", async () => {
      await runningWith("f1");
      port.failNext("startTunnelForward", { code: "Validation", message: "gone" });
      await click(() => supervisor.startForward("dev-1", "f2"));
      expect(onError).toHaveBeenCalledWith({ code: "Validation", message: "gone" });
      expect(dot("f2")).toBe("stopped");
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1"] });
    });

    it("releases a running forward that was deleted from its device", async () => {
      await runningWith("f1", "f2");
      await click(() => supervisor.setDevices([oneForward()]));
      expect(port.calls).toEqual(["unbind t1 f2"]);
    });

    it("stops the tunnel when every running forward was deleted", async () => {
      await runningWith("f2");
      await click(() => supervisor.setDevices([oneForward()]));
      expect(port.calls).toEqual(["stop t1"]);
      expect(dot("f1")).toBe("stopped");
    });

    it("stops a tunnel replaced while its start was in flight (Start, Stop, Start)", async () => {
      await launch();
      const firstStart = port.hold("startTunnel");
      await click(() => supervisor.startForward("dev-1", "f1"));
      await click(() => supervisor.stopForward("dev-1", "f1"));
      await click(() => supervisor.startForward("dev-1", "f1"));
      port.calls.length = 0;
      firstStart.release();
      await flush();
      expect(port.calls).toEqual(["stop t1"]);
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1"] });
    });

    it("a Stop while the start is in flight takes effect once it has started", async () => {
      devicesPort.devices = [oneForward()];
      await launch();
      const start = port.hold("startTunnel");
      await startAll();
      await click(() => supervisor.stopDevice("dev-1"));
      port.calls.length = 0;
      start.release();
      await flush();
      expect(port.calls).toEqual(["stop t1"]);
      expect(supervisor.layoutState()).toEqual({ "dev-1": false });
    });

    it("sends a device's forward changes to the backend in click order", async () => {
      await runningWith("f2");
      const bind = port.hold("startTunnelForward");
      await click(() => supervisor.startForward("dev-1", "f1"));
      await click(() => supervisor.stopForward("dev-1", "f2"));
      expect(port.calls).toEqual(["bind t1 f1"]);
      bind.release();
      await flush();
      expect(port.calls).toEqual(["bind t1 f1", "unbind t1 f2"]);
    });

    it("puts the forwards back when Stop all fails", async () => {
      await runningWith("f1");
      port.failNext("stopTunnel", { code: "Io", message: "ipc" });
      await click(() => supervisor.stopDevice("dev-1"));
      expect(onError).toHaveBeenCalled();
      expect(dot("f1")).toBe("listening");
      expect(supervisor.layoutState()).toEqual({ "dev-1": ["f1"] });
    });

    it("puts a forward back when its Stop fails", async () => {
      await runningWith("f1", "f2");
      port.failNext("stopTunnelForward", { code: "Io", message: "ipc" });
      await click(() => supervisor.stopForward("dev-1", "f1"));
      expect(onError).toHaveBeenCalled();
      expect(dot("f1")).toBe("listening");
    });

    it("a failed stop of a tunnel that has since ended puts nothing back", async () => {
      await runningWith("f1");
      const stop = port.hold("stopTunnel");
      await click(() => supervisor.stopDevice("dev-1"));
      ended("t1");
      stop.fail({ code: "Io", message: "ipc" });
      await flush();
      expect(supervisor.activeState("dev-1")).toBeUndefined();
      expect(supervisor.layoutState()).toEqual({ "dev-1": false });
    });
  });

  describe("device edits", () => {
    beforeEach(() => {
      devicesPort.devices = [twoForwards()];
    });

    async function runningWith(...forwardIds: string[]): Promise<void> {
      await launch();
      if (forwardIds.length === 2) await startAll();
      else await click(() => supervisor.startForward("dev-1", forwardIds[0]!));
      listening(...forwardIds.map((id) => bound(id)));
      port.calls.length = 0;
    }

    it("restarts a running tunnel whose connection settings changed", async () => {
      await runningWith("f2");
      await click(() => supervisor.setDevices([moved()]));
      expect(port.calls).toEqual(["stop t1"]); // waits for the old one to let go
      expect(dot("f2")).toBe("connecting");

      ended("t1");
      await flush();
      expect(port.calls).toEqual(["stop t1", "start dev-1 t2 f2"]);
      expect(dot("f2")).toBe("connecting");
    });

    it("a restarting tunnel keeps showing connecting whatever it reports", async () => {
      await runningWith("f2");
      await click(() => supervisor.setDevices([moved()]));
      listening(bound("f2"));
      expect(dot("f2")).toBe("connecting");
    });

    it("stops, never restarts direct, a running tunnel whose jump host was removed", async () => {
      const jumped = { ...twoForwards(), proxyJump: "bastion" } as Device;
      devicesPort.devices = [jumped];
      await runningWith("f2");
      await click(() => supervisor.setDevices([{ ...jumped, proxyJump: null } as Device]));
      expect(port.calls).toEqual(["stop t1"]);
      expect(onError).toHaveBeenCalledWith({
        code: "Validation",
        message: t("tunnels.error.jumpRemoved", { name: "NAS" }),
      });

      ended("t1");
      await flush();
      expect(port.calls).toEqual(["stop t1"]);
      expect(dot("f2")).toBe("stopped");
      expect(supervisor.layoutState()).toEqual({ "dev-1": false });
    });

    it("a forward stopped while restarting is left out of the restart", async () => {
      await runningWith("f1", "f2");
      await click(() => supervisor.setDevices([moved()]));
      await click(() => supervisor.stopForward("dev-1", "f1"));
      expect(port.calls).toEqual(["stop t1"]);

      ended("t1");
      await flush();
      expect(port.calls).toEqual(["stop t1", "start dev-1 t2 f2"]);
    });

    it("a Stop all while restarting leaves the tunnel stopped", async () => {
      await runningWith("f2");
      await click(() => supervisor.setDevices([moved()]));
      await click(() => supervisor.stopDevice("dev-1"));
      ended("t1");
      await flush();
      expect(port.calls.filter((call) => call.startsWith("start"))).toEqual([]);
      expect(status()).toBe("stopped");
    });

    it("a device deleted while restarting is not restarted", async () => {
      await runningWith("f2");
      await click(() => supervisor.setDevices([moved()]));
      await click(() => supervisor.setDevices([]));
      ended("t1");
      await flush();
      expect(port.calls.filter((call) => call.startsWith("start"))).toEqual([]);
    });

    it("an edit while starting stops the new tunnel and restarts it once started", async () => {
      await launch();
      const start = port.hold("startTunnel");
      await click(() => supervisor.startForward("dev-1", "f2"));
      await click(() => supervisor.setDevices([moved()]));
      expect(port.calls).toEqual(["start dev-1 t1 f2", "stop t1"]);
      start.release();
      await flush();
      expect(port.calls).toEqual(["start dev-1 t1 f2", "stop t1", "stop t1"]);
      ended("t1");
      await flush();
      expect(port.calls.at(-1)).toBe("start dev-1 t2 f2");
    });

    it("does not restart a tunnel for a cosmetic device edit", async () => {
      await runningWith("f1");
      await click(() => supervisor.setDevices([{ ...twoForwards(), name: "Renamed", tags: ["db"] } as Device]));
      expect(port.calls).toEqual([]);
    });

    it("re-binds a running forward whose ports were edited", async () => {
      await runningWith("f1");
      await click(() => supervisor.setDevices([sshDevice("dev-1", "NAS", [forward("f1", 15432), forward("f2", 6543)])]));
      expect(port.calls).toEqual(["bind t1 f1"]);
      expect(dot("f1")).toBe("connecting");
    });

    it("tells its listeners about a new device list", async () => {
      await launch();
      const changed = vi.fn();
      supervisor.onChanged(changed);
      supervisor.setDevices([]);
      expect(changed).toHaveBeenCalled();
    });
  });
});
