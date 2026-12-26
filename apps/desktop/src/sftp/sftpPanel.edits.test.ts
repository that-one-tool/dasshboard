/**
 * @vitest-environment happy-dom
 *
 * Files panel edit in place: editing remote files and what keeps them open.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { sftpDisconnect, sftpEditOpen, sftpEditUpload, sftpEditClose } from "../ipc";
import { confirm } from "../ui/confirm";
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

  /* ----- edit in place ---------------------------------------------------- */

  function editButton(rowSel: string): HTMLButtonElement | null {
    return document.querySelector<HTMLButtonElement>(`${rowSel} [aria-label="Edit"]`);
  }

  async function editReadme(): Promise<void> {
    editButton(".sftp-entry.is-file")?.click();
    await flush();
  }

  it("offers Edit on files but not on folders", async () => {
    await setup();
    await browse();

    expect(editButton(".sftp-entry.is-file")).not.toBeNull();
    expect(editButton(".sftp-entry.is-dir")).toBeNull();
  });

  it("Edit opens the file through the transfer queue and lists it as being edited", async () => {
    await setup();
    await browse();

    await editReadme();

    expect(sftpEditOpen).toHaveBeenCalledWith("a", "/home/j/readme.txt");
    expect(q(".sftp-edits").hidden).toBe(false);
    expect(q(".sftp-edit-row .sftp-edit-name").textContent).toBe("readme.txt");
  });

  it("a save of the edited copy is uploaded", async () => {
    await setup();
    await browse();
    await editReadme();

    h.editChangedHandler?.("e1");
    await flush();

    expect(sftpEditUpload).toHaveBeenCalledWith("e1", false);
  });

  it("an edit upload in the queue cannot be cancelled", async () => {
    await setup();
    await browse();
    await editReadme();
    vi.mocked(sftpEditUpload).mockImplementationOnce(() => new Promise(() => {}));

    h.editChangedHandler?.("e1");
    await flush();

    expect(document.querySelector(".sftp-queue-item.is-active")).not.toBeNull();
    expect(document.querySelector(".sftp-queue-item.is-active .sftp-queue-cancel")).toBeNull();
  });

  it("Stop in the Editing list ends the edit", async () => {
    await setup();
    await browse();
    await editReadme();

    q<HTMLButtonElement>(".sftp-edit-stop").click();
    await flush();

    expect(sftpEditClose).toHaveBeenCalledWith("e1");
    expect(q(".sftp-edits").hidden).toBe(true);
  });

  it("a collapsed panel with an open edit is never idle-disconnected", async () => {
    vi.useFakeTimers();
    try {
      await setup({ getIdleDisconnectMins: () => 5 });
      await browse();
      await editReadme();
      q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
      await flush();

      vi.advanceTimersByTime(60 * 60_000);
      await flush();

      expect(sftpDisconnect).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("the idle timer arms again once the last edit stops", async () => {
    vi.useFakeTimers();
    try {
      await setup({ getIdleDisconnectMins: () => 5 });
      await browse();
      await editReadme();
      q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
      await flush();

      q<HTMLButtonElement>(".sftp-edit-stop").click();
      await flush();
      vi.advanceTimersByTime(5 * 60_000 + 100);
      await flush();

      expect(sftpDisconnect).toHaveBeenCalledWith("a");
    } finally {
      vi.useRealTimers();
    }
  });

  it("disconnecting with changes not uploaded asks first, and declining stays connected", async () => {
    h.editCheck = "conflict"; // left open: the change stays pending
    await setup();
    await browse();
    await editReadme();
    h.editChangedHandler?.("e1");
    await flush();
    vi.mocked(confirm).mockResolvedValueOnce(false);

    q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
    await flush();

    expect(confirm).toHaveBeenCalled();
    expect(sftpDisconnect).not.toHaveBeenCalled();
    expect(document.querySelector(".sftp-edit-row")).not.toBeNull();
  });

  it("disconnecting ends the device's edits", async () => {
    await setup();
    await browse();
    await editReadme();

    q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
    await flush();

    expect(confirm).not.toHaveBeenCalled(); // everything was in sync
    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-edits").hidden).toBe(true);
  });
});
