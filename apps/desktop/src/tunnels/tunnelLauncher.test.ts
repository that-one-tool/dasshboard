// TunnelLauncher: opening a tunnel, and what happens once the backend answers.

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { AppError, SshDevice } from "../ipc";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { TunnelCalls, type TunnelContext } from "./tunnelCalls";
import { TunnelLauncher, type LaunchReconnects } from "./tunnelLauncher";
import { TunnelRegistry } from "./tunnelRegistry";
import { TunnelRunMemory } from "./tunnelRunMemory";
import { flush, forward, sshDevice } from "./tunnelSupervisor.testing";

const device = sshDevice("dev-1", "NAS", [forward("f1", 5432), forward("f2", 6543), forward("f3", 7000)]) as SshDevice;
const unreachable: AppError = { code: "SshConnect", message: "unreachable" };

describe("TunnelLauncher", () => {
  let port: FakeTunnelsPort;
  let registry: TunnelRegistry;
  let memory: TunnelRunMemory;
  let reportError: ReturnType<typeof vi.fn<(err: unknown) => void>>;
  let wait: ReturnType<typeof vi.fn<LaunchReconnects["wait"]>>;
  let launcher: TunnelLauncher;

  beforeEach(() => {
    port = new FakeTunnelsPort();
    registry = new TunnelRegistry();
    memory = new TunnelRunMemory(undefined);
    reportError = vi.fn();
    wait = vi.fn<LaunchReconnects["wait"]>(() => true);
    const context: TunnelContext = {
      port,
      registry,
      findDevice: () => device,
      rememberRunning: () => {},
      notifyAfter: (action) => action(),
      reportError,
    };
    launcher = new TunnelLauncher(context, new TunnelCalls(context), memory, { cancel: () => {}, wait });
  });

  it("sends the forwards added and removed while starting once started", async () => {
    const held = port.hold("startTunnel");
    const started = launcher.start("dev-1", ["f1", "f2"], "auto");
    const { requested } = registry.findState("dev-1")!;
    requested.add("f3");
    requested.delete("f2");

    held.release();
    await started;
    await flush();

    expect(port.calls).toEqual(["start dev-1 t1 f1,f2", "bind t1 f3", "unbind t1 f2"]);
  });

  it("stops a tunnel that was replaced while starting", async () => {
    const held = port.hold("startTunnel");
    const started = launcher.start("dev-1", ["f1"], "auto");
    registry.track("dev-1", { tunnelId: "t9", status: "connecting", requested: new Set(["f1"]), forwards: [] });

    held.release();
    await started;
    await flush();

    expect(port.calls).toContain("stop t1");
  });

  it("remembers a rejected manual start as stopped", async () => {
    port.failNext("startTunnel", unreachable);

    await launcher.start("dev-1", ["f1"], "manual");

    expect(memory.choiceFor("dev-1")).toBe(false);
    expect(registry.findState("dev-1")).toBeUndefined();
    expect(reportError).toHaveBeenCalledWith(unreachable);
  });

  it("waits to retry a rejected reconnect that may yet pass", async () => {
    port.failNext("startTunnel", unreachable);

    await launcher.start("dev-1", ["f1"], "reconnect");

    expect(wait).toHaveBeenCalledWith("dev-1", "t1", "SshConnect");
    expect(registry.findState("dev-1")).toBeDefined();
    expect(reportError).not.toHaveBeenCalled();
  });
});
