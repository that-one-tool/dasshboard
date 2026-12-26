// Mock objects shared by the `profileManager*.test.ts` parts.

import { vi } from "vitest";

export const ipcMock = {
  listProfiles: vi.fn(),
  saveProfile: vi.fn(),
  deleteProfile: vi.fn(async () => {}),
  setDefaultProfile: vi.fn(async () => {}),
  exportProfiles: vi.fn(),
  importProfiles: vi.fn(),
};

export const saveMock = vi.fn();
export const openMock = vi.fn();

export const dialogMock = {
  save: (...args: unknown[]) => saveMock(...args),
  open: (...args: unknown[]) => openMock(...args),
};
