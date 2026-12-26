import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { AppError, Device, SshDevice } from "../ipc";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { FakeDevicesPort } from "../devices/fakeDevicesPort.testing";
import { FakeTunnelsPort } from "./fakeTunnelsPort.testing";
import { TunnelSupervisor } from "./tunnelSupervisor";

const forward = { id: "f1", name: "web", kind: "local", localAddr: "127.0.0.1", localPort: 5432, remoteHost: "db", remotePort: 5432 };
const nas = {
  id: "dev-1",
  name: "NAS",
  kind: "ssh",
  host: "10.0.0.1",
  port: 22,
  username: "admin",
  auth: { method: "password" },
  forwards: [forward],
  tunnelAutoStart: false,
  autoReconnect: true,
} as Device;
const refused: AppError = { code: "SshAuth", message: "refused" };

async function flush(): Promise<void> {
  for (let turn = 0; turn < 20; turn++) await Promise.resolve();
}

describe("TunnelSupervisor, a rejected start", () => {
  let port: FakeTunnelsPort;
  let catalog: DeviceCatalog;
  let supervisor: TunnelSupervisor;
  let onError: ReturnType<typeof vi.fn<(error: AppError) => void>>;

  beforeEach(async () => {
    port = new FakeTunnelsPort();
    const devicesPort = new FakeDevicesPort();
    devicesPort.devices = [nas];
    catalog = new DeviceCatalog(devicesPort);
    onError = vi.fn();
    await catalog.refresh();
    supervisor = new TunnelSupervisor(port, catalog, { onError, onPersist: vi.fn() });
    await supervisor.init();
    await flush();
  });

  afterEach(() => supervisor.dispose());

  const device = (): SshDevice => supervisor.tunnelableDevices()[0]!;
  const remembered = () => supervisor.layoutState()?.["dev-1"];

  async function click(action: () => void): Promise<void> {
    action();
    await flush();
  }

  it("leaves what is remembered about the tunnel started since", async () => {
    const first = port.hold("startTunnel");
    await click(() => supervisor.startDevice(device()));
    await click(() => supervisor.stopDevice(device().id));
    await click(() => supervisor.startDevice(device()));
    const running = remembered();

    await click(() => first.fail(refused));

    expect(remembered()).toEqual(running);
    expect(remembered()).not.toBe(false);
    expect(onError).toHaveBeenCalledWith(refused);
  });

  it("remembers the current tunnel as stopped", async () => {
    port.failNext("startTunnel", refused);

    await click(() => supervisor.startDevice(device()));

    expect(remembered()).toBe(false);
  });

  it("does not remember a rejected reconnect as a stop", async () => {
    await click(() => supervisor.startDevice(device()));
    const running = remembered();
    vi.useFakeTimers();
    port.emit({ tunnelId: port.lastTunnelId(), status: "error", message: "lost", code: "SshConnect", forwards: [] });
    port.failNext("startTunnel", refused);

    await vi.runAllTimersAsync();

    vi.useRealTimers();
    expect(onError).toHaveBeenCalledWith(refused);
    expect(remembered()).toEqual(running);
  });
});
