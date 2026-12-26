/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { PaneFocus, type FocusCell } from "./paneFocus";

describe("PaneFocus", () => {
  let cells: FocusCell[];
  let paneFocus: PaneFocus<FocusCell>;

  beforeEach(() => {
    document.body.innerHTML = "";
    paneFocus = new PaneFocus(() => cells);
    cells = [makeCell(), makeCell()];
    paneFocus.set(0, false);
  });

  function makeCell(): FocusCell {
    const wrapper = document.createElement("div");
    wrapper.innerHTML = '<div class="pane-header"><button></button></div><textarea></textarea>';
    document.body.append(wrapper);
    paneFocus.watch(wrapper);
    return { wrapper, pane: { focus: vi.fn() } };
  }

  const ringed = (): number[] =>
    cells.flatMap((cell, index) => (cell.wrapper.classList.contains("grid-cell-focused") ? [index] : []));

  const press = (index: number, selector: string): void => {
    cells[index]!.wrapper.querySelector(selector)!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
  };

  it("moves the ring to the cell that focus enters, without moving focus", () => {
    cells[1]!.wrapper.querySelector("button")!.focus();
    expect(ringed()).toEqual([1]);
    expect(cells[1]!.pane.focus).not.toHaveBeenCalled();
    expect(paneFocus.isFocused(cells[1]!.wrapper)).toBe(true);
    expect(paneFocus.isFocused(cells[0]!.wrapper)).toBe(false);
  });

  it("a click in the terminal area moves ring and keyboard", () => {
    press(1, "textarea");
    expect(ringed()).toEqual([1]);
    expect(cells[1]!.pane.focus).toHaveBeenCalledOnce();
  });

  it("a click on a header control moves the ring but not the keyboard", () => {
    press(1, "button");
    expect(ringed()).toEqual([1]);
    expect(cells[1]!.pane.focus).not.toHaveBeenCalled();
  });

  it("keeps a valid focused cell after a shrink", () => {
    paneFocus.set(1, false);
    cells = cells.slice(0, 1);
    paneFocus.keep(false);
    expect(ringed()).toEqual([0]);
    expect(paneFocus.focusedCells()).toEqual(cells);
  });

  it("ignores an index without a cell", () => {
    paneFocus.set(5, true);
    expect(ringed()).toEqual([0]);
  });

  it("keep(true) puts the keyboard back in the focused pane", () => {
    paneFocus.keep(true);
    expect(cells[0]!.pane.focus).toHaveBeenCalledOnce();
  });
});
