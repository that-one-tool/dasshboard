/**
 * @vitest-environment happy-dom
 *
 * Files panel wiring and layout: language change, missing element,
 * event subscriptions and persistence.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { SftpPanel } from "./sftpPanel";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";
import {
  listDevices,
  sftpConnect,
  sftpDisconnect,
  sftpConnectedDevices,
  onSftpProgress,
  onSftpEditChanged,
} from "../ipc";
import { t } from "../i18n";
import { h } from "./sftpPanel.mocks.testing";
import {
  sshDevice,
  flush,
  q,
  mountShell,
  activePanel,
  setup,
  browse,
  checks,
} from "./sftpPanel.testing";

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

  describe("after a language change (panel rebuilt)", () => {
    it("select-all still selects every row (one click, one toggle)", async () => {
      const panel = await setup();
      panel.retranslate();
      await browse();

      q<HTMLButtonElement>('[data-action="select-all"]').click();

      expect(checks().every((c) => c.checked)).toBe(true);
    });

    it("keeps the connecting notice when the language changes mid-connect", async () => {
      let resolveConnect!: (dir: string) => void;
      vi.mocked(sftpConnect).mockReturnValueOnce(new Promise((resolve) => (resolveConnect = resolve)));
      const panel = await setup();
      activePanel.openWith("a");
      await flush();
      panel.retranslate();

      expect(q(".sftp-connecting .sftp-empty").textContent).toBe(t("sftp.connectingTo", { name: "Alpha" }));
      expect(q(".sftp-status").textContent).toBe(t("sftp.connecting"));
      resolveConnect("/home/j");
      await flush();
    });

    it("Connect starts a single connection", async () => {
      const panel = await setup({
        initialState: { open: true, collapsed: false, width: 360, deviceId: "a" },
      });
      panel.retranslate();

      q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
      await flush();

      expect(sftpConnect).toHaveBeenCalledTimes(1);
    });
  });

  describe("a page without the .sftp-panel element", () => {
    it("leaves the panel inert: no build, no IPC, no callbacks, no aria-pressed", async () => {
      document.body.innerHTML = `<button id="sftp-btn" aria-pressed="false"></button>`;
      const options = { onError: vi.fn(), onSuccess: vi.fn(), onLayoutChange: vi.fn(), onPersist: vi.fn() };
      const panel = new SftpPanel({
        ...options,
        catalog: new DeviceCatalog(ipcDevicesPort),
        initialState: { open: true, collapsed: false, width: 360, deviceId: "a" },
      });

      await panel.init();
      panel.open();
      panel.openWith("a");
      panel.toggle();
      panel.retranslate();
      panel.onIdleSettingChange();
      await panel.reloadConfig();
      await panel.resyncConnection();
      await flush();

      for (const fn of [listDevices, sftpConnect, sftpConnectedDevices, onSftpProgress, onSftpEditChanged]) {
        expect(fn).not.toHaveBeenCalled();
      }
      for (const fn of Object.values(options)) expect(fn).not.toHaveBeenCalled();
      expect(q("#sftp-btn").getAttribute("aria-pressed")).toBe("false");
      expect(panel.isOpen()).toBe(false);
      expect(panel.layoutState()).toBeUndefined();
      panel.dispose();
    });
  });

  describe("event subscriptions", () => {
    it("a second init() doesn't run click actions twice", async () => {
      const panel = await setup();
      await panel.init();
      await browse();

      q<HTMLButtonElement>('[data-action="select-all"]').click();

      expect(checks().every((c) => c.checked)).toBe(true);
    });

    it("subscribes to progress once, even across early language changes", async () => {
      mountShell();
      const unlisten = vi.fn();
      vi.mocked(onSftpProgress).mockImplementationOnce(async (handler) => {
        h.progressHandler = handler;
        return unlisten;
      });
      const panel = new SftpPanel({ catalog: new DeviceCatalog(ipcDevicesPort) });
      const init = panel.init();
      panel.retranslate(); // before the subscription resolved
      panel.retranslate();
      await init;
      await flush();

      expect(onSftpProgress).toHaveBeenCalledOnce();
      panel.dispose();
      await flush();
      expect(unlisten).toHaveBeenCalledOnce();
    });
  });

  /* ----- persistence ----------------------------------------------------- */

  it("layoutState is undefined until the panel is opened, then reflects it", async () => {
    const panel = await setup();
    expect(panel.layoutState()).toBeUndefined();

    await browse(); // opens + connects "a"
    const s = panel.layoutState();
    expect(s).toEqual({ open: true, collapsed: false, width: 360, deviceId: "a" });
  });

  it("onPersist fires on open, collapse and hide", async () => {
    const onPersist = vi.fn();
    const panel = await setup({ onPersist });
    panel.toggle(); // open
    await flush();
    q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
    await flush();
    panel.toggle(); // hide
    await flush();
    expect(onPersist).toHaveBeenCalledTimes(3);
  });

  it("restores open + collapsed + width + preselected device without reconnecting", async () => {
    const panel = await setup({
      initialState: { open: true, collapsed: true, width: 500, deviceId: "a" },
    });
    expect(sftpConnect).not.toHaveBeenCalled(); // never auto-reconnects
    expect(q(".sftp-panel").hidden).toBe(false);
    expect(q(".sftp-panel").classList.contains("sftp-collapsed")).toBe(true);
    expect(q<HTMLSelectElement>(".sftp-device-select").value).toBe("a");
    // Width is remembered (applied once expanded).
    expect(panel.layoutState()?.width).toBe(500);
  });

  it("drops a restored device id that no longer exists", async () => {
    const panel = await setup({
      initialState: { open: true, collapsed: false, width: 360, deviceId: "gone" },
    });
    expect(q<HTMLSelectElement>(".sftp-device-select").value).toBe("");
    expect(panel.layoutState()?.deviceId).toBeNull();
  });

  it("clamps a restored width below the minimum", async () => {
    const panel = await setup({
      initialState: { open: true, collapsed: false, width: 10, deviceId: null },
    });
    // 22rem: the toolbar's nine icon buttons fit on one row.
    expect(panel.layoutState()?.width).toBe(352);
  });

  it("scales its width bounds with the root font size (rem, not fixed px)", async () => {
    document.documentElement.style.fontSize = "20px";
    try {
      const panel = await setup({
        initialState: { open: true, collapsed: false, width: 10, deviceId: null },
      });
      expect(panel.layoutState()?.width).toBe(440); // 22rem × 20px
    } finally {
      document.documentElement.style.fontSize = "";
    }
  });

  it("a zero idle timeout never auto-disconnects", async () => {
    vi.useFakeTimers();
    try {
      await setup({ getIdleDisconnectMins: () => 0 });
      await browse();
      q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
      await flush();

      vi.advanceTimersByTime(60 * 60_000);
      await flush();
      expect(sftpDisconnect).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});
