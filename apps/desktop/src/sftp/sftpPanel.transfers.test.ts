/**
 * @vitest-environment happy-dom
 *
 * Files panel transfers: file and folder downloads, uploads, the queue and progress.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import {
  sftpDownload,
  sftpDownloadDir,
  sftpUpload,
  sftpUploadDir,
  sftpExists,
  sftpCancelTransfer,
} from "../ipc";
import { chooseConflict } from "../ui/confirm";
import type { AppError } from "../ipc";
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

  it("clicking a file triggers a download when a save path is chosen", async () => {
    h.saveResult = "C:/local/readme.txt";
    await setup();
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
      ?.click();
    await flush();

    expect(sftpDownload).toHaveBeenCalledWith(
      "a",
      "/home/j/readme.txt",
      "C:/local/readme.txt",
    );
  });

  it("a cancelled save dialog does not download", async () => {
    h.saveResult = null;
    await setup();
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
      ?.click();
    await flush();

    expect(sftpDownload).not.toHaveBeenCalled();
  });

  /** Start a file download whose backend call stays pending, so its queue item
   * sits in the `active` state. Returns the resolver to finish it. */
  async function startPendingDownload(): Promise<(bytes: number) => void> {
    let resolve!: (bytes: number) => void;
    vi.mocked(sftpDownload).mockReturnValueOnce(
      new Promise<number>((res) => {
        resolve = res;
      }),
    );
    h.saveResult = "C:/local/readme.txt";
    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
      ?.click();
    await flush(); // enqueued → active, run pending
    return resolve;
  }

  it("a progress event updates the active item's bar and percentage", async () => {
    await setup();
    await browse();
    const finish = await startPendingDownload();

    const rowBefore = q(".sftp-queue-item");
    h.progressHandler?.({ deviceId: "a", direction: "download", transferred: 50, total: 100 });

    expect(q(".sftp-queue").hidden).toBe(false);
    expect(q<HTMLElement>(".sftp-queue-fill").style.width).toBe("50%");
    expect(q(".sftp-queue-pct").textContent).toBe("50%");
    // Updated in place — the row node is NOT rebuilt on a progress tick (so a
    // rapid tick can't swallow a cancel click or re-announce the aria-live row).
    expect(q(".sftp-queue-item")).toBe(rowBefore);
    finish(123);
    await flush();
  });

  it("ignores progress events for a different device", async () => {
    await setup();
    await browse();
    const finish = await startPendingDownload();

    h.progressHandler?.({ deviceId: "other", direction: "download", transferred: 50, total: 100 });
    expect(q<HTMLElement>(".sftp-queue-fill").style.width).toBe("0%");
    finish(123);
    await flush();
  });

  it("a completed download shows Done, then auto-removes its row", async () => {
    vi.useFakeTimers();
    try {
      h.saveResult = "C:/local/readme.txt";
      await setup();
      await browse();
      document
        .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
        ?.click();
      await flush(); // download resolves → done

      const item = q(".sftp-queue-item");
      expect(item.classList.contains("is-done")).toBe(true);
      expect(q(".sftp-queue-detail").textContent).toContain("Done");

      vi.advanceTimersByTime(3100);
      expect(document.querySelector(".sftp-queue-item")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("clicking cancel on an active transfer requests cancellation", async () => {
    await setup();
    await browse();
    const finish = await startPendingDownload();

    q<HTMLButtonElement>(".sftp-queue-cancel").click();
    await flush();
    expect(sftpCancelTransfer).toHaveBeenCalledWith("a");
    finish(123);
    await flush();
  });

  it("a cancelled download is shown quietly in the queue (no error toast)", async () => {
    vi.mocked(sftpDownload).mockRejectedValueOnce({
      code: "Cancelled",
      message: "transfer cancelled",
    } satisfies AppError);
    const onError = vi.fn();
    h.saveResult = "C:/local/readme.txt";

    await setup({ onError });
    await browse();
    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
      ?.click();
    await flush();

    expect(onError).not.toHaveBeenCalled();
    const item = q(".sftp-queue-item");
    expect(item.classList.contains("is-cancelled")).toBe(true);
    expect(q(".sftp-queue-detail").textContent).toBe("Transfer cancelled");
  });

  it("toggles the row hover class on mouse enter/leave and clears it on download", async () => {
    h.saveResult = null; // cancel the dialog so nothing else happens
    await setup();
    await browse();

    const row = q(".sftp-entry.is-file");
    row.dispatchEvent(new MouseEvent("mouseenter"));
    expect(row.classList.contains("hovering")).toBe(true);
    row.dispatchEvent(new MouseEvent("mouseleave"));
    expect(row.classList.contains("hovering")).toBe(false);

    // Opening the (native) download dialog clears any lingering hover so the
    // action buttons don't stay stuck visible.
    row.dispatchEvent(new MouseEvent("mouseenter"));
    q<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name").click();
    await flush();
    expect(row.classList.contains("hovering")).toBe(false);
  });

  it("reports the entries a folder download skipped", async () => {
    h.dirResult = "C:/dest";
    vi.mocked(sftpDownloadDir).mockResolvedValueOnce(["/home/j/sub/current", "/home/j/sub/broken"]);
    const onError = vi.fn();
    await setup({ onError });
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-actions .btn")
      ?.click();
    await flush();

    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: expect.stringContaining("current, broken") }),
    );
  });

  it("per-row folder download recurses into a chosen destination", async () => {
    h.dirResult = "C:/dest";
    await setup();
    await browse();

    // The folder row's download button (first action button on the dir row).
    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-actions .btn")
      ?.click();
    await flush();

    expect(sftpDownloadDir).toHaveBeenCalledWith("a", "/home/j/sub", "C:/dest/sub", "overwrite");
  });

  describe("single-file upload over an existing remote file", () => {
    afterEach(() => {
      vi.mocked(sftpExists).mockImplementation(async () => h.remoteExists);
    });

    async function upload(): Promise<void> {
      h.openResult = "C:/local/readme.txt";
      await setup();
      await browse();
      q<HTMLButtonElement>('.sftp-panel [data-action="upload"]').click();
      await flush();
    }

    it("uploads straight away when nothing is in the way", async () => {
      await upload();

      expect(chooseConflict).not.toHaveBeenCalled();
      expect(sftpUpload).toHaveBeenCalledWith("a", "C:/local/readme.txt", "/home/j/readme.txt");
    });

    it("asks first, and overwrites only when told to", async () => {
      h.remoteExists = true;
      h.conflictChoice = "overwrite";
      await upload();

      expect(chooseConflict).toHaveBeenCalledOnce();
      expect(sftpUpload).toHaveBeenCalledWith("a", "C:/local/readme.txt", "/home/j/readme.txt");
    });

    it("uploads nothing on skip or cancel", async () => {
      h.remoteExists = true;
      for (const choice of ["skip", null] as const) {
        h.conflictChoice = choice;
        vi.mocked(sftpUpload).mockClear();
        await upload();
        expect(sftpUpload, String(choice)).not.toHaveBeenCalled();
      }
    });

    it("checks for a clash when the upload starts, not when it is picked", async () => {
      // A transfer ahead in the queue may still create that very file (two
      // quick uploads of one name): checking at pick time would miss it.
      await setup();
      await browse();
      let finishDownload!: (bytes: number) => void;
      vi.mocked(sftpDownload).mockReturnValueOnce(
        new Promise<number>((resolve) => (finishDownload = resolve)),
      );
      h.saveResult = "C:/local/readme.txt";
      document.querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")?.click();
      await flush();
      h.openResult = "C:/local/readme.txt";
      q<HTMLButtonElement>('.sftp-panel [data-action="upload"]').click();
      await flush();
      expect(sftpExists).not.toHaveBeenCalled();

      finishDownload(1);
      await flush();
      expect(sftpExists).toHaveBeenCalledWith("a", "/home/j/readme.txt");
    });

    it("reports a clash check that fails instead of doing nothing", async () => {
      vi.mocked(sftpExists).mockRejectedValueOnce({ code: "Sftp", message: "not connected" });
      const onError = vi.fn();
      h.openResult = "C:/local/readme.txt";
      await setup({ onError });
      await browse();
      q<HTMLButtonElement>('.sftp-panel [data-action="upload"]').click();
      await flush();

      expect(onError).toHaveBeenCalledWith(expect.objectContaining({ message: "not connected" }));
      expect(sftpUpload).not.toHaveBeenCalled();
    });

    it("gives up looking for a free name on a server that says every name exists", async () => {
      vi.mocked(sftpExists).mockImplementation(async () => true);
      h.conflictChoice = "rename";
      const onError = vi.fn();
      h.openResult = "C:/local/readme.txt";
      await setup({ onError });
      await browse();
      q<HTMLButtonElement>('.sftp-panel [data-action="upload"]').click();
      await vi.waitFor(() => expect(onError).toHaveBeenCalled());

      expect(sftpUpload).not.toHaveBeenCalled();
    });

    it("keeps both under the first free name", async () => {
      vi.mocked(sftpExists).mockImplementation(
        async (_id: string, path: string) => path === "/home/j/readme.txt",
      );
      h.conflictChoice = "rename";
      await upload();

      expect(sftpUpload).toHaveBeenCalledWith("a", "C:/local/readme.txt", "/home/j/readme.txt (2)");
    });
  });

  it("Upload folder recurses a local folder into the current directory", async () => {
    h.uploadDirResult = "C:/local/proj";
    await setup();
    await browse();

    q<HTMLButtonElement>('.sftp-panel [data-action="upload-dir"]').click();
    await flush();

    expect(sftpUploadDir).toHaveBeenCalledWith("a", "C:/local/proj", "/home/j/proj", "overwrite");
  });

  it("reports the entries a folder upload skipped", async () => {
    h.uploadDirResult = "C:/local/proj";
    vi.mocked(sftpUploadDir).mockResolvedValueOnce(["bad\uFFFD.txt", "sub/dir\uFFFD"]);
    const onError = vi.fn();
    await setup({ onError });
    await browse();

    q<HTMLButtonElement>('.sftp-panel [data-action="upload-dir"]').click();
    await flush();

    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: expect.stringContaining("bad\uFFFD.txt, dir\uFFFD") }),
    );
  });

  it("prompts for a conflict policy when the destination already exists", async () => {
    h.dirResult = "C:/dest";
    h.localExists = true; // target already present
    h.conflictChoice = "skip";
    await setup();
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-actions .btn")
      ?.click();
    await flush();

    expect(sftpDownloadDir).toHaveBeenCalledWith("a", "/home/j/sub", "C:/dest/sub", "skip");
  });

  it("cancelling the conflict dialog aborts the transfer", async () => {
    h.dirResult = "C:/dest";
    h.localExists = true;
    h.conflictChoice = null; // user cancelled
    await setup();
    await browse();

    document
      .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-actions .btn")
      ?.click();
    await flush();

    expect(sftpDownloadDir).not.toHaveBeenCalled();
  });
});
