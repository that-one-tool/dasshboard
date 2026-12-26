/**
 * @vitest-environment happy-dom
 *
 * DOM-level regression tests for the device editor dialog.
 *
 * Guards that a secret typed for one device and then cancelled does NOT
 * survive in `#device-secret`/`#device-passphrase` into the next dialog
 * opening, where it could be silently saved against a different device
 * ("never pre-filled when editing"; no cross-device secret leak). These tests
 * drive the real `DeviceManagerImpl` through the
 * exact open-A → type → cancel → open-other sequence and assert the secret
 * inputs are empty on every subsequent open.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Device } from "../ipc";
import {
  invokeMock,
  saveMock,
  openMock,
  homeDirMock,
  joinMock,
} from "./deviceManager.mocks.testing";
import { deviceA, deviceB, q, setup, setupManager } from "./deviceManager.testing";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (...args: unknown[]) => saveMock(...args),
  open: (...args: unknown[]) => openMock(...args),
}));

vi.mock("@tauri-apps/api/path", () => ({
  homeDir: (...args: unknown[]) => homeDirMock(...args),
  join: (...args: unknown[]) => joinMock(...args),
}));

const serialDevice: Device = {
  id: "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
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

function clickCancel(container: HTMLElement): void {
  const cancel = Array.from(
    container.querySelectorAll<HTMLButtonElement>("[data-close-dialog]"),
  ).find((b) => b.textContent?.trim() === "Cancel");
  if (!cancel) throw new Error("test: Cancel button not found");
  cancel.click();
}

describe("device editor agent identity", () => {
  // The picker used to keep the last agent device's key: switching another
  // device (or a new one) to agent auth then preselected that key.
  it("doesn't carry one device's agent identity into the next dialog", async () => {
    const agentDevice: Device = { ...deviceA, auth: { method: "agent", fingerprint: "SHA256:alpha" } };
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) =>
      cmd === "list_devices" ? [agentDevice, deviceB] : undefined,
    );
    const container = await setup();
    q<HTMLButtonElement>(container, `.btn-edit[data-device-id="${agentDevice.id}"]`).click();
    clickCancel(container);

    q<HTMLButtonElement>(container, ".device-add-btn").click();

    const select = q<HTMLSelectElement>(container, "#device-agent-identity");
    expect(select.options.length).toBe(0);
    expect(q<HTMLElement>(container, "#device-agent-status").textContent).toBe("");
  });
});

describe("device editor dialog secret hygiene", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(
      async (cmd: string, payload?: Record<string, unknown>) => {
        if (cmd === "list_devices") return [deviceA, deviceB];
        if (cmd === "save_device") return (payload?.device ?? {}) as Device;
        return undefined;
      },
    );
  });

  it("does not carry a cancelled secret from one device's edit into another's", async () => {
    const container = await setup();

    // Edit A, type a password, then Cancel (do not Save).
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceA.id}"]`,
    ).click();
    q<HTMLInputElement>(container, "#device-secret").value = "typed-for-A";
    clickCancel(container);

    // Open B's editor: the secret field must be empty, not still "typed-for-A".
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceB.id}"]`,
    ).click();

    const secret = q<HTMLInputElement>(container, "#device-secret");
    expect(secret.value).toBe("");
    expect(secret.placeholder).toBe("unchanged");
  });

  it("does not carry a cancelled secret into the Add (new device) dialog", async () => {
    const container = await setup();

    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceA.id}"]`,
    ).click();
    q<HTMLInputElement>(container, "#device-secret").value = "typed-for-A";
    clickCancel(container);

    // Now open the Add dialog.
    q<HTMLButtonElement>(container, ".device-add-btn").click();

    expect(q<HTMLInputElement>(container, "#device-secret").value).toBe("");
  });

  it("clears the key-auth passphrase field between edits too", async () => {
    const container = await setup();

    // Edit B (key auth) and type into the passphrase field, then cancel.
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceB.id}"]`,
    ).click();
    q<HTMLInputElement>(container, "#device-passphrase").value = "passphrase-for-B";
    clickCancel(container);

    // Re-open B: the passphrase field must be empty again.
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceB.id}"]`,
    ).click();

    expect(q<HTMLInputElement>(container, "#device-passphrase").value).toBe("");
  });
});

/**
 * Serial (COM port) device editor: choosing the Serial connection type swaps the
 * field group, saving a serial device sends the serial fields and NO secret, and
 * editing an existing serial device repopulates it correctly.
 */
