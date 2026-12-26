import { describe, it, expect } from "vitest";
import { copySnapshot, modelOf, snapshotOf } from "./gridSnapshot";
import type { WorkspaceSnapshot } from "../profiles/workspace";

const snapshot: WorkspaceSnapshot = {
  grid: { rows: 1, cols: 2, rowSizes: [1], colSizes: [0.3, 0.7] },
  panes: ["dev-1", null],
};

describe("grid snapshots", () => {
  it("copies a snapshot without sharing an array", () => {
    const copy = copySnapshot(snapshot);
    expect(copy).toEqual(snapshot);
    expect(copy.panes).not.toBe(snapshot.panes);
    expect(copy.grid.rowSizes).not.toBe(snapshot.grid.rowSizes);
    expect(copy.grid.colSizes).not.toBe(snapshot.grid.colSizes);
  });

  it("gives the model of a snapshot without sharing an array", () => {
    const model = modelOf(snapshot);
    expect(model).toEqual(snapshot.grid);
    expect(model.rowSizes).not.toBe(snapshot.grid.rowSizes);
    expect(model.colSizes).not.toBe(snapshot.grid.colSizes);
  });

  it("builds a snapshot from a model and panes without sharing an array", () => {
    const built = snapshotOf(snapshot.grid, snapshot.panes);
    expect(built).toEqual(snapshot);
    expect(built.panes).not.toBe(snapshot.panes);
    expect(built.grid.rowSizes).not.toBe(snapshot.grid.rowSizes);
    expect(built.grid.colSizes).not.toBe(snapshot.grid.colSizes);
  });
});
