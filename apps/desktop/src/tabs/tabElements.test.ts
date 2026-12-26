/**
 * @vitest-environment happy-dom
 */
import { describe, it, expect, beforeEach } from "vitest";
import { TabElements } from "./tabElements";
import type { Tab } from "./tabList";

function makeElements(): TabElements {
  const root = document.createElement("div");
  document.body.appendChild(root);
  return new TabElements(root);
}

function makeTab(elements: TabElements, name: string): Tab {
  const button = document.createElement("button");
  button.textContent = name;
  const { panel } = elements.addPanel();
  panel.dataset.name = name;
  return { name, button, panel } as unknown as Tab;
}

const buttonOrder = () => Array.from(document.querySelectorAll(".tab-strip-tabs > *"), (el) => el.textContent);
const panelOrder = () => Array.from(document.querySelectorAll<HTMLElement>(".tab-panel"), (el) => el.dataset.name);

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("TabElements", () => {
  it("places a tab before another one, or at the end", () => {
    const elements = makeElements();
    elements.build(null, () => {});
    const first = makeTab(elements, "first");
    elements.place(first, undefined);
    elements.place(makeTab(elements, "last"), undefined);

    elements.place(makeTab(elements, "newest"), first);

    expect(buttonOrder()).toEqual(["newest", "first", "last"]);
    expect(panelOrder()).toEqual(["newest", "first", "last"]);
  });

  it("refuses a panel before the strip is built", () => {
    expect(() => makeElements().addPanel()).toThrow("TabManager.init() has not run");
  });
});