describe("serial device editor", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(
      async (cmd: string, payload?: Record<string, unknown>) => {
        if (cmd === "list_devices") return [deviceA, serialDevice];
        if (cmd === "save_device") return (payload?.device ?? {}) as Device;
        return undefined;
      },
    );
  });

  function isHidden(container: HTMLElement, selector: string): boolean {
    return q<HTMLElement>(container, selector).classList.contains(
      "device-kind-hidden",
    );
  }

  it("swaps to serial fields and saves a serial device with no secret", async () => {
    const container = await setup();
    q<HTMLButtonElement>(container, ".device-add-btn").click();

    const kind = q<HTMLSelectElement>(container, "#device-kind");
    kind.value = "serial";
    kind.dispatchEvent(new Event("change", { bubbles: true }));

    expect(isHidden(container, "#ssh-fields")).toBe(true);
    expect(isHidden(container, "#serial-fields")).toBe(false);

    q<HTMLInputElement>(container, "#device-name").value = "New Serial";
    q<HTMLInputElement>(container, "#device-port-name").value = "COM7";
    q<HTMLInputElement>(container, "#device-baud-rate").value = "9600";

    q<HTMLFormElement>(container, "#device-form").dispatchEvent(
      new Event("submit", { bubbles: true, cancelable: true }),
    );
    await flush();

    const call = invokeMock.mock.calls.find((c) => c[0] === "save_device");
    expect(call).toBeTruthy();
    const payload = call?.[1] as { device: Device; secret?: string };
    expect(payload.device.kind).toBe("serial");
    expect(payload.device).toMatchObject({ portName: "COM7", baudRate: 9600 });
    // A serial device never carries a secret across the boundary.
    expect("secret" in payload).toBe(false);
  });

  it("populates serial fields and hides SSH fields when editing a serial device", async () => {
    const container = await setup();
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${serialDevice.id}"]`,
    ).click();

    expect(q<HTMLSelectElement>(container, "#device-kind").value).toBe("serial");
    expect(q<HTMLInputElement>(container, "#device-port-name").value).toBe("COM3");
    expect(q<HTMLInputElement>(container, "#device-baud-rate").value).toBe("115200");
    expect(isHidden(container, "#ssh-fields")).toBe(true);
    expect(isHidden(container, "#serial-fields")).toBe(false);
  });
});

/** A double-click on Save (or a second Enter) while the first save is still in
 * flight must not save twice: for a new device that made two devices. */
describe("device save re-entrancy", () => {
  it("ignores a second submit while the first save is in flight", async () => {
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string, payload?: Record<string, unknown>) => {
      if (cmd === "list_devices") return [deviceA, deviceB];
      if (cmd === "save_device") {
        await gate;
        return payload?.device;
      }
      return undefined;
    });
    const container = await setup();
    q<HTMLButtonElement>(container, `.btn-edit[data-device-id="${deviceA.id}"]`).click();
    const form = q<HTMLFormElement>(container, "#device-form");

    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    release();
    await new Promise((r) => setTimeout(r, 0));

    const saves = invokeMock.mock.calls.filter(([cmd]) => cmd === "save_device");
    expect(saves).toHaveLength(1);
  });
});

describe("device editor Test connection", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) =>
      cmd === "list_devices" ? [deviceA, deviceB] : undefined,
    );
  });

  function testPayloads(): unknown[] {
    return invokeMock.mock.calls.filter(([cmd]) => cmd === "test_connection").map((call) => call[1]);
  }

  it("tests the edited form values, not the saved device", async () => {
    const container = await setup();
    q<HTMLButtonElement>(container, `.btn-edit[data-device-id="${deviceA.id}"]`).click();
    q<HTMLInputElement>(container, "#device-username").value = "fixed-user";
    q<HTMLInputElement>(container, "#device-secret").value = "fixed-pw";

    q<HTMLButtonElement>(container, ".btn-test-connection").click();
    await flush();

    expect(testPayloads()).toHaveLength(1);
    const payload = testPayloads()[0] as { device: Device; secret?: string };
    expect(payload.device).toMatchObject({ id: deviceA.id, username: "fixed-user" });
    expect(payload.secret).toBe("fixed-pw");
  });

  it("leaves the secret out when the field is empty, so the stored one applies", async () => {
    const container = await setup();
    q<HTMLButtonElement>(container, `.btn-edit[data-device-id="${deviceA.id}"]`).click();

    q<HTMLButtonElement>(container, ".btn-test-connection").click();
    await flush();

    expect(testPayloads()[0]).not.toHaveProperty("secret");
  });

  it("tests a new, unsaved device", async () => {
    const container = await setup();
    q<HTMLButtonElement>(container, ".device-add-btn").click();
    q<HTMLInputElement>(container, "#device-name").value = "New";
    q<HTMLInputElement>(container, "#device-host").value = "10.0.0.9";
    q<HTMLInputElement>(container, "#device-port").value = "22";
    q<HTMLInputElement>(container, "#device-username").value = "root";
    q<HTMLInputElement>(container, "#device-secret").value = "pw";
    const button = q<HTMLButtonElement>(container, ".btn-test-connection");

    expect(button.disabled).toBe(false);
    button.click();
    await flush();

    expect(testPayloads()).toHaveLength(1);
    expect(testPayloads()[0]).toMatchObject({ device: { id: "", host: "10.0.0.9" }, secret: "pw" });
  });

  it("shows the field errors and tests nothing when the form is invalid", async () => {
    const container = await setup();
    q<HTMLButtonElement>(container, `.btn-edit[data-device-id="${deviceA.id}"]`).click();
    q<HTMLInputElement>(container, "#device-host").value = "";

    q<HTMLButtonElement>(container, ".btn-test-connection").click();
    await flush();

    expect(testPayloads()).toHaveLength(0);
    const hostError = q<HTMLElement>(container, "#device-host").parentElement?.querySelector(".error-text");
    expect(hostError?.textContent).not.toBe("");
  });
});

