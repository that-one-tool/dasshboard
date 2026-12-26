/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, beforeEach } from "vitest";
import { mayTakeFocus } from "./focusOnConnect";

describe("mayTakeFocus", () => {
  let paneRoot: HTMLElement;

  beforeEach(() => {
    document.body.innerHTML = '<div id="pane"><select></select></div><input id="elsewhere" />';
    paneRoot = document.querySelector<HTMLElement>("#pane")!;
    (document.activeElement as HTMLElement | null)?.blur();
  });

  const focus = (selector: string): void => document.querySelector<HTMLElement>(selector)!.focus();

  it("takes focus from inside its own pane, focused one or not", () => {
    focus("select");
    expect(mayTakeFocus(paneRoot, () => false)).toBe(true);
  });

  it("leaves focus that is elsewhere", () => {
    focus("#elsewhere");
    expect(mayTakeFocus(paneRoot, () => true)).toBe(false);
  });

  it("with nothing focused, only the focused pane takes it", () => {
    expect(mayTakeFocus(paneRoot, () => true)).toBe(true);
    expect(mayTakeFocus(paneRoot, () => false)).toBe(false);
  });

  it("a pane on its own counts as the focused one", () => {
    expect(mayTakeFocus(paneRoot)).toBe(true);
  });

  it("never takes focus while a dialog is open", () => {
    document.body.insertAdjacentHTML("beforeend", '<div class="dialog"></div>');
    focus("select");
    expect(mayTakeFocus(paneRoot, () => true)).toBe(false);
  });
});
