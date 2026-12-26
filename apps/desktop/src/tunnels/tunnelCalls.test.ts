// TunnelCalls: the queued backend calls and what a failed one undoes.

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { AppError } from "../ipc";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { TunnelCalls, type TunnelContext } from "./tunnelCalls";
import type { DeviceTunnelState } from "./tunnelForwards";
import { TunnelRegistry } from "./tunnelRegistry";
import { flush } from "./tunnelSupervisor.testing";

const refused: AppError = { code: "SshChannel", message: "refused" };

describe("TunnelCalls", () => {
  let port: FakeTunnelsPort;
  let registry: TunnelRegistry;
  let reportError: ReturnType<typeof vi.fn<(err: unknown) => void>>;
  let calls: TunnelCalls;

  beforeEach(() => {
    port = new FakeTunnelsPort();
    registry = new TunnelRegistry();
    reportError = vi.fn();
    const context: TunnelContext = {
      port,
      registry,
      findDevice: () => undefined,
      rememberRunning: () => {},
      notifyAfter: (action) => action(),
      reportError,
    };
    calls = new TunnelCalls(context);
  });

  function track(tunnelId: string, ...requested: string[]): DeviceTunnelState {
    const state: DeviceTunnelState = { tunnelId, status: "listening", requested: new Set(requested), forwards: [] };
    registry.track("dev-1", state);
    return state;
  }

  it("shows a tunnel's forwards running again when its stop fails", async () => {
    const state = track("t1");
    port.failNext("stopTunnel", refused);

    await calls.stopTunnel("dev-1", "t1", ["f1"]);

    expect([...state.requested]).toEqual(["f1"]);
    expect(reportError).toHaveBeenCalledWith(refused);
  });

  it("drops a forward the backend fails to start", async () => {
    const state = track("t1", "f1", "f2");
    port.failNext("startTunnelForward", refused);

    await calls.startForward("dev-1", "t1", "f2");

    expect([...state.requested]).toEqual(["f1"]);
  });

  it("stops the tunnel along with its last forward", async () => {
    const state = track("t1");

    await calls.stopForward("dev-1", state, "f1");

    expect(port.calls).toEqual(["stop t1"]);
  });

  it("changes nothing when the failed call's tunnel was replaced", async () => {
    track("t1");
    const held = port.hold("stopTunnel");
    const stopped = calls.stopTunnel("dev-1", "t1", ["f1"]);
    const replacement = track("t2");

    held.fail(refused);
    await stopped;

    expect([...replacement.requested]).toEqual([]);
  });

  it("sends no bind while the tunnel is deferred", async () => {
    const state = track("t1", "f1");
    registry.markStarting("t1");

    calls.bindForward("dev-1", state, "f1");
    await flush();

    expect(port.calls).toEqual([]);
  });
});
