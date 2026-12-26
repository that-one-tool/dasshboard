/** Module mocks shared by the `sftpPanel*.test.ts` files; `h` is the state they answer from. */
import { vi } from "vitest";
import type { Device, SftpEntry, SftpProgressEvent } from "../ipc";

export const h = {
  devices: [] as Device[],
  listResult: [] as SftpEntry[],
  saveResult: null as string | null,
  openResult: null as string | null,
  dirResult: null as string | null,
  uploadDirResult: null as string | null,
  localExists: false,
  remoteExists: false,
  conflictChoice: "overwrite" as "overwrite" | "skip" | "rename" | null,
  permsChoice: null as number | null,
  bookmarks: [] as string[],
  progressHandler: null as ((e: SftpProgressEvent) => void) | null,
  editChangedHandler: null as ((editId: string) => void) | null,
  editCheck: "clean" as "unchanged" | "clean" | "conflict",
  editConflictChoice: null as "overwrite" | "discard" | null,
};

function applySegment(stack: string[], segment: string): string[] {
  if (segment === "..") stack.pop();
  else stack.push(segment);
  return stack;
}

/** Minimal POSIX canonicalize: collapse "." and ".." segments. */
function canonicalizePath(path: string): string {
  const segments = path.split("/").filter((segment) => segment !== "" && segment !== ".");
  return "/" + segments.reduce<string[]>(applySegment, []).join("/");
}

export const ipcMock = {
  listDevices: vi.fn(async () => h.devices),
  sftpConnect: vi.fn(async () => "/home/j"),
  sftpDisconnect: vi.fn(async () => {}),
  sftpConnectedDevices: vi.fn(async () => ["a"]),
  sftpList: vi.fn(async () => h.listResult),
  sftpRealpath: vi.fn(async (_id: string, path: string) => canonicalizePath(path)),
  sftpDownload: vi.fn(async () => 123),
  sftpUpload: vi.fn(async () => 10),
  sftpDownloadDir: vi.fn(async (): Promise<string[]> => []),
  sftpUploadDir: vi.fn(async (): Promise<string[]> => []),
  sftpLocalExists: vi.fn(async () => h.localExists),
  sftpExists: vi.fn(async () => h.remoteExists),
  sftpMkdir: vi.fn(async () => {}),
  sftpRename: vi.fn(async () => {}),
  sftpRemove: vi.fn(async () => {}),
  sftpChmod: vi.fn(async () => {}),
  sftpBookmarks: vi.fn(async () => h.bookmarks),
  sftpBookmarkAdd: vi.fn(async (_id: string, path: string) => {
    if (!h.bookmarks.includes(path)) h.bookmarks = [...h.bookmarks, path];
    return h.bookmarks;
  }),
  sftpBookmarkRemove: vi.fn(async (_id: string, path: string) => {
    h.bookmarks = h.bookmarks.filter((p) => p !== path);
    return h.bookmarks;
  }),
  sftpCancelTransfer: vi.fn(async () => {}),
  onSftpProgress: vi.fn(async (handler: (e: SftpProgressEvent) => void) => {
    h.progressHandler = handler;
    return () => {};
  }),
  sftpEditOpen: vi.fn(async (deviceId: string, remotePath: string) => ({
    editId: "e1",
    deviceId,
    remotePath,
    name: remotePath.split("/").pop(),
  })),
  sftpEditLaunch: vi.fn(async () => {}),
  sftpEditCheck: vi.fn(async () => h.editCheck),
  sftpEditUpload: vi.fn(async () => "uploaded"),
  sftpEditDiscard: vi.fn(async () => {}),
  sftpEditClose: vi.fn(async () => {}),
  sftpEditableSize: vi.fn(async () => 42),
  onSftpEditChanged: vi.fn(async (handler: (editId: string) => void) => {
    h.editChangedHandler = handler;
    return () => {};
  }),
};

export const fileDialogMock = {
  pickDownloadSavePath: vi.fn(async () => h.saveResult),
  pickUploadOpenPath: vi.fn(async () => h.openResult),
  pickDownloadDirPath: vi.fn(async () => h.dirResult),
  pickUploadDirPath: vi.fn(async () => h.uploadDirResult),
};

export const confirmMock = {
  confirm: vi.fn(async () => true),
  prompt: vi.fn(async () => "newname"),
  chooseConflict: vi.fn(async () => h.conflictChoice),
  choosePermissions: vi.fn(async () => h.permsChoice),
  chooseEditConflict: vi.fn(async () => h.editConflictChoice),
};

export const pathMock = {
  basename: vi.fn(async (p: string) => p.split(/[\\/]/).pop() ?? p),
  join: vi.fn(async (...parts: string[]) => parts.join("/")),
};
