/**
 * @vitest-environment happy-dom
 *
 * Files panel browsing: folders and history, the path field,
 * sort, filter, bookmarks and permissions.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { sftpList, sftpRealpath, sftpChmod, sftpBookmarkAdd, sftpBookmarkRemove } from "../ipc";
import { h } from "./sftpPanel.mocks.testing";
import { sshDevice, flush, q, setup, browse } from "./sftpPanel.testing";

vi.mock("../ipc", async () => (await import("./sftpPanel.mocks.testing")).ipcMock);
vi.mock("../ui/fileDialog", async () => (await import("./sftpPanel.mocks.testing")).fileDialogMock);
vi.mock("../ui/confirm", async () => (await import("./sftpPanel.mocks.testing")).confirmMock);
vi.mock("@tauri-apps/api/path", async () => (await import("./sftpPanel.mocks.testing")).pathMock);

describe("SftpPanel", () => {
  beforeEach(() => {
    h.devices = [sshDevice("a", "Alpha")];
    h.listResult = [
      { name: "sub", kind: "dir", size: 0 },
      { name: "readme.txt", kind: "file", size: 42, modified: 1_700_000_000 },
    ];
    h.saveResult = null;
    h.openResult = null;
    h.dirResult = null;
    h.uploadDirResult = null;
    h.localExists = false;
    h.remoteExists = false;
    h.conflictChoice = "overwrite";
    h.permsChoice = null;
    h.bookmarks = [];
    h.editCheck = "clean";
    h.editConflictChoice = null;
    vi.clearAllMocks();
  });

  it("clicking a directory descends into it", async () => {
    await setup();
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush();

    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j/sub");
  });

  it("Back returns to the previous folder, Forward re-enters, without re-pushing", async () => {
    await setup();
    await browse(); // at /home/j

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush(); // at /home/j/sub

    q<HTMLButtonElement>('.sftp-panel [data-action="back"]').click();
    await flush();
    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j");
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");

    q<HTMLButtonElement>('.sftp-panel [data-action="forward"]').click();
    await flush();
    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j/sub");
  });

  it("a folder that fails to open is not added to history", async () => {
    await setup();
    await browse(); // at /home/j
    vi.mocked(sftpList).mockRejectedValueOnce({ code: "Sftp", message: "permission denied" });

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush();

    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");
    expect(q<HTMLButtonElement>('.sftp-panel [data-action="back"]').disabled).toBe(true);
  });

  it("a Back that fails to list keeps the history where it was", async () => {
    await setup();
    await browse(); // at /home/j
    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush(); // at /home/j/sub
    vi.mocked(sftpList).mockRejectedValueOnce({ code: "Sftp", message: "timed out" });
    q<HTMLButtonElement>('.sftp-panel [data-action="back"]').click();
    await flush();

    q<HTMLButtonElement>('.sftp-panel [data-action="back"]').click();
    await flush();

    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j");
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");
  });

  it("typing a directory path and pressing Enter navigates there", async () => {
    await setup();
    await browse();

    const path = q<HTMLInputElement>(".sftp-path");
    path.value = "/var/log";
    path.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
    );
    await flush();

    expect(sftpRealpath).toHaveBeenCalledWith("a", "/var/log");
    expect(sftpList).toHaveBeenLastCalledWith("a", "/var/log");
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/var/log");
  });

  it("typing a file path navigates to its parent folder", async () => {
    await setup();
    await browse();

    vi.mocked(sftpList).mockRejectedValueOnce(new Error("not a directory"));

    const path = q<HTMLInputElement>(".sftp-path");
    path.value = "/etc/hosts";
    path.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
    );
    await flush();

    expect(sftpList).toHaveBeenLastCalledWith("a", "/etc");
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/etc");
  });

  it("Back is disabled at the start of history and Forward at the end", async () => {
    await setup();
    await browse(); // home only → both ends

    const back = q<HTMLButtonElement>('.sftp-panel [data-action="back"]');
    const forward = q<HTMLButtonElement>('.sftp-panel [data-action="forward"]');
    expect(back.disabled).toBe(true);
    expect(forward.disabled).toBe(true);

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush();
    expect(back.disabled).toBe(false);
    expect(forward.disabled).toBe(true);

    back.click();
    await flush();
    expect(forward.disabled).toBe(false);
  });

  it("a click landing on a toolbar button's SVG icon still navigates", async () => {
    await setup();
    await browse();
    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")
      ?.click();
    await flush(); // at /home/j/sub, Back enabled

    const backSvg = document.querySelector('.sftp-panel [data-action="back"] svg');
    expect(backSvg).not.toBeNull();
    backSvg?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j");
  });

  /* ----- sort / filter / bookmarks / permissions ------------------------- */

  function entryNames(): (string | null)[] {
    return [...document.querySelectorAll(".sftp-entry-name")].map((e) => e.textContent);
  }

  it("the filter narrows the visible entries by name", async () => {
    h.listResult = [
      { name: "alpha.txt", kind: "file", size: 1 },
      { name: "beta.txt", kind: "file", size: 2 },
      { name: "gamma.log", kind: "file", size: 3 },
    ];
    await setup();
    await browse();
    const filter = q<HTMLInputElement>(".sftp-filter");
    filter.value = "beta";
    filter.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    expect(entryNames()).toEqual(["beta.txt"]);
  });

  it("sorting by size toggles asc/desc, with folders staying on top", async () => {
    h.listResult = [
      { name: "big.bin", kind: "file", size: 300 },
      { name: "small.bin", kind: "file", size: 10 },
      { name: "zzz", kind: "dir", size: 0 },
    ];
    await setup();
    await browse();
    const sizeBtn = q<HTMLButtonElement>('[data-action="sort"][data-sort="size"]');
    sizeBtn.click();
    await flush();
    expect(entryNames()).toEqual(["zzz", "small.bin", "big.bin"]); // asc, dir first
    sizeBtn.click();
    await flush();
    expect(entryNames()).toEqual(["zzz", "big.bin", "small.bin"]); // desc, dir still first
  });

  it("shows the permission string in an entry's metadata", async () => {
    h.listResult = [{ name: "f", kind: "file", size: 1, mode: 0o640 }];
    await setup();
    await browse();
    expect(q(".sftp-entry-meta").textContent).toContain("rw-r-----");
  });

  it("the permissions dialog applies the chosen mode via chmod", async () => {
    h.listResult = [{ name: "script.sh", kind: "file", size: 5, mode: 0o644 }];
    h.permsChoice = 0o755;
    await setup();
    await browse();
    q<HTMLButtonElement>('.sftp-entry.is-file [aria-label="Permissions"]').click();
    await flush();
    expect(sftpChmod).toHaveBeenCalledWith("a", "/home/j/script.sh", 0o755);
  });

  it("hides the permissions button on symlink rows (SETSTAT follows the link)", async () => {
    h.listResult = [
      { name: "link", kind: "symlink", size: 0, mode: 0o777 },
      { name: "real", kind: "file", size: 1, mode: 0o644 },
    ];
    await setup();
    await browse();
    const symRow = q(".sftp-entry.is-symlink");
    expect(symRow.querySelector('[aria-label="Permissions"]')).toBeNull();
    // A real file still gets one.
    expect(
      document.querySelector('.sftp-entry.is-file [aria-label="Permissions"]'),
    ).not.toBeNull();
  });

  it("bookmarking adds a chip; it navigates on click and is removed via ×", async () => {
    await setup();
    await browse(); // cwd = /home/j
    q<HTMLButtonElement>(".sftp-bookmark-toggle").click();
    await flush();
    expect(sftpBookmarkAdd).toHaveBeenCalledWith("a", "/home/j");

    const chip = q<HTMLButtonElement>(".sftp-bookmark-go");
    expect(chip.dataset.path).toBe("/home/j");
    chip.click();
    await flush();
    expect(sftpList).toHaveBeenLastCalledWith("a", "/home/j");

    q<HTMLButtonElement>(".sftp-bookmark-del").click();
    await flush();
    expect(sftpBookmarkRemove).toHaveBeenCalledWith("a", "/home/j");
    expect(document.querySelector(".sftp-bookmark")).toBeNull();
  });

  it("loads a device's existing bookmarks on connect", async () => {
    h.bookmarks = ["/etc", "/var/log"];
    await setup();
    await browse();
    const labels = [...document.querySelectorAll(".sftp-bookmark-go")].map((e) => e.textContent);
    expect(labels).toEqual(["etc", "log"]);
  });

  it("picks up bookmarks another instance saved when refreshed", async () => {
    const panel = await setup();
    await browse();
    h.bookmarks = ["/srv"];

    await panel.reloadConfig();

    const labels = [...document.querySelectorAll(".sftp-bookmark-go")].map((e) => e.textContent);
    expect(labels).toEqual(["srv"]);
  });
});
