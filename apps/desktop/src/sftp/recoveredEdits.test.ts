/**
 * @vitest-environment happy-dom
 */
import { describe, it, expect, vi, beforeEach } from "vitest";

const ipc = vi.hoisted(() => ({ recoveredEdits: vi.fn(), dismissRecoveredEdits: vi.fn() }));
vi.mock("../ipc", () => ipc);
const revealItemInDir = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-opener", () => ({ revealItemInDir }));

import { showRecoveredEdits } from "./recoveredEdits";

const FOLDER = "/data/recovered-edits";
const onError = vi.fn();

function keep(...remotePaths: string[]): void {
  const files = remotePaths.map((remotePath) => ({ name: "a.conf", remotePath }));
  ipc.recoveredEdits.mockResolvedValue({ folder: FOLDER, files });
}

async function openDialog(): Promise<{ done: Promise<void>; message: HTMLElement }> {
  const done = showRecoveredEdits({ onError });
  const message = await vi.waitFor(() => {
    const element = document.querySelector<HTMLElement>(".confirm-message");
    if (!element) throw new Error("no dialog yet");
    return element;
  });
  return { done, message };
}

function click(action: "confirm" | "cancel"): void {
  document.querySelector<HTMLButtonElement>(`[data-action="${action}"]`)?.click();
}

function pressEscape(): void {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
}

async function listedLines(): Promise<string[]> {
  const { done, message } = await openDialog();
  const lines = (message.textContent ?? "").split("\n");
  click("cancel");
  await done;
  return lines;
}

beforeEach(() => {
  document.body.innerHTML = "";
  vi.resetAllMocks();
});

describe("telling about edits that were not uploaded", () => {
  it("shows nothing when there is nothing to tell", async () => {
    ipc.recoveredEdits.mockResolvedValue(null);
    await showRecoveredEdits({ onError });
    expect(document.querySelector(".confirm-message")).toBeNull();
    expect(ipc.dismissRecoveredEdits).not.toHaveBeenCalled();
  });

  it("names the folder and each remote path", async () => {
    keep("/etc/a.conf", "/etc/b.conf");
    const lines = await listedLines();
    expect(lines[0]).toContain(FOLDER);
    expect(lines.slice(1)).toEqual(["• /etc/a.conf", "• /etc/b.conf"]);
  });

  it("lists 8 files and counts the rest", async () => {
    keep(...Array.from({ length: 10 }, (_, index) => `/f${index}`));
    const lines = await listedLines();
    expect(lines).toHaveLength(10);
    expect(lines[8]).toBe("• /f7");
    expect(lines[9]).toBe("…and 2 more files");
  });

  it("keeps a path with line breaks and control characters on one line", async () => {
    keep("/tmp/a\r\n• /etc/passwd\u2028b\u0007\u0085c");
    const lines = await listedLines();
    expect(lines.slice(1)).toEqual(["• /tmp/a • /etc/passwd bc"]);
  });

  it("shows markup in a path as text", async () => {
    keep("/tmp/<img src=x>");
    const { done, message } = await openDialog();
    expect(message.textContent).toContain("/tmp/<img src=x>");
    expect(message.querySelector("img")).toBeNull();
    click("cancel");
    await done;
  });

  it.each([
    ["Close", () => click("cancel")],
    ["Escape", pressEscape],
  ])("dismisses once on %s without opening the folder", async (_answer, answer) => {
    keep("/etc/a.conf");
    const { done } = await openDialog();
    answer();
    await done;
    expect(ipc.dismissRecoveredEdits).toHaveBeenCalledTimes(1);
    expect(revealItemInDir).not.toHaveBeenCalled();
  });

  it("opens the folder on Show folder, then dismisses once", async () => {
    keep("/etc/a.conf");
    const { done } = await openDialog();
    click("confirm");
    await done;
    expect(revealItemInDir).toHaveBeenCalledWith(FOLDER);
    expect(ipc.dismissRecoveredEdits).toHaveBeenCalledTimes(1);
  });

  it("reports a folder that can't be opened and tells again next time", async () => {
    keep("/etc/a.conf");
    revealItemInDir.mockRejectedValue("no file manager");
    const { done } = await openDialog();
    click("confirm");
    await done;
    expect(onError).toHaveBeenCalledWith({ code: "Io", message: "no file manager" });
    expect(ipc.dismissRecoveredEdits).not.toHaveBeenCalled();
  });

  it("reports a failure to read the list", async () => {
    ipc.recoveredEdits.mockRejectedValue({ code: "Io", message: "unreadable" });
    await showRecoveredEdits({ onError });
    expect(onError).toHaveBeenCalledWith({ code: "Io", message: "unreadable" });
  });

  it("reports a failure to dismiss", async () => {
    keep("/etc/a.conf");
    ipc.dismissRecoveredEdits.mockRejectedValue({ code: "Io", message: "read-only" });
    const { done } = await openDialog();
    click("cancel");
    await done;
    expect(onError).toHaveBeenCalledWith({ code: "Io", message: "read-only" });
  });
});
