import { describe, it, expect } from "vitest";
import { deviceEndpoint } from "./deviceEndpoint";
import type { Device } from "../ipc";
import { setLocale } from "../i18n";

const sshDevice: Device = {
  id: "1",
  name: "NAS",
  kind: "ssh",
  host: "10.0.0.1",
  port: 22,
  username: "admin",
  auth: { method: "password" },
  forwards: [],
  tunnelAutoStart: false,
  proxyJump: null,
  forwardAgent: false,
  x11Forwarding: "off",
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

const serialDevice: Device = {
  id: "2",
  name: "Arduino",
  kind: "serial",
  portName: "COM3",
  baudRate: 115200,
  dataBits: 8,
  parity: "none",
  stopBits: 1,
  flowControl: "none",
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

const localShellWithShell: Device = {
  id: "3",
  name: "PowerShell",
  kind: "localShell",
  shell: "pwsh.exe",
  cwd: null,
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

const localShellDefault: Device = {
  id: "4",
  name: "Default shell",
  kind: "localShell",
  shell: null,
  cwd: null,
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

describe("deviceEndpoint", () => {
  it("renders host:port for an SSH device", () => {
    expect(deviceEndpoint(sshDevice)).toBe("10.0.0.1:22");
  });

  it("renders portName @ baudRate for a serial device", () => {
    expect(deviceEndpoint(serialDevice)).toBe("COM3 @ 115200");
  });

  it("renders the shell path for a local shell device", () => {
    expect(deviceEndpoint(localShellWithShell)).toBe("pwsh.exe");
  });

  it("renders a generic label for a default local shell", () => {
    expect(deviceEndpoint(localShellDefault)).toBe("Local shell");
  });

  it("names a default local shell in the active language", () => {
    setLocale("de");
    try {
      expect(deviceEndpoint(localShellDefault)).toBe("Lokale Shell");
    } finally {
      setLocale("en");
    }
  });
});
