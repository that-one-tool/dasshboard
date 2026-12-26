/** @vitest-environment happy-dom */
import { describe, it, expect, vi, beforeEach } from "vitest";
import type { SftpEntry } from "../../ipc";

const h = vi.hoisted(() => ({ listing: [] as SftpEntry[] }));

vi.mock("../../ipc", () => ({
  sftpList: vi.fn(async () => h.listing),
  sftpRealpath: vi.fn(async (_id: string, path: string) => path),
  sftpRename: vi.fn(async () => {}),
  sftpRemove: vi.fn(async () => {}),
}));
vi.mock("../../ui/confirm", () => ({ confirm: vi.fn(async () => true) }));

import { sftpList, sftpRealpath, sftpRemove, sftpRename } from "../../ipc";
import { t } from "../../i18n";
import { BulkActions, type BulkDeps } from "./bulkActions";
import { DirectoryBrowser } from "./directoryBrowser";
import { DirHistory } from "./dirHistory";
import { EntryList } from "./entryList";
import type { EntryRowActions } from "./entryRow";
import { MoveClipboard } from "./moveClipboard";
import { PanelControls } from "./panelControls";
import { buildPanelElements } from "./panelElements";
import { PanelFeedback } from "./panelFeedback";
import { PanelSession } from "./panelSession";

const file = (name: string): SftpEntry => ({ name, kind: "file", size: 1 });
const place = { deviceId: "a", dir: "/home" };

async function setup() {
  const els = buildPanelElements(document.createElement("aside"));
  const session = new PanelSession();
  session.markConnected("a");
  const history = new DirHistory();
  const controls = new PanelControls(() => els, session, history);
  const list = new EntryList({ els: () => els, rowActions: { isBusy: () => false } as EntryRowActions, canPaste: () => false });
  const hooks = { notifyError: vi.fn(), notifySuccess: vi.fn(), resync: vi.fn() };
  const feedback = new PanelFeedback(hooks);
  const browser = new DirectoryBrowser({ els: () => els, session, controls, history, list, feedback, onListed: vi.fn() });
  await browser.loadDir("/home");
  vi.mocked(sftpList).mockClear();
  return { els, session, controls, list, hooks, feedback, browser };
}

type Panel = Awaited<ReturnType<typeof setup>>;

/** The panel leaves device A and is busy connecting to B, as `PanelConnection` does it. */
function moveToB({ session, controls, browser }: Panel): void {
  session.markDisconnected();
  controls.setBusy(false);
  browser.showConnecting("Beta");
  session.markConnected("b");
  controls.setBusy(true);
}

function pending(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => (resolve = done));
  return { promise, resolve };
}

function ticked(els: { list: HTMLElement }): boolean[] {
  return [...els.list.querySelectorAll<HTMLInputElement>(".sftp-entry-check")].map((box) => box.checked);
}

beforeEach(() => {
  h.listing = [file("a.txt"), file("b.txt"), file("c.txt")];
  vi.clearAllMocks();
});

describe("DirectoryBrowser.applyInPlace", () => {
  it("is busy during the operation and released after the re-list", async () => {
    const { controls, browser } = await setup();
    const operation = pending();
    const applying = browser.applyInPlace(place, () => operation.promise);
    expect(controls.isBusy()).toBe(true);
    operation.resolve();
    await applying;
    expect(sftpList).toHaveBeenCalledWith("a", "/home");
    expect(controls.isBusy()).toBe(false);
  });

  it("does nothing for a place no longer shown", async () => {
    const { controls, browser } = await setup();
    const operation = vi.fn(async () => {});
    await browser.applyInPlace({ deviceId: "a", dir: "/etc" }, operation);
    expect(operation).not.toHaveBeenCalled();
    expect(sftpList).not.toHaveBeenCalled();
    expect(controls.isBusy()).toBe(false);
  });

  it("lets a failure through, released and without re-listing", async () => {
    const { controls, browser } = await setup();
    const failing = browser.applyInPlace(place, () => Promise.reject(new Error("denied")));
    await expect(failing).rejects.toThrow("denied");
    expect(controls.isBusy()).toBe(false);
    expect(sftpList).not.toHaveBeenCalled();
  });

  it("lists nothing after a disconnect during the operation", async () => {
    const { session, controls, browser } = await setup();
    await browser.applyInPlace(place, async () => {
      session.markDisconnected();
      controls.setBusy(false);
    });
    expect(sftpList).not.toHaveBeenCalled();
    expect(controls.isBusy()).toBe(false);
  });

  it("leaves another device's busy state alone", async () => {
    const panel = await setup();
    await panel.browser.applyInPlace(place, async () => moveToB(panel));
    expect(panel.controls.isBusy()).toBe(true);
    expect(sftpList).not.toHaveBeenCalled();
  });

  it("leaves another device's busy state alone when it takes over during the re-list", async () => {
    const panel = await setup();
    vi.mocked(sftpList).mockImplementationOnce(async () => (moveToB(panel), h.listing));
    await panel.browser.applyInPlace(place, async () => {});
    expect(panel.controls.isBusy()).toBe(true);
  });
});

