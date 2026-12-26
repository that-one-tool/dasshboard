/** The drag of one grid splitter, from the press to the release. */

import type { TerminalPane } from "../terminal/pane";
import type { GridModel } from "../gridModel";
import { draggedModel, type DragAxis, type SplitterDrag } from "./gridSplitters";

export interface SplitterDraggerOptions {
  container(): HTMLElement | null;
  model(): GridModel;
  panes(): readonly TerminalPane[];
  /** Stores the model and lays the grid out. */
  applyModel(model: GridModel): void;
  /** The drag is over and the sizes are pushed. */
  onEnd(): void;
}

export class SplitterDragger {
  // `drag` is non-null only while a splitter is held; the pointer position is
  // coalesced into a single rAF so we relayout/re-fit at most once per frame
  // instead of on every mousemove.
  private drag: SplitterDrag | null = null;
  private dragPointer = { x: 0, y: 0 };
  private dragRaf = 0;

  constructor(private readonly options: SplitterDraggerOptions) {}

  start(event: MouseEvent, axis: DragAxis, boundary: number): void {
    event.preventDefault();
    this.drag = { axis, boundary };
    this.dragPointer = { x: event.clientX, y: event.clientY };
    document.body.classList.add(
      axis === "col" ? "grid-dragging-col" : "grid-dragging-row",
    );
    // Defer PTY resizes to drag end: panes still re-fit visually every frame.
    for (const pane of this.options.panes()) pane.setResizeThrottled(true);
    window.addEventListener("mousemove", this.onDragMove);
    window.addEventListener("mouseup", this.onDragEnd);
  }

  dispose(): void {
    this.stopListening();
    // Only a drag in progress owns the body's dragging class.
    if (this.drag) this.endDragChrome();
  }

  private onDragMove = (event: MouseEvent): void => {
    if (!this.drag) return;
    this.dragPointer = { x: event.clientX, y: event.clientY };
    if (this.dragRaf === 0) {
      this.dragRaf = requestAnimationFrame(this.applyDrag);
    }
  };

  private applyDrag = (): void => {
    this.dragRaf = 0;
    const drag = this.drag;
    const container = this.options.container();
    if (!drag || !container) return;
    const rect = container.getBoundingClientRect();
    this.options.applyModel(draggedModel(this.options.model(), drag, this.dragPointer, rect));
    // Re-fit visually (once per frame); resize_pty is held until drag end.
    this.fitPanes();
  };

  private fitPanes(): void {
    for (const pane of this.options.panes()) pane.fit();
  }

  private onDragEnd = (): void => {
    this.stopListening();
    this.endDragChrome();
    for (const pane of this.options.panes()) pane.setResizeThrottled(false);
    // Push the final size to every live session's PTY exactly once.
    for (const pane of this.options.panes()) pane.syncSize();
    // Splitter sizes are part of the saved-state → may now differ from profile.
    this.options.onEnd();
  };

  private stopListening(): void {
    window.removeEventListener("mousemove", this.onDragMove);
    window.removeEventListener("mouseup", this.onDragEnd);
    this.cancelDragFrame();
  }

  /** Ends a drag's app-wide state: the body's dragging cursor class. */
  private endDragChrome(): void {
    document.body.classList.remove("grid-dragging-col", "grid-dragging-row");
    this.drag = null;
  }

  private cancelDragFrame(): void {
    if (this.dragRaf === 0) return;
    cancelAnimationFrame(this.dragRaf);
    this.dragRaf = 0;
  }
}
