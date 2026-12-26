/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: finding, saving and recording the pane's output.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { h, pickTextSavePathMock, showToastMock } from "./pane.mocks.testing";

vi.mock("../ipc", async () => (await import("./pane.mocks.testing")).ipcMock);
vi.mock("../ui/confirm", async () => (await import("./pane.mocks.testing")).confirmModuleMock);
vi.mock("../ui/fileDialog", async () => (await import("./pane.mocks.testing")).fileDialogMock);
vi.mock("../ui/toast", async () => (await import("./pane.mocks.testing")).toastMock);
vi.mock("@tauri-apps/plugin-opener", async () => (await import("./pane.mocks.testing")).openerMock);

// The pane picks its session id up front; pin it so status events can target it.
beforeEach(() => {
  vi.spyOn(crypto, "randomUUID").mockReturnValue(
    h.sessionId as ReturnType<typeof crypto.randomUUID>,
  );
});

// Imported after the mock is registered so the module graph uses it.
import { TerminalPane } from "./pane";
import { connect, listDevices, saveTextFile, startRecording } from "../ipc";
import { loadCatalog, q, flush } from "./pane.testing";

describe("TerminalPane find and save output", () => {
  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(saveTextFile).mockReset().mockResolvedValue(undefined);
    pickTextSavePathMock.mockReset().mockResolvedValue("/home/me/out.txt");
    showToastMock.mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  async function newPane(): Promise<{ root: HTMLElement; pane: TerminalPane }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    return { root, pane };
  }

  async function connectPane(pane: TerminalPane): Promise<void> {
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
  }

  it("disables find and save until a terminal exists", async () => {
    const { root, pane } = await newPane();
    expect(q<HTMLButtonElement>(root, ".pane-find").disabled).toBe(true);
    expect(q<HTMLButtonElement>(root, ".pane-save-output").disabled).toBe(true);
    await connectPane(pane);
    expect(q<HTMLButtonElement>(root, ".pane-find").disabled).toBe(false);
    expect(q<HTMLButtonElement>(root, ".pane-save-output").disabled).toBe(false);
  });

  it("opens the find bar from its header button", async () => {
    const { root, pane } = await newPane();
    await connectPane(pane);
    q<HTMLButtonElement>(root, ".pane-find").click();
    expect(q<HTMLElement>(root, ".pane-search").hidden).toBe(false);
  });

  it("keeps find and save usable once the session has ended", async () => {
    const { root, pane } = await newPane();
    await connectPane(pane);
    h.statusHandler?.({ sessionId: h.sessionId, status: "exited" });
    expect(q<HTMLButtonElement>(root, ".pane-find").disabled).toBe(false);
    expect(q<HTMLButtonElement>(root, ".pane-save-output").disabled).toBe(false);
  });

  it("saves the output to the picked file, named after the device", async () => {
    const { root, pane } = await newPane();
    await connectPane(pane);
    q<HTMLButtonElement>(root, ".pane-save-output").click();
    await flush();
    expect(pickTextSavePathMock).toHaveBeenCalledWith(expect.stringMatching(/^NAS-.*\.txt$/));
    expect(saveTextFile).toHaveBeenCalledWith("/home/me/out.txt", expect.any(String));
    expect(showToastMock).toHaveBeenCalledWith(expect.stringContaining("/home/me/out.txt"), "success");
  });

  it("writes nothing when the save dialog is cancelled", async () => {
    pickTextSavePathMock.mockResolvedValue(null);
    const { root, pane } = await newPane();
    await connectPane(pane);
    q<HTMLButtonElement>(root, ".pane-save-output").click();
    await flush();
    expect(saveTextFile).not.toHaveBeenCalled();
  });

  it("reports a failed save", async () => {
    vi.mocked(saveTextFile).mockRejectedValue({ code: "Io", message: "disk full" });
    const onError = vi.fn();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onError });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await connectPane(pane);
    q<HTMLButtonElement>(root, ".pane-save-output").click();
    await flush();
    expect(onError).toHaveBeenCalledWith("disk full");
  });
});

describe("TerminalPane output recording", () => {
  beforeEach(() => {
    h.statusHandler = null;
    h.recordingFailedHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(connect).mockClear();
    vi.mocked(startRecording).mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();
  const recordButton = (root: HTMLElement) => q<HTMLButtonElement>(root, ".pane-record");

  async function connectedPane(onError?: (message: string) => void): Promise<{ root: HTMLElement; pane: TerminalPane }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onError });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    return { root, pane };
  }

  async function record(root: HTMLElement): Promise<void> {
    recordButton(root).click();
    await flush();
  }

  it("can record once a session is open", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    expect(recordButton(root).disabled).toBe(true);
    pane.assignDevice(h.device.id);
    await start(pane);
    expect(recordButton(root).disabled).toBe(false);
  });

  it("records the open session into the picked file", async () => {
    const { root } = await connectedPane();
    await record(root);
    expect(startRecording).toHaveBeenCalledWith(h.sessionId, "/home/me/rec.log");
  });

  it("a new session of the pane keeps recording into the same file", async () => {
    const { root, pane } = await connectedPane();
    await record(root);
    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });
    vi.mocked(connect).mockClear();
    await start(pane);
    expect(connect).toHaveBeenCalledWith(h.sessionId, h.device.id, expect.any(Number), expect.any(Number), "/home/me/rec.log");
  });

  it("a session opened without a recording records nothing", async () => {
    await connectedPane();
    expect(connect).toHaveBeenCalledWith(h.sessionId, h.device.id, expect.any(Number), expect.any(Number), undefined);
  });

  it("reports a recording that failed in its session", async () => {
    const onError = vi.fn();
    const { root } = await connectedPane(onError);
    await record(root);
    h.recordingFailedHandler?.({ sessionId: h.sessionId, message: "disk full" });
    expect(onError).toHaveBeenCalledWith(expect.stringContaining("disk full"));
    expect(recordButton(root).getAttribute("aria-pressed")).toBe("false");
  });
});
