/** Which of a grid's panes is the focused one, and the ring that shows it. */

export interface FocusCell {
  wrapper: HTMLElement;
  pane: { focus(): void };
}

export class PaneFocus<Cell extends FocusCell> {
  private focusedIndex = 0;

  constructor(private readonly cells: () => readonly Cell[]) {}

  /** The ring follows both the mouse and keyboard focus entering the cell. */
  watch(wrapper: HTMLElement): void {
    wrapper.addEventListener("mousedown", (event) => this.focusClickedCell(wrapper, event));
    wrapper.addEventListener("focusin", () => this.set(this.indexOf(wrapper), false));
  }

  /** Ignored for an index without a cell. */
  set(index: number, focusTerminal: boolean): void {
    if (!this.hasCell(index)) return;
    this.focusedIndex = index;
    this.showRing();
    if (focusTerminal) this.focusTerminal();
  }

  /** Re-applies the focused pane, or the last one if the grid shrank past it. */
  keep(focusTerminal: boolean): void {
    this.set(Math.min(this.focusedIndex, this.cells().length - 1), focusTerminal);
  }

  /** The focused cell, as a list: empty when the grid has none. */
  focusedCells(): Cell[] {
    return this.cells().slice(this.focusedIndex, this.focusedIndex + 1);
  }

  isFocused(wrapper: HTMLElement): boolean {
    return this.indexOf(wrapper) === this.focusedIndex;
  }

  /** Clicking a cell focuses it (ring + keyboard focus into the terminal),
   * unless the click landed on a header control (device select / buttons),
   * in which case the native control keeps focus. */
  private focusClickedCell(wrapper: HTMLElement, event: MouseEvent): void {
    const onHeaderControl = event.target instanceof HTMLElement && event.target.closest(".pane-header");
    this.set(this.indexOf(wrapper), !onHeaderControl);
  }

  private showRing(): void {
    this.cells().forEach((cell, i) => {
      cell.wrapper.classList.toggle("grid-cell-focused", i === this.focusedIndex);
    });
  }

  private focusTerminal(): void {
    for (const cell of this.focusedCells()) cell.pane.focus();
  }

  private indexOf(wrapper: HTMLElement): number {
    return this.cells().findIndex((cell) => cell.wrapper === wrapper);
  }

  private hasCell(index: number): boolean {
    return index >= 0 && index < this.cells().length;
  }
}
