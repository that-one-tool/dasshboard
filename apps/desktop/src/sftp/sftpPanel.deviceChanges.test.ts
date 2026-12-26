/**
 * @vitest-environment happy-dom
 *
 * Files panel: the device list changing under it, devices edited or deleted,
 * and what happens while a connection or a dialog is still pending.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { listDevices, sftpConnect, sftpList, sftpDisconnect, sftpRename } from "../ipc";
import { prompt } from "../ui/confirm";
import type { Device } from "../ipc";
import { setLocale, t } from "../i18n";
import { h } from "./sftpPanel.mocks.testing";
import { sshDevice, flush, q, activePanel, catalog, setup, browse } from "./sftpPanel.testing";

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

  it("stays connected when the device list can't be read on refresh", async () => {
    await setup();
    await browse();
    vi.mocked(listDevices).mockRejectedValueOnce({ code: "Io", message: "busy" });

    await catalog.refresh();
    await flush();

    expect(sftpDisconnect).not.toHaveBeenCalled();
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");
  });

  describe("a device edited or deleted while connected", () => {
    function notice(): HTMLElement {
      return q<HTMLElement>(".sftp-panel .settings-notice");
    }

    async function editDevice(edit: Partial<Device>): Promise<void> {
      h.devices = [{ ...sshDevice("a", "Alpha"), ...edit } as Device];
      await catalog.refresh();
      await flush();
    }

    it("keeps browsing and offers Reconnect when its connection settings change", async () => {
      await setup();
      await browse();

      await editDevice({ host: "10.0.0.9" });

      expect(notice().hidden).toBe(false);
      expect(notice().textContent).toContain("Settings changed — reconnect to apply");
      expect(sftpDisconnect).not.toHaveBeenCalled();
    });

    it("shows nothing for a rename", async () => {
      await setup();
      await browse();

      await editDevice({ name: "Renamed" });

      expect(notice().hidden).toBe(true);
    });

    it("shows nothing while not connected", async () => {
      await setup();

      await editDevice({ host: "10.0.0.9" });

      expect(notice().hidden).toBe(true);
    });

    it("Reconnect opens a new connection and clears the notice", async () => {
      await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });
      vi.mocked(sftpConnect).mockClear();

      q<HTMLButtonElement>(".sftp-panel .settings-notice button").click();
      await flush();

      expect(sftpDisconnect).toHaveBeenCalledWith("a");
      expect(sftpConnect).toHaveBeenCalledWith("a");
      expect(notice().hidden).toBe(true);
      expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");
    });

    it("a Disconnect clears the notice", async () => {
      await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });

      q<HTMLButtonElement>('[data-action="conn-toggle"]').click();
      await flush();

      expect(notice().hidden).toBe(true);
    });

    it("relabels the notice in a new language while connected", async () => {
      const panel = await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });

      setLocale("fr");
      panel.retranslate();
      setLocale("en");

      expect(q<HTMLButtonElement>(".sftp-panel .settings-notice button").textContent).toBe("Reconnecter");
    });

    it("holds an edit made while connecting until the connection opens", async () => {
      let finishConnect = (): void => {};
      vi.mocked(sftpConnect).mockImplementationOnce(
        () => new Promise<string>((resolve) => (finishConnect = () => resolve("/home/j"))),
      );
      await setup();
      await browse();

      await editDevice({ host: "10.0.0.9" });
      expect(notice().hidden).toBe(true);

      finishConnect();
      await flush();

      expect(notice().hidden).toBe(false);
    });

    it("holds an edit made during the first listing until it is shown", async () => {
      let finishListing = (): void => {};
      vi.mocked(sftpList).mockImplementationOnce(
        () => new Promise((resolve) => (finishListing = () => resolve([]))),
      );
      await setup();
      await browse();

      await editDevice({ host: "10.0.0.9" });
      expect(notice().hidden).toBe(true);

      finishListing();
      await flush();
      expect(notice().hidden).toBe(false);
    });

    it("Reconnect waits out a listing in flight", async () => {
      await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });
      vi.mocked(sftpList).mockImplementationOnce(() => new Promise(() => {}));
      q<HTMLButtonElement>('[data-action="refresh"]').click();

      q<HTMLButtonElement>(".sftp-panel .settings-notice button").click();
      await flush();

      expect(sftpDisconnect).not.toHaveBeenCalled();
    });

    it("Reconnect does not connect behind a panel closed during the close", async () => {
      let finishClose = (): void => {};
      const panel = await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });
      vi.mocked(sftpConnect).mockClear();
      vi.mocked(sftpDisconnect).mockImplementationOnce(() => new Promise<void>((resolve) => (finishClose = resolve)));

      q<HTMLButtonElement>(".sftp-panel .settings-notice button").click();
      await flush();
      panel.toggle();
      await flush();
      finishClose();
      await flush();

      expect(panel.isOpen()).toBe(false);
      expect(sftpConnect).not.toHaveBeenCalled();
    });

    it("disconnects a device deleted while it was connecting", async () => {
      let finishConnect = (): void => {};
      vi.mocked(sftpConnect).mockImplementationOnce(
        () => new Promise<string>((resolve) => (finishConnect = () => resolve("/home/j"))),
      );
      await setup();
      await browse();
      await editDevice({ host: "10.0.0.9" });
      h.devices = [];
      await catalog.refresh();

      finishConnect();
      await flush();

      expect(sftpDisconnect).toHaveBeenCalledWith("a");
      expect(q<HTMLInputElement>(".sftp-path").value).toBe("");
      expect(q<HTMLButtonElement>('[data-action="conn-toggle"]').classList.contains("is-connected")).toBe(false);
      expect(notice().hidden).toBe(true);
    });

    it("forgets an edit made while connecting when that connect fails", async () => {
      let failConnect = (): void => {};
      vi.mocked(sftpConnect).mockImplementationOnce(
        () => new Promise<string>((_resolve, reject) => (failConnect = () => reject({ code: "Io", message: "refused" }))),
      );
      await setup({ onError: vi.fn() });
      await browse();
      await editDevice({ host: "10.0.0.9" });

      failConnect();
      await flush();
      q<HTMLButtonElement>('[data-action="conn-toggle"]').click();
      await flush();

      expect(notice().hidden).toBe(true);
    });

    it("offers Reconnect when its jump host's connection settings change", async () => {
      h.devices = [sshDevice("jump", "Jump"), { ...sshDevice("a", "Alpha"), proxyJump: "jump" } as Device];
      await setup();
      await browse();

      h.devices = [{ ...sshDevice("jump", "Jump"), port: 2222 } as Device, { ...sshDevice("a", "Alpha"), proxyJump: "jump" } as Device];
      await catalog.refresh();
      await flush();

      expect(notice().hidden).toBe(false);
    });

    it("reports a failed disconnect after its device is deleted", async () => {
      const onError = vi.fn();
      const panel = await setup({ onError });
      await browse();
      const failure = { code: "Io", message: "stuck" };
      const connection = (panel as unknown as { connection: { disconnect(): Promise<void> } }).connection;
      vi.spyOn(connection, "disconnect").mockRejectedValueOnce(failure);

      h.devices = [];
      await catalog.refresh();
      await flush();

      expect(onError).toHaveBeenCalledWith(failure);
    });

    it("disconnects when its device is deleted", async () => {
      await setup();
      await browse();

      h.devices = [];
      await catalog.refresh();
      await flush();

      expect(sftpDisconnect).toHaveBeenCalledWith("a");
    });
  });

  describe("while connecting", () => {
    function holdConnect(): { resolve: (dir: string) => void; reject: (err: unknown) => void } {
      const held = { resolve: (_dir: string) => {}, reject: (_err: unknown) => {} };
      vi.mocked(sftpConnect).mockReturnValueOnce(
        new Promise((resolve, reject) => Object.assign(held, { resolve, reject })),
      );
      return held;
    }

    it("names the device in the connecting notice, then lists", async () => {
      const held = holdConnect();
      await setup();
      activePanel.openWith("a");
      await flush();
      expect(q(".sftp-connecting .sftp-empty").textContent).toBe(t("sftp.connectingTo", { name: "Alpha" }));
      held.resolve("/home/j");
      await flush();
      expect(document.querySelector(".sftp-connecting")).toBeNull();
      expect(document.querySelectorAll(".sftp-entry")).toHaveLength(2);
    });

    it("a failed connect replaces the notice with the disconnected state", async () => {
      const held = holdConnect();
      await setup();
      activePanel.openWith("a");
      await flush();
      held.reject({ code: "SshConnect", message: "refused" });
      await flush();
      expect(document.querySelector(".sftp-connecting")).toBeNull();
      expect(q(".sftp-disconnected .sftp-empty").textContent).toBe(t("sftp.notConnected"));
    });

    it("closing the panel mid-connect drops the notice and the late connection", async () => {
      const held = holdConnect();
      await setup();
      activePanel.openWith("a");
      await flush();
      q<HTMLButtonElement>('.sftp-panel [data-action="hide"]').click();
      await flush();
      expect(document.querySelector(".sftp-connecting")).toBeNull();
      held.resolve("/home/j");
      await flush();
      expect(sftpDisconnect).toHaveBeenCalledWith("a");
      expect(document.querySelector(".sftp-connecting")).toBeNull();
    });
  });

  describe("an entry action whose dialog outlived its device", () => {
    beforeEach(() => {
      h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    });

    async function switchToB(): Promise<void> {
      const select = q<HTMLSelectElement>(".sftp-device-select");
      select.value = "b";
      select.dispatchEvent(new Event("change", { bubbles: true }));
      await flush();
    }

    it("rename renames nothing on the device connected meanwhile", async () => {
      await setup();
      await browse();
      vi.mocked(prompt).mockImplementationOnce(async () => {
        await switchToB();
        return "renamed.txt";
      });

      q<HTMLButtonElement>('.sftp-entry.is-file [aria-label="Rename"]').click();
      for (let i = 0; i < 3; i++) await new Promise((resolve) => setTimeout(resolve, 0));

      expect(sftpRename).not.toHaveBeenCalled();
    });
  });
});
