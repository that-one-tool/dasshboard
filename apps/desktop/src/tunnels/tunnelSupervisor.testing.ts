/** Device and forward fixtures shared by the TunnelSupervisor test parts. */

import type { Device, Forward, ForwardStatus } from "../ipc";

export function sshDevice(id: string, name: string, forwards: Forward[] = []): Device {
  return {
    id,
    name,
    kind: "ssh",
    host: "10.0.0.1",
    port: 22,
    username: "admin",
    auth: { method: "password" },
    forwards,
    tunnelAutoStart: false,
    autoReconnect: false,
  } as Device;
}

export function forward(id: string, localPort: number): Forward {
  return { id, name: `fwd-${id}`, kind: "local", localAddr: "127.0.0.1", localPort, remoteHost: "db", remotePort: 5432 };
}

export function bound(forwardId: string, isBound = true): ForwardStatus {
  return { forwardId, localAddr: "127.0.0.1", localPort: 5432, remoteHost: "db", remotePort: 5432, bound: isBound };
}

export const oneForward = (): Device => sshDevice("dev-1", "NAS", [forward("f1", 5432)]);

export const twoForwards = (): Device => sshDevice("dev-1", "NAS", [forward("f1", 5432), forward("f2", 6543)]);

export async function flush(): Promise<void> {
  for (let i = 0; i < 20; i++) await Promise.resolve();
}
