/**
 * @vitest-environment happy-dom
 *
 * DOM-level tests for the device list: rendering from the catalog, delete
 * confirmation, search and tag grouping.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Device } from "../ipc";
import {
  invokeMock,
  saveMock,
  openMock,
  homeDirMock,
  joinMock,
} from "./deviceManager.mocks.testing";
import { deviceA, deviceB, q, setup, setupManager } from "./deviceManager.testing";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (...args: unknown[]) => saveMock(...args),
  open: (...args: unknown[]) => openMock(...args),
}));

vi.mock("@tauri-apps/api/path", () => ({
  homeDir: (...args: unknown[]) => homeDirMock(...args),
  join: (...args: unknown[]) => joinMock(...args),
}));

describe("device list from the catalog", () => {
  it("shows the list the catalog loads, without fetching on its own", async () => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => (cmd === "list_devices" ? [deviceA] : undefined));
    const { container, catalog } = await setupManager();
    expect(container.textContent).toContain("Alpha");

    invokeMock.mockImplementation(async (cmd: string) => (cmd === "list_devices" ? [deviceB] : undefined));
    await catalog.refresh();

    expect(container.textContent).toContain("Bravo");
    expect(container.textContent).not.toContain("Alpha");
    expect(invokeMock.mock.calls.filter((c) => c[0] === "list_devices").length).toBe(2);
  });

  it("leaves a failed load to the catalog to report", async () => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => (cmd === "list_devices" ? [deviceA] : undefined));
    const onError = vi.fn();
    const { container, catalog } = await setupManager({ onError });

    invokeMock.mockRejectedValueOnce({ code: "Io", message: "disk" });
    await catalog.refresh();

    expect(onError).not.toHaveBeenCalled();
    expect(container.textContent).toContain("Alpha");
  });

  it("re-renders the catalog's list in a new language without fetching", async () => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => (cmd === "list_devices" ? [deviceA] : undefined));
    const { container, manager } = await setupManager();

    manager.retranslate();

    expect(container.textContent).toContain("Alpha");
    expect(invokeMock.mock.calls.filter((c) => c[0] === "list_devices").length).toBe(1);
  });
});

describe("device list markup", () => {
  // `escapeHtml` used to leave quotes alone, so a quote in an id or tag ended
  // the `data-*` attribute it was written into.
  it("keeps quotes inside data attributes", async () => {
    const quoted: Device = { ...deviceA, id: 'x" data-evil="1', tags: ["it's \"prod\""] };
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => (cmd === "list_devices" ? [quoted] : undefined));

    const container = await setup();

    const edit = q<HTMLButtonElement>(container, ".btn-edit");
    expect(edit.dataset.deviceId).toBe(quoted.id);
    expect(edit.hasAttribute("data-evil")).toBe(false);
    const header = q<HTMLButtonElement>(container, ".device-group-header");
    expect(header.dataset.groupKey).toBe('it\'s "prod"');
  });
});

/**
 * Device delete now goes through the shared in-app modal
 * (`src/ui/confirm.ts`) instead of the native blocking `window.confirm()`.
 * These guard that the modal is used, that it shows the raw device name (no
 * literal HTML entities the way a native confirm rendered `escapeHtml` output),
 * and that delete only fires on an explicit confirm.
 */
describe("device delete confirmation", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  const withAmp: Device = {
    id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
    name: "A & B",
    kind: "ssh",
    host: "10.0.0.3",
    port: 22,
    username: "amp",
    auth: { method: "password" },
    forwards: [],
    tunnelAutoStart: false,
    proxyJump: null,
    forwardAgent: false,
    x11Forwarding: "off",
    autoReconnect: false,
    tags: [],
    connectSnippet: null,
  };

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [deviceA, withAmp];
      return undefined;
    });
  });

  function clickDelete(container: HTMLElement, id: string): void {
    q<HTMLButtonElement>(container, `.btn-delete[data-device-id="${id}"]`).click();
  }

  it("opens the shared modal (not native confirm) and deletes on confirm", async () => {
    const container = await setup();
    clickDelete(container, deviceA.id);

    const dialog = document.querySelector(".confirm-dialog");
    expect(dialog).not.toBeNull();
    q<HTMLButtonElement>(document.body, '.confirm-dialog [data-action="confirm"]').click();
    await flush();

    expect(invokeMock).toHaveBeenCalledWith("delete_device", {
      deviceId: deviceA.id,
    });
  });

  it("does not delete when the modal is cancelled", async () => {
    const container = await setup();
    clickDelete(container, deviceA.id);
    q<HTMLButtonElement>(document.body, '.confirm-dialog [data-action="cancel"]').click();
    await flush();

    expect(
      invokeMock.mock.calls.filter((c) => c[0] === "delete_device").length,
    ).toBe(0);
  });

  it("shows the raw device name, not HTML-escaped entities", async () => {
    const container = await setup();
    clickDelete(container, withAmp.id);

    const msg = q<HTMLElement>(document.body, ".confirm-dialog .confirm-message");
    // textContent gives the decoded text; it must contain the literal name.
    expect(msg.textContent).toContain('Delete "A & B"?');
    // And the raw markup must not contain the double-escaped `&amp;amp;`.
    expect(document.querySelector(".confirm-dialog")?.innerHTML).not.toContain(
      "&amp;amp;",
    );
  });
});

/**
 * The sidebar search box filters the list, and devices are grouped
 * under their first tag (untagged last) in collapsible sections. The section
 * header is the only place a tag shows (no per-row chips).
 */