describe("an operation that ends after a switch to another device", () => {
  function expectBUntouched({ controls }: Panel): void {
    expect(controls.isBusy()).toBe(true);
    expect(vi.mocked(sftpList).mock.calls.filter(([deviceId]) => deviceId === "b")).toEqual([]);
  }

  const bulkOf = ({ session, controls, list, browser, feedback }: Panel, clipboard = new MoveClipboard()) =>
    new BulkActions({ session, controls, list, browser, feedback, clipboard } as unknown as BulkDeps);

  it("does not open a path typed on the one left", async () => {
    const panel = await setup();
    vi.mocked(sftpRealpath).mockImplementationOnce(async () => (moveToB(panel), "/onlyA"));
    await panel.browser.goToPath("/onlyA");
    expectBUntouched(panel);
  });

  it("does not list or release it after a move", async () => {
    const panel = await setup();
    const clipboard = new MoveClipboard();
    clipboard.cut({ deviceId: "a", dir: "/srv", names: ["z.txt"] });
    vi.mocked(sftpRename).mockImplementationOnce(async () => moveToB(panel));
    await bulkOf(panel, clipboard).paste();
    expectBUntouched(panel);
  });

  it("does not list or release it after a delete", async () => {
    const panel = await setup();
    panel.list.toggleAll();
    vi.mocked(sftpRemove).mockImplementationOnce(async () => moveToB(panel));
    await bulkOf(panel).delete();
    expectBUntouched(panel);
  });
});

describe("DirectoryBrowser ticks", () => {
  async function tickAll(): Promise<Panel> {
    const panel = await setup();
    panel.list.toggleAll();
    return panel;
  }

  async function refresh({ controls, browser }: Panel): Promise<void> {
    browser.refreshIfShowing("a", "/home");
    await vi.waitFor(() => expect(controls.isBusy()).toBe(false));
  }

  it("survive the refresh after an upload", async () => {
    const panel = await tickAll();
    h.listing = [...h.listing, file("new.txt")];
    await refresh(panel);
    expect(ticked(panel.els)).toEqual([true, true, true, false]);
    expect(panel.els.selCount.textContent).toBe("3 selected");
    expect(panel.els.selectAll.checked).toBe(false);
    expect(panel.els.selectAll.indeterminate).toBe(true);
  });

  it("drop an entry gone from the listing", async () => {
    const panel = await tickAll();
    h.listing = [file("a.txt"), file("c.txt")];
    await refresh(panel);
    expect(panel.list.selection.names()).toEqual(["a.txt", "c.txt"]);
    expect(panel.els.selCount.textContent).toBe("2 selected");
    expect(panel.els.selectAll.checked).toBe(true);
  });

  it("stay only on rows the filter shows", async () => {
    const panel = await setup();
    panel.els.filter.value = "a";
    panel.browser.setFilter("a");
    panel.list.toggleAll();
    h.listing = [file("b.txt")];
    await refresh(panel);
    expect(panel.list.selection.size).toBe(0);
    expect(panel.els.selCount.textContent).toBe(t("sftp.selectAll"));
  });

  it("still match the rows when the refresh fails", async () => {
    const panel = await tickAll();
    vi.mocked(sftpList).mockRejectedValueOnce(new Error("lost"));
    await refresh(panel);
    expect(ticked(panel.els)).toEqual([true, true, true]);
    expect(panel.list.selected()).toHaveLength(3);
  });

  it("do not anchor a shift-click on the rows before the refresh", async () => {
    const panel = await setup();
    panel.list.toggleCheck(2, false);
    h.listing = [file("0.txt"), ...h.listing];
    await refresh(panel);
    panel.list.toggleCheck(0, true);
    expect(panel.list.selection.names()).toEqual(["c.txt", "0.txt"]);
  });

  it("are cleared by Refresh, navigation and the re-list after an operation", async () => {
    const panel = await tickAll();
    await panel.browser.reload();
    expect(panel.list.selection.size).toBe(0);
    panel.list.toggleAll();
    await panel.browser.goTo("/etc");
    expect(panel.list.selection.size).toBe(0);
    panel.list.toggleAll();
    await panel.browser.applyInPlace({ deviceId: "a", dir: "/etc" }, async () => {});
    expect(panel.list.selection.size).toBe(0);
  });
});

describe("a move into a filtered directory", () => {
  async function pasteWhileFiltered(name: string): Promise<Panel> {
    const panel = await setup();
    const { session, controls, list, browser, feedback } = panel;
    const clipboard = new MoveClipboard();
    clipboard.cut({ deviceId: "a", dir: "/srv", names: [name] });
    browser.setFilter("b");
    const bulk = new BulkActions({ session, controls, list, browser, feedback, clipboard } as unknown as BulkDeps);
    await bulk.paste();
    return panel;
  }

  it("is refused when the filter hides a file of the same name", async () => {
    const { hooks, browser } = await pasteWhileFiltered("a.txt");
    expect(sftpRename).not.toHaveBeenCalled();
    expect(hooks.notifyError).toHaveBeenCalledWith(expect.objectContaining({ message: t("sftp.move.exists") }));
    expect([...browser.names()]).toEqual(["a.txt", "b.txt", "c.txt"]);
  });

  it("goes through without a clash", async () => {
    await pasteWhileFiltered("z.txt");
    expect(sftpRename).toHaveBeenCalledWith("a", "/srv/z.txt", "/home/z.txt");
  });
});
