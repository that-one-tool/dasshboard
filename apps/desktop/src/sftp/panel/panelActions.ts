/** What each `data-action` control of the Files panel does. */

import type { BulkActions } from "./bulkActions";
import type { DirectoryBrowser } from "./directoryBrowser";
import type { EntryList } from "./entryList";
import type { EntryOperations } from "./entryOperations";
import type { PanelBookmarks } from "./panelBookmarks";
import type { PanelConnection } from "./panelConnection";
import { withPath, withSortKey, withTransferId } from "./panelEvents";
import type { QueueController } from "./queueController";
import type { TransferActions } from "./transferActions";

export interface PanelActionParts {
  /** Runs `action` unless a connect/list/transfer is in flight. */
  whenIdle(action: () => unknown): void;
  hide(): Promise<void>;
  setCollapsed(collapsed: boolean): void;
  connection: Pick<PanelConnection, "toggle">;
  browser: Pick<DirectoryBrowser, "copyPath" | "goBack" | "goForward" | "goUp" | "reload" | "setSort" | "goTo">;
  transfers: Pick<TransferActions, "upload" | "uploadFolder">;
  operations: Pick<EntryOperations, "mkdir">;
  bookmarks: Pick<PanelBookmarks, "toggle" | "remove">;
  queue: Pick<QueueController, "cancel" | "dismiss" | "clearFinished">;
  list: Pick<EntryList, "toggleAll" | "clearSelection">;
  bulk: Pick<BulkActions, "download" | "cut" | "paste" | "delete">;
}

type PanelAction = [string, (target: Element) => void];

export function createPanelActions(parts: PanelActionParts): ReadonlyMap<string, (target: Element) => void> {
  return new Map([
    ...panelStateActions(parts),
    ...browseActions(parts),
    ...bookmarkActions(parts),
    ...queueActions(parts),
    ...selectionActions(parts),
  ]);
}

function panelStateActions({ hide, setCollapsed, connection, browser }: PanelActionParts): PanelAction[] {
  return [
    ["hide", () => void hide()],
    ["collapse", () => setCollapsed(true)],
    ["expand", () => setCollapsed(false)],
    ["conn-toggle", () => connection.toggle()],
    ["copy-path", () => void browser.copyPath()],
  ];
}

function browseActions({ whenIdle, browser, transfers, operations }: PanelActionParts): PanelAction[] {
  return [
    ["back", () => whenIdle(() => browser.goBack())],
    ["forward", () => whenIdle(() => browser.goForward())],
    ["up", () => whenIdle(() => browser.goUp())],
    ["refresh", () => whenIdle(() => browser.reload())],
    ["upload", () => whenIdle(() => transfers.upload())],
    ["upload-dir", () => whenIdle(() => transfers.uploadFolder())],
    ["mkdir", () => whenIdle(() => operations.mkdir())],
    ["sort", (target) => withSortKey(target, (key) => browser.setSort(key))],
  ];
}

function bookmarkActions({ whenIdle, browser, bookmarks }: PanelActionParts): PanelAction[] {
  return [
    ["bookmark-toggle", () => whenIdle(() => bookmarks.toggle())],
    ["bookmark-go", (target) => withPath(target, (path) => whenIdle(() => browser.goTo(path)))],
    ["bookmark-del", (target) => withPath(target, (path) => void bookmarks.remove(path))],
  ];
}

function queueActions({ queue }: PanelActionParts): PanelAction[] {
  return [
    ["tx-cancel", (target) => withTransferId(target, (id) => queue.cancel(id))],
    ["tx-dismiss", (target) => withTransferId(target, (id) => queue.dismiss(id))],
    ["tx-clear", () => queue.clearFinished()],
  ];
}

function selectionActions({ whenIdle, list, bulk }: PanelActionParts): PanelAction[] {
  return [
    ["select-all", () => list.toggleAll()],
    ["bulk-download", () => whenIdle(() => bulk.download())],
    ["bulk-cut", () => bulk.cut()],
    ["bulk-paste", () => whenIdle(() => bulk.paste())],
    ["bulk-delete", () => whenIdle(() => bulk.delete())],
    ["bulk-clear", () => list.clearSelection()],
  ];
}