describe("device search + tag grouping", () => {
  const tagged = (id: string, name: string, host: string, tags: string[]): Device => ({
    id,
    name,
    kind: "ssh",
    host,
    port: 22,
    username: "u",
    auth: { method: "password" },
    forwards: [],
    tunnelAutoStart: false,
    proxyJump: null,
    forwardAgent: false,
    x11Forwarding: "off",
    autoReconnect: false,
    tags,
    connectSnippet: null,
  });

  const web = tagged("id-web", "Web One", "10.0.0.1", ["web"]);
  const db = tagged("id-db", "Database", "10.0.0.2", ["db"]);
  const plain = tagged("id-plain", "Router", "10.0.0.3", []);

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [web, db, plain];
      return undefined;
    });
  });

  const headerLabels = (container: HTMLElement): (string | undefined)[] =>
    Array.from(container.querySelectorAll<HTMLElement>(".device-group-label")).map((h) =>
      h.textContent?.trim(),
    );
  const toggleOf = (container: HTMLElement, label: string): HTMLButtonElement => {
    const toggle = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".device-group-header"),
    ).find((h) => h.querySelector(".device-group-label")?.textContent?.trim() === label);
    if (!toggle) throw new Error(`test: no "${label}" section`);
    return toggle;
  };
  const itemsOf = (toggle: HTMLButtonElement): HTMLElement =>
    q<HTMLElement>(document, `#${toggle.getAttribute("aria-controls")}`);
  const typeSearch = (container: HTMLElement, value: string): void => {
    const search = q<HTMLInputElement>(container, ".device-search");
    search.value = value;
    search.dispatchEvent(new Event("input", { bubbles: true }));
  };

  it("renders tag section headers (untagged last) and no per-device tag chips", async () => {
    const container = await setup();
    expect(headerLabels(container)).toEqual(["db", "web", "Untagged"]);
    expect(container.querySelector(".device-tag")).toBeNull();
  });

  it("shows the section's device count in parentheses after its label", async () => {
    const container = await setup();
    expect(toggleOf(container, "web").querySelector(".device-group-count")!.textContent).toBe("(1)");
  });

  it("puts actions beside the name and the endpoint on its own row", async () => {
    const container = await setup();
    const item = container.querySelector<HTMLElement>(".device-item")!;
    const rows = item.querySelectorAll(".device-row");
    expect(rows.length).toBe(2);
    const [top, bottom] = Array.from(rows) as [Element, Element];
    expect(top.querySelector(".device-name")).not.toBeNull();
    expect(top.querySelector(".device-actions")).not.toBeNull();
    expect(bottom.querySelector(".device-host")).not.toBeNull();
  });

  it("collapses and expands a section from its header, with a chevron", async () => {
    const { container, manager } = await setupManager();
    const toggle = toggleOf(container, "web");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(toggle.querySelector(".device-group-chevron svg")).not.toBeNull();
    expect(itemsOf(toggle).hidden).toBe(false);

    toggle.click();
    const collapsed = toggleOf(container, "web");
    expect(collapsed.getAttribute("aria-expanded")).toBe("false");
    expect(itemsOf(collapsed).hidden).toBe(true);
    expect(manager.collapsedGroups()).toEqual(["web"]);

    collapsed.click();
    expect(toggleOf(container, "web").getAttribute("aria-expanded")).toBe("true");
    expect(manager.collapsedGroups()).toBeUndefined();
  });

  it("asks for a save on every toggle", async () => {
    const onPersist = vi.fn();
    const { container } = await setupManager({ onPersist });
    toggleOf(container, "Untagged").click();
    expect(onPersist).toHaveBeenCalledTimes(1);
  });

  it("starts with the restored sections collapsed, matching tags case-insensitively", async () => {
    const { container, manager } = await setupManager({ initialCollapsedGroups: ["WEB", ""] });
    expect(toggleOf(container, "web").getAttribute("aria-expanded")).toBe("false");
    expect(toggleOf(container, "Untagged").getAttribute("aria-expanded")).toBe("false");
    expect(toggleOf(container, "db").getAttribute("aria-expanded")).toBe("true");
    expect(manager.collapsedGroups()).toEqual(["", "web"]);
  });

  it("shows every matching section expanded while searching", async () => {
    const { container, manager } = await setupManager({ initialCollapsedGroups: ["web"] });

    typeSearch(container, "web");
    const toggle = toggleOf(container, "web");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(toggle.disabled).toBe(true);
    expect(itemsOf(toggle).hidden).toBe(false);

    typeSearch(container, "");
    expect(toggleOf(container, "web").getAttribute("aria-expanded")).toBe("false");
    expect(manager.collapsedGroups()).toEqual(["web"]);
  });

  it("filters the list live as the search box changes", async () => {
    const container = await setup();
    const search = q<HTMLInputElement>(container, ".device-search");

    search.value = "database";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    let names = Array.from(
      container.querySelectorAll<HTMLElement>(".device-name"),
    ).map((n) => n.textContent);
    expect(names).toEqual(["Database"]);

    // A tag query matches by tag.
    search.value = "web";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    names = Array.from(
      container.querySelectorAll<HTMLElement>(".device-name"),
    ).map((n) => n.textContent);
    expect(names).toEqual(["Web One"]);

    // A non-matching query shows the empty "no matches" state.
    search.value = "zzz";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    expect(container.querySelector(".empty-state")).not.toBeNull();
    expect(container.querySelectorAll(".device-item").length).toBe(0);
  });
});
