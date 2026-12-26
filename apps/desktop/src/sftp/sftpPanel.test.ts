/**
 * @vitest-environment happy-dom
 *
 * DOM tests for the Files (SFTP) panel: which devices it lists, opening and connecting,
 * and the panel lifecycle and connection (hide, collapse, disconnect, idle timeout).
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { browsableDevices } from "./sftpPanel";
import { sftpConnect, sftpList, sftpDisconnect, sftpConnectedDevices } from "../ipc";
import type { Device, SftpEntry } from "../ipc";
import { connectIcon, disconnectIcon } from "../ui/icons";
import { h } from "./sftpPanel.mocks.testing";
import { sshDevice, flush, q, activePanel, setup, browse } from "./sftpPanel.testing";

vi.mock("../ipc", async () => (await import("./sftpPanel.mocks.testing")).ipcMock);
vi.mock("../ui/fileDialog", async () => (await import("./sftpPanel.mocks.testing")).fileDialogMock);
vi.mock("../ui/confirm", async () => (await import("./sftpPanel.mocks.testing")).confirmMock);
vi.mock("@tauri-apps/api/path", async () => (await import("./sftpPanel.mocks.testing")).pathMock);

describe("browsableDevices", () => {
  it("keeps only SSH devices", () => {
    const devices = [
      sshDevice("a", "A"),
      { id: "s", name: "serial", kind: "serial" } as unknown as Device,
    ];
    expect(browsableDevices(devices).map((d) => d.id)).toEqual(["a"]);
  });
});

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

  it("shows the SFTP title in the panel header", async () => {
    await setup();
    expect(q(".sftp-panel-title").textContent).toBe("SFTP");
  });

  it("opening + selecting a device connects and lists the home directory", async () => {
    await setup();
    expect(q(".sftp-panel").hidden).toBe(true);
    await browse();

    expect(q(".sftp-panel").hidden).toBe(false);
    expect(q("#sftp-btn").getAttribute("aria-pressed")).toBe("true");
    expect(sftpConnect).toHaveBeenCalledWith("a");
    expect(sftpList).toHaveBeenCalledWith("a", "/home/j");
    expect(q<HTMLInputElement>(".sftp-path").value).toBe("/home/j");
    expect(document.querySelectorAll(".sftp-entry").length).toBe(2);
  });

  it("populates the device picker and selecting one connects", async () => {
    h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    const panel = await setup();
    const select = q<HTMLSelectElement>(".sftp-device-select");
    // Placeholder + two devices.
    expect(select.options.length).toBe(3);

    panel.toggle(); // open (no connection yet)
    await flush();
    select.value = "b";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    expect(sftpConnect).toHaveBeenCalledWith("b");
  });

  /* ----- panel lifecycle ------------------------------------------------- */

  it("hiding the panel (×) disconnects and hides it", async () => {
    await setup();
    await browse();

    q<HTMLButtonElement>('.sftp-panel [data-action="hide"]').click();
    await flush();

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-panel").hidden).toBe(true);
    expect(q("#sftp-btn").getAttribute("aria-pressed")).toBe("false");
  });

  it("toggle() hides+disconnects an open panel (header button behavior)", async () => {
    const panel = await setup();
    await browse();
    expect(q(".sftp-panel").hidden).toBe(false);

    panel.toggle(); // → hide
    await flush();
    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-panel").hidden).toBe(true);
  });

  it("collapsing keeps the connection (no disconnect); expanding restores it", async () => {
    await setup();
    await browse();

    q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
    await flush();
    expect(q(".sftp-panel").classList.contains("sftp-collapsed")).toBe(true);
    expect(q(".sftp-splitter").hidden).toBe(true);
    // Inline width is cleared so the collapsed-rail CSS width can apply.
    expect(q(".sftp-panel").style.width).toBe("");
    expect(sftpDisconnect).not.toHaveBeenCalled();

    q<HTMLButtonElement>('.sftp-panel [data-action="expand"]').click();
    await flush();
    expect(q(".sftp-panel").classList.contains("sftp-collapsed")).toBe(false);
    expect(q(".sftp-panel").style.width).not.toBe("");
  });

  it("switching devices disconnects the previous one", async () => {
    h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    await setup();
    await browse(); // connected to "a"

    const select = q<HTMLSelectElement>(".sftp-device-select");
    select.value = "b";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(sftpConnect).toHaveBeenLastCalledWith("b");
  });

  it("resync drops to disconnected when the backend no longer holds the connection", async () => {
    await setup();
    await browse();
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);

    await activePanel.resyncConnection();

    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-disconnected")).toBe(true);
  });

  it("resync keeps a connection the backend still holds", async () => {
    await setup();
    await browse();
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce(["a"]);

    await activePanel.resyncConnection();

    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-connected")).toBe(true);
    expect(sftpDisconnect).not.toHaveBeenCalled();
  });

  it("the toggle disconnects (red→green) but keeps the panel open", async () => {
    await setup();
    await browse();

    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-connected")).toBe(true);

    toggle.click();
    await flush();

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-panel").hidden).toBe(false);
    // Toggle flips to the green "connect" state; no separate Reconnect button.
    expect(toggle.classList.contains("is-disconnected")).toBe(true);
    expect(document.querySelector('[data-action="reconnect"]')).toBeNull();
  });

  it("the green toggle reconnects the last device after a disconnect", async () => {
    await setup();
    await browse();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    toggle.click(); // disconnect
    await flush();
    vi.mocked(sftpConnect).mockClear();

    toggle.click(); // reconnect
    await flush();
    expect(sftpConnect).toHaveBeenCalledWith("a");
  });

  it("the toggle is disabled when disconnected with no device selected", async () => {
    const panel = await setup();
    panel.open();
    await flush();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-disconnected")).toBe(true);
    expect(toggle.disabled).toBe(true);
  });

  function browsingControls(): (HTMLButtonElement | HTMLInputElement)[] {
    return [
      ...document.querySelectorAll<HTMLButtonElement>(
        '.sftp-toolbar .btn:not([data-action="back"]):not([data-action="forward"])',
      ),
      ...document.querySelectorAll<HTMLButtonElement>('.sftp-panel [data-action="sort"]'),
      q<HTMLInputElement>(".sftp-filter"),
    ];
  }

  it("disables the browsing controls while disconnected", async () => {
    await setup();
    activePanel.open();
    await flush();
    expect(browsingControls().every((el) => el.disabled)).toBe(true);
    expect(q<HTMLInputElement>(".sftp-path").readOnly).toBe(true);

    await browse();
    expect(browsingControls().some((el) => el.disabled)).toBe(false);
    expect(q<HTMLInputElement>(".sftp-path").readOnly).toBe(false);

    q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
    await flush();
    expect(browsingControls().every((el) => el.disabled)).toBe(true);
  });

  it("the toggle shows a plug to connect and an unplug to disconnect", async () => {
    await setup();
    activePanel.open();
    await flush();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    const asRendered = (svg: string): string => {
      const el = document.createElement("span");
      el.innerHTML = svg;
      return el.innerHTML;
    };
    expect(toggle.innerHTML).toBe(asRendered(connectIcon));

    await browse();
    expect(toggle.innerHTML).toBe(asRendered(disconnectIcon));
  });

  it("drops a listing that lands after a disconnect", async () => {
    await setup();
    await browse();
    let resolveList: (entries: SftpEntry[]) => void = () => {};
    vi.mocked(sftpList).mockImplementationOnce(
      () => new Promise((resolve) => (resolveList = resolve)),
    );
    q<HTMLButtonElement>('.sftp-panel [data-action="refresh"]').click();
    await flush();

    q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]').click();
    await flush();
    resolveList(h.listResult);
    await flush();

    expect(document.querySelector(".sftp-entry")).toBeNull();
    expect(document.querySelector(".sftp-disconnected")).not.toBeNull();
  });

  it("the toggle does nothing while a connect is in flight", async () => {
    await setup();
    vi.mocked(sftpConnect).mockImplementationOnce(() => new Promise(() => {}));
    await browse();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.disabled).toBe(true);

    toggle.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(sftpConnect).toHaveBeenCalledTimes(1);
  });

  it("closing the panel mid-connect drops the late connection", async () => {
    await setup();
    let resolveConnect: (dir: string) => void = () => {};
    vi.mocked(sftpConnect).mockImplementationOnce(
      () => new Promise((resolve) => (resolveConnect = resolve)),
    );
    await browse();

    q<HTMLButtonElement>('.sftp-panel [data-action="hide"]').click();
    await flush();
    resolveConnect("/home/j");
    await flush();

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(sftpList).not.toHaveBeenCalled();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-disconnected")).toBe(true);
  });

  it("a superseded connect that fails later leaves the newer connection alone", async () => {
    h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    const onError = vi.fn();
    await setup({ onError });
    let failA: (err: unknown) => void = () => {};
    vi.mocked(sftpConnect).mockImplementationOnce(
      () => new Promise<string>((_resolve, reject) => (failA = reject)),
    );
    await browse(); // A: slow, still connecting

    activePanel.openWith("b"); // sidebar Browse on B while A is in flight
    await flush();
    failA({ code: "SshConnect", message: "timed out" });
    await flush();

    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-connected")).toBe(true);
    expect(q<HTMLSelectElement>(".sftp-device-select").value).toBe("b");
    expect(document.querySelector(".sftp-entry")).not.toBeNull();
    expect(onError).not.toHaveBeenCalled();
    expect(q<HTMLSelectElement>(".sftp-device-select").disabled).toBe(false);
  });

  it("a resync that lands after a device switch leaves the new device alone", async () => {
    h.devices = [sshDevice("a", "Alpha"), sshDevice("b", "Beta")];
    await setup();
    await browse(); // connected to A
    let answer: (ids: string[]) => void = () => {};
    vi.mocked(sftpConnectedDevices).mockImplementationOnce(
      () => new Promise<string[]>((resolve) => (answer = resolve)),
    );
    const resync = activePanel.resyncConnection();

    const select = q<HTMLSelectElement>(".sftp-device-select");
    select.value = "b";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    answer([]); // taken before the switch: A is gone, B isn't listed yet
    await resync;
    await flush();

    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-connected")).toBe(true);
    expect(sftpDisconnect).not.toHaveBeenCalledWith("b");
  });

  it("drops to disconnected when an operation fails on a lost connection", async () => {
    const onError = vi.fn();
    await setup({ onError });
    await browse();
    vi.mocked(sftpList).mockRejectedValueOnce({ code: "Sftp", message: "channel closed" });
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);

    q<HTMLButtonElement>('.sftp-panel [data-action="refresh"]').click();
    await flush();

    expect(onError).toHaveBeenCalled();
    const toggle = q<HTMLButtonElement>('.sftp-panel [data-action="conn-toggle"]');
    expect(toggle.classList.contains("is-disconnected")).toBe(true);
    expect(document.querySelector(".sftp-disconnected")).not.toBeNull();
  });

  it("an idle collapsed panel auto-disconnects after the configured timeout", async () => {
    vi.useFakeTimers();
    try {
      await setup({ getIdleDisconnectMins: () => 5 });
      await browse();

      q<HTMLButtonElement>('.sftp-panel [data-action="collapse"]').click();
      await flush();
      expect(sftpDisconnect).not.toHaveBeenCalled();

      vi.advanceTimersByTime(5 * 60_000 + 100);
      await flush();
      expect(sftpDisconnect).toHaveBeenCalledWith("a");
    } finally {
      vi.useRealTimers();
    }
  });
});
