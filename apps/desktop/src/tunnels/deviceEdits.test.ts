// DeviceEdits: what a new device list does to the running tunnels.

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Device, SshDevice } from "../ipc";
import { t } from "../i18n";
import { DeviceEdits } from "./deviceEdits";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { TunnelCalls, type TunnelContext } from "./tunnelCalls";
import type { DeviceTunnelState } from "./tunnelForwards";
import { TunnelRegistry } from "./tunnelRegistry";
import { flush, forward, oneForward, twoForwards } from "./tunnelSupervisor.testing";

const edited = (changes: Partial<SshDevice>): Device => ({ ...oneForward(), ...changes }) as Device;

describe("DeviceEdits", () => {
  let port: FakeTunnelsPort;
  let registry: TunnelRegistry;
  let current: SshDevice | undefined;
  let reportError: ReturnType<typeof vi.fn<(err: unknown) => void>>;
  let stopRunning: ReturnType<typeof vi.fn<(deviceId: string) => void>>;
  let edits: DeviceEdits;

  beforeEach(() => {
    port = new FakeTunnelsPort();
    registry = new TunnelRegistry();
    reportError = vi.fn();
    stopRunning = vi.fn();
    const context: TunnelContext = {
      port,
      registry,
      findDevice: () => current,
      rememberRunning: () => {},
      notifyAfter: (action) => action(),
      reportError,
    };
    edits = new DeviceEdits(context, new TunnelCalls(context), stopRunning);
  });

  function track(...requested: string[]): DeviceTunnelState {
    const state: DeviceTunnelState = { tunnelId: "t1", status: "listening", requested: new Set(requested), forwards: [] };
    registry.track("dev-1", state);
    return state;
  }

  async function change(before: Device, after: Device | undefined): Promise<void> {
    current = after as SshDevice | undefined;
    edits.apply([before]);
    await flush();
  }

  it("stops the tunnel of a deleted device", async () => {
    track("f1");

    await change(oneForward(), undefined);

    expect(port.calls).toEqual(["stop t1"]);
  });

  it("releases a running forward that was deleted", async () => {
    const state = track("f1", "f2");

    await change(twoForwards(), oneForward());

    expect(port.calls).toEqual(["unbind t1 f2"]);
    expect([...state.requested]).toEqual(["f1"]);
  });

  it("restarts the tunnel when the connection is edited", async () => {
    const state = track("f1");

    await change(oneForward(), edited({ host: "10.0.0.2" }));

    expect(port.calls).toEqual(["stop t1"]);
    expect(state.status).toBe("connecting");
    expect(registry.isRestarting("t1")).toBe(true);
  });

  it("re-binds an edited running forward", async () => {
    track("f1");

    await change(oneForward(), edited({ forwards: [forward("f1", 9999)] }));

    expect(port.calls).toEqual(["bind t1 f1"]);
  });

  it("stops the tunnel and says why when the jump host is lost", async () => {
    track("f1");

    await change(edited({ proxyJump: "jump" }), oneForward());

    expect(stopRunning).toHaveBeenCalledWith("dev-1");
    expect(reportError).toHaveBeenCalledWith({
      code: "Validation",
      message: t("tunnels.error.jumpRemoved", { name: "NAS" }),
    });
  });

  it("leaves a tunnel waiting to reconnect alone", async () => {
    track("f1");
    registry.markWaiting("t1");

    await change(oneForward(), edited({ host: "10.0.0.2" }));

    expect(port.calls).toEqual([]);
    expect(registry.isRestarting("t1")).toBe(false);
  });
});
