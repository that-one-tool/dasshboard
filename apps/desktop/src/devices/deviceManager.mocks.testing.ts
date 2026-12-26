/** The mock functions every device manager test part wires into Tauri. */

import { vi } from "vitest";

export const invokeMock = vi.fn();
export const saveMock = vi.fn();
export const openMock = vi.fn();
export const homeDirMock = vi.fn();
export const joinMock = vi.fn();
