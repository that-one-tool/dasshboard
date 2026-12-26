/** @vitest-environment happy-dom */
import { describe, it, expect, vi, beforeEach } from "vitest";

const ipc = vi.hoisted(() => ({
  sftpEditOpen: vi.fn(async (deviceId: string, remotePath: string) => ({
    editId: `${deviceId}:${remotePath}`,
    deviceId,
    remotePath,
    name: remotePath.slice(1),
  })),
  sftpEditLaunch: vi.fn(async () => {}),
  sftpEditCheck: vi.fn(async () => "clean"),
  sftpEditUpload: vi.fn(async () => "uploaded"),
  sftpEditDiscard: vi.fn(async () => {}),
  sftpEditClose: vi.fn(async () => {}),
  sftpEditableSize: vi.fn(async () => 1),
}));
vi.mock("../../ipc", () => ipc);

import { PanelEdits } from "./panelEdits";
import { PanelFeedback } from "./panelFeedback";

async function setup(listed: string[] = ["a", "b"]) {
  const container = document.createElement("div");
  const hooks = { notifyError: vi.fn(), notifySuccess: vi.fn(), resync: vi.fn() };
  const onChange = vi.fn();
  const edits = new PanelEdits({
    container: () => container,
    feedback: new PanelFeedback(hooks),
    runTransfer: (spec) => spec.run(),
    isListed: (deviceId) => listed.includes(deviceId),
    onChange,
  });
  await edits.sessions.open("a", "/one", "one");
  await edits.sessions.open("b", "/two", "two");
  return { edits, container, onChange, hooks };
}

const names = (container: HTMLElement): string[] =>
  [...container.querySelectorAll(".sftp-edit-name")].map((name) => name.textContent ?? "");

describe("PanelEdits", () => {
  beforeEach(() => vi.clearAllMocks());

  it("lists the open edits and tells of each change", async () => {
    const { container, onChange } = await setup();
    expect(names(container)).toEqual(["one", "two"]);
    expect(onChange).toHaveBeenCalled();
  });

  it("ends a released device's edits, unless they stay", async () => {
    const { edits, container } = await setup();
    edits.release("a", true);
    expect(edits.hasEdits("a")).toBe(true);
    edits.release("a", false);
    expect(edits.hasEdits("a")).toBe(false);
    expect(names(container)).toEqual(["two"]);
  });

  it("closes the edits of devices no longer listed", async () => {
    const { edits, container } = await setup(["b"]);
    await edits.endUnlisted();
    expect(ipc.sftpEditClose).toHaveBeenCalledExactlyOnceWith("a:/one");
    expect(names(container)).toEqual(["two"]);
  });

  it("uploads a save of an edit, and the waiting ones of a device", async () => {
    const { edits, hooks } = await setup();
    await edits.handleChange("a:/one");
    expect(ipc.sftpEditUpload).toHaveBeenCalledWith("a:/one", false);
    ipc.sftpEditCheck.mockRejectedValueOnce({ code: "Sftp", message: "down" });
    await edits.handleChange("b:/two");
    expect(edits.unsyncedCount("b")).toBe(1);
    expect(hooks.resync).toHaveBeenCalled();
    await edits.syncUnsynced("b");
    expect(edits.unsyncedCount("b")).toBe(0);
  });

  it("the list's Stop button ends the edit", async () => {
    const { container } = await setup();
    container.querySelector<HTMLButtonElement>(".sftp-edit-stop")?.click();
    await vi.waitFor(() => expect(names(container)).toEqual(["two"]));
    container.querySelector<HTMLButtonElement>(".sftp-edit-name")?.click();
    expect(ipc.sftpEditLaunch).toHaveBeenCalledWith("b:/two");
  });
});
