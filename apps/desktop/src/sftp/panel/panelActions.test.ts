/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { createPanelActions, type PanelActionParts } from "./panelActions";

const KEYS = [
  "hide", "collapse", "expand", "conn-toggle", "copy-path", "back", "forward", "up", "refresh",
  "upload", "upload-dir", "mkdir", "sort", "bookmark-toggle", "bookmark-go", "bookmark-del",
  "tx-cancel", "tx-dismiss", "tx-clear", "select-all", "bulk-download", "bulk-cut",
  "bulk-paste", "bulk-delete", "bulk-clear",
];

describe("panel actions", () => {
  let parts: PanelActionParts;

  beforeEach(() => {
    parts = {
      whenIdle: vi.fn(),
      hide: vi.fn(async () => {}),
      setCollapsed: vi.fn(),
      connection: { toggle: vi.fn() },
      browser: {
        copyPath: vi.fn(), goBack: vi.fn(), goForward: vi.fn(), goUp: vi.fn(),
        reload: vi.fn(), setSort: vi.fn(), goTo: vi.fn(),
      },
      transfers: { upload: vi.fn(), uploadFolder: vi.fn() },
      operations: { mkdir: vi.fn() },
      bookmarks: { toggle: vi.fn(), remove: vi.fn() },
      queue: { cancel: vi.fn(), dismiss: vi.fn(), clearFinished: vi.fn() },
      list: { toggleAll: vi.fn(), clearSelection: vi.fn() },
      bulk: { download: vi.fn(), cut: vi.fn(), paste: vi.fn(), delete: vi.fn() },
    };
  });

  function run(action: string, attributes: Record<string, string> = {}): void {
    const target = document.createElement("button");
    for (const [name, value] of Object.entries(attributes)) target.setAttribute(name, value);
    createPanelActions(parts).get(action)?.(target);
  }

  it("covers every action of the panel markup", () => {
    expect([...createPanelActions(parts).keys()]).toEqual(KEYS);
  });

  it("does not run a guarded action when whenIdle declines", () => {
    run("upload");
    expect(parts.whenIdle).toHaveBeenCalledOnce();
    expect(parts.transfers.upload).not.toHaveBeenCalled();
  });

  it("runs hide, collapse and tx-cancel without that guard", () => {
    run("hide");
    run("collapse");
    run("tx-cancel", { "data-tx-id": "7" });
    expect(parts.hide).toHaveBeenCalledOnce();
    expect(parts.setCollapsed).toHaveBeenCalledWith(true);
    expect(parts.queue.cancel).toHaveBeenCalledWith(7);
    expect(parts.whenIdle).not.toHaveBeenCalled();
  });
});
