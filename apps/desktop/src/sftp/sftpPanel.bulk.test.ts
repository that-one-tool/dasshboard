/**
 * @vitest-environment happy-dom
 *
 * Files panel multi-select: bulk operations, and cut and paste.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { sftpDownload, sftpDownloadDir, sftpRemove, sftpRename } from "../ipc";
import { chooseConflict, confirm } from "../ui/confirm";
import { pickDownloadDirPath } from "../ui/fileDialog";
import { t } from "../i18n";
import { h } from "./sftpPanel.mocks.testing";
import { sshDevice, flush, q, setup, browse, checks } from "./sftpPanel.testing";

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

  /* ----- multi-select + bulk operations ---------------------------------- */

  function check(i: number): HTMLInputElement {
    const el = checks()[i];
    if (!el) throw new Error(`missing checkbox ${i}`);
    return el;
  }

  it("selecting rows updates the bulk-bar count; select-all toggles everything", async () => {
    await setup();
    await browse(); // entries: [sub (dir), readme.txt (file)]

    check(1).click();
    expect(q(".sftp-sel-count").textContent).toBe("1 selected");

    q<HTMLButtonElement>('[data-action="select-all"]').click();
    expect(q(".sftp-sel-count").textContent).toBe("2 selected");
    expect(checks().every((c) => c.checked)).toBe(true);

    q<HTMLButtonElement>('[data-action="select-all"]').click();
    expect(checks().some((c) => c.checked)).toBe(false);
  });

  it("bulk delete removes each selected entry, recursively for folders", async () => {
    await setup();
    await browse();
    check(0).click(); // sub (dir)
    check(1).click(); // readme.txt (file)

    q<HTMLButtonElement>('[data-action="bulk-delete"]').click();
    await flush();

    expect(sftpRemove).toHaveBeenCalledWith("a", "/home/j/sub", true, true);
    expect(sftpRemove).toHaveBeenCalledWith("a", "/home/j/readme.txt", false, false);
  });

  it("bulk download fetches files directly and folders recursively into the chosen folder", async () => {
    h.dirResult = "C:/dest";
    await setup();
    await browse();
    check(0).click(); // sub (dir) — recursive download
    check(1).click(); // readme.txt (file)

    q<HTMLButtonElement>('[data-action="bulk-download"]').click();
    await flush();

    expect(sftpDownload).toHaveBeenCalledWith("a", "/home/j/readme.txt", "C:/dest/readme.txt");
    expect(sftpDownloadDir).toHaveBeenCalledWith("a", "/home/j/sub", "C:/dest/sub", "overwrite");
  });

  it("bulk download queues nothing when the connection closed while the folder dialog was open", async () => {
    await setup();
    await browse();
    check(1).click(); // readme.txt (file)
    vi.mocked(pickDownloadDirPath).mockImplementationOnce(async () => {
      q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
      await flush();
      return "C:/dest";
    });

    q<HTMLButtonElement>('[data-action="bulk-download"]').click();
    // A "never happens" check: let every pending step of the flow run first.
    for (let i = 0; i < 3; i++) await new Promise((resolve) => setTimeout(resolve, 0));

    expect(sftpDownload).not.toHaveBeenCalled();
    expect(document.querySelector(".sftp-queue-item")).toBeNull();
  });

  describe("a connection that changed while a bulk action's dialog was open", () => {
    async function selectDevice(id: string): Promise<void> {
      const select = q<HTMLSelectElement>(".sftp-device-select");
      select.value = id;
      select.dispatchEvent(new Event("change", { bubbles: true }));
      await flush();
    }

    // A "never happens" check: let every pending step of the flow run first.
    async function settle(): Promise<void> {
      for (let i = 0; i < 3; i++) await new Promise((resolve) => setTimeout(resolve, 0));
    }

    beforeEach(() => {
      h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    });

    it("bulk delete removes nothing when the connection closed during the confirmation", async () => {
      await setup();
      await browse();
      check(1).click();
      vi.mocked(confirm).mockImplementationOnce(async () => {
        q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
        await flush();
        return true;
      });

      q<HTMLButtonElement>('[data-action="bulk-delete"]').click();
      await settle();

      expect(sftpRemove).not.toHaveBeenCalled();
    });

    it("bulk delete removes nothing on another device connected meanwhile", async () => {
      await setup();
      await browse();
      check(1).click();
      vi.mocked(confirm).mockImplementationOnce(async () => {
        await selectDevice("b");
        return true;
      });

      q<HTMLButtonElement>('[data-action="bulk-delete"]').click();
      await settle();

      expect(sftpRemove).not.toHaveBeenCalled();
    });

    it("bulk download queues nothing when the device changed during the conflict choice", async () => {
      h.dirResult = "C:/dest";
      h.localExists = true;
      await setup();
      await browse();
      check(1).click();
      vi.mocked(chooseConflict).mockImplementationOnce(async () => {
        await selectDevice("b");
        return "overwrite";
      });

      q<HTMLButtonElement>('[data-action="bulk-download"]').click();
      await settle();

      expect(sftpDownload).not.toHaveBeenCalled();
    });

    it("bulk download queues nothing for another device connected meanwhile", async () => {
      await setup();
      await browse();
      check(1).click();
      vi.mocked(pickDownloadDirPath).mockImplementationOnce(async () => {
        await selectDevice("b");
        return "C:/dest";
      });

      q<HTMLButtonElement>('[data-action="bulk-download"]').click();
      await settle();

      expect(sftpDownload).not.toHaveBeenCalled();
    });
  });

  it("bulk download gives up looking for a free local name when every name exists", async () => {
    h.dirResult = "C:/dest";
    h.localExists = true;
    h.conflictChoice = "rename";
    const onError = vi.fn();
    await setup({ onError });
    await browse();
    check(1).click(); // readme.txt (file)

    q<HTMLButtonElement>('[data-action="bulk-download"]').click();
    await vi.waitFor(() => expect(onError).toHaveBeenCalled());

    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: t("sftp.download.noFreeName", { name: "readme.txt" }) }),
    );
    expect(sftpDownload).not.toHaveBeenCalled();
  });

  describe("a name that can't be a local file name (path traversal)", () => {
    const unsafe = "..\\..\\Startup\\x.bat";

    it("refuses a bulk download that includes it, downloading nothing", async () => {
      h.dirResult = "C:/dest";
      h.listResult = [
        { name: "ok.txt", kind: "file", size: 1 },
        { name: unsafe, kind: "file", size: 1 },
      ];
      const onError = vi.fn();
      await setup({ onError });
      await browse();
      q<HTMLButtonElement>('[data-action="select-all"]').click();

      q<HTMLButtonElement>('[data-action="bulk-download"]').click();
      await flush();

      expect(sftpDownload).not.toHaveBeenCalled();
      expect(onError).toHaveBeenCalledWith(
        expect.objectContaining({ message: expect.stringContaining(unsafe) }),
      );
    });

    it("refuses a folder download", async () => {
      h.dirResult = "C:/dest";
      h.listResult = [{ name: unsafe, kind: "dir", size: 0 }];
      const onError = vi.fn();
      await setup({ onError });
      await browse();

      document
        .querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-actions .btn")
        ?.click();
      await flush();

      expect(sftpDownloadDir).not.toHaveBeenCalled();
      expect(onError).toHaveBeenCalledOnce();
    });

    it("refuses a single-file download before opening the save dialog", async () => {
      h.saveResult = "C:/local/x.bat";
      h.listResult = [{ name: unsafe, kind: "file", size: 1 }];
      const onError = vi.fn();
      await setup({ onError });
      await browse();

      document
        .querySelector<HTMLButtonElement>(".sftp-entry.is-file .sftp-entry-name")
        ?.click();
      await flush();

      expect(sftpDownload).not.toHaveBeenCalled();
      expect(onError).toHaveBeenCalledOnce();
    });
  });

  it("cut then paste moves entries via server-side rename", async () => {
    await setup();
    await browse();
    check(1).click(); // readme.txt

    q<HTMLButtonElement>('[data-action="bulk-cut"]').click();
    await flush();
    // Paste is hidden in the source directory (a move there is a no-op).
    expect(q<HTMLButtonElement>(".sftp-bulk-paste").hidden).toBe(true);

    // The destination (sub) has a collision-free listing so the move proceeds.
    h.listResult = [{ name: "keep", kind: "dir", size: 0 }];
    document.querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")?.click();
    await flush();
    expect(q<HTMLButtonElement>(".sftp-bulk-paste").hidden).toBe(false);

    q<HTMLButtonElement>('[data-action="bulk-paste"]').click();
    await flush();
    expect(sftpRename).toHaveBeenCalledWith("a", "/home/j/readme.txt", "/home/j/sub/readme.txt");
  });

  it("paste refuses moving a folder into itself/a descendant", async () => {
    await setup();
    await browse();
    check(0).click(); // sub (dir)
    q<HTMLButtonElement>('[data-action="bulk-cut"]').click();
    await flush();

    // Navigate into the cut folder, then attempt to paste it into itself.
    document.querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")?.click();
    await flush();
    q<HTMLButtonElement>('[data-action="bulk-paste"]').click();
    await flush();

    expect(sftpRename).not.toHaveBeenCalled();
  });

  it("paste skips a name that already exists in the destination", async () => {
    await setup();
    await browse();
    check(1).click(); // readme.txt
    q<HTMLButtonElement>('[data-action="bulk-cut"]').click();
    await flush();

    // sub's listing still contains readme.txt (default mock) → collision → skip.
    document.querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")?.click();
    await flush();
    q<HTMLButtonElement>('[data-action="bulk-paste"]').click();
    await flush();

    expect(sftpRename).not.toHaveBeenCalled();
  });

  it("navigating clears the selection", async () => {
    await setup();
    await browse();
    check(1).click();
    expect(q(".sftp-sel-count").textContent).toBe("1 selected");

    document.querySelector<HTMLButtonElement>(".sftp-entry.is-dir .sftp-entry-name")?.click();
    await flush();
    expect(checks().some((c) => c.checked)).toBe(false);
  });
});