/**
 * Regression: a save failure used to route through `displayFieldErrors`
 * with `field: "general"`, which maps to a `#device-general` selector that
 * does not exist anywhere in the dialog markup — a silent no-op. The fix
 * drops that dead call; the error must still reach the user, but only via
 * `onError` (the toast), never via a field error node.
 */
describe("device save failure", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [deviceA, deviceB];
      if (cmd === "save_device") {
        throw { code: "Io", message: "disk is full" };
      }
      return undefined;
    });
  });

  it("surfaces a save failure via onError and never via a dead field-error node", async () => {
    const onError = vi.fn();
    const el = (await setupManager({ onError })).container;

    q<HTMLButtonElement>(el, `.btn-edit[data-device-id="${deviceA.id}"]`).click();
    const form = q<HTMLFormElement>(el, "#device-form");
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await flush();

    expect(onError).toHaveBeenCalledWith({ code: "Io", message: "disk is full" });
    // No `.error-text` in the form ever received the failure message — there
    // is no element the old `field: "general"` mapping could have targeted.
    const errorTexts = Array.from(form.querySelectorAll(".error-text"));
    expect(errorTexts.every((n) => n.textContent === "")).toBe(true);
    // The dialog stays open on failure (only a successful save closes it).
    expect(q<HTMLElement>(el, "#device-dialog").classList.contains("dialog-hidden")).toBe(
      false,
    );
  });
});

/**
 * The ProxyJump dropdown lists the other SSH devices as jump-host
 * candidates (never the device being edited, never a serial device), and the
 * selection round-trips through save.
 */
describe("ProxyJump editor", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(
      async (cmd: string, payload?: Record<string, unknown>) => {
        if (cmd === "list_devices") return [deviceA, deviceB, serialDevice];
        if (cmd === "save_device") return (payload?.device ?? {}) as Device;
        return undefined;
      },
    );
  });

  function jumpOptionValues(container: HTMLElement): string[] {
    return Array.from(
      container.querySelectorAll<HTMLOptionElement>("#device-proxy-jump option"),
    ).map((o) => o.value);
  }

  it("offers other SSH devices as jump hosts, excluding self and serial devices", async () => {
    const container = await setup();

    // Editing deviceA: options are "None" + deviceB (SSH), never deviceA
    // (self) or the serial device.
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${deviceA.id}"]`,
    ).click();
    const values = jumpOptionValues(container);
    expect(values).toEqual(["", deviceB.id]);
    expect(values).not.toContain(deviceA.id);
    expect(values).not.toContain(serialDevice.id);
  });

  it("selects the saved jump host when editing and sends it back on save", async () => {
    // deviceA jumps through deviceB.
    const jumped: Device = { ...deviceA, proxyJump: deviceB.id };
    invokeMock.mockImplementation(
      async (cmd: string, payload?: Record<string, unknown>) => {
        if (cmd === "list_devices") return [jumped, deviceB];
        if (cmd === "save_device") return (payload?.device ?? {}) as Device;
        return undefined;
      },
    );
    const container = await setup();
    q<HTMLButtonElement>(
      container,
      `.btn-edit[data-device-id="${jumped.id}"]`,
    ).click();

    // The dropdown reflects the saved jump host.
    expect(q<HTMLSelectElement>(container, "#device-proxy-jump").value).toBe(
      deviceB.id,
    );

    q<HTMLFormElement>(container, "#device-form").dispatchEvent(
      new Event("submit", { bubbles: true, cancelable: true }),
    );
    await flush();

    const call = invokeMock.mock.calls.find((c) => c[0] === "save_device");
    const saved = (call?.[1] as { device: Device }).device;
    expect(saved.kind === "ssh" && saved.proxyJump).toBe(deviceB.id);
  });
});
