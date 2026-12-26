/** Workspace snapshots of a grid. No result shares an array with its input. */

import type { GridModel } from "../gridModel";
import type { WorkspaceSnapshot } from "../profiles/workspace";

export function copySnapshot(snapshot: WorkspaceSnapshot): WorkspaceSnapshot {
  const { grid, panes } = snapshot;
  return {
    grid: { ...grid, rowSizes: [...grid.rowSizes], colSizes: [...grid.colSizes] },
    panes: [...panes],
  };
}

export function modelOf(snapshot: WorkspaceSnapshot): GridModel {
  return copyModel(snapshot.grid);
}

export function snapshotOf(model: GridModel, panes: (string | null)[]): WorkspaceSnapshot {
  return { grid: copyModel(model), panes: [...panes] };
}

function copyModel(model: GridModel): GridModel {
  return { rows: model.rows, cols: model.cols, rowSizes: [...model.rowSizes], colSizes: [...model.colSizes] };
}
