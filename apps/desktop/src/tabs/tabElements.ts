/** The tabs' elements: the strip and the stack of per-tab panels under it. */

import { requireEl } from "../ui/dom";
import { plusIcon } from "../ui/icons";
import { retranslateStrip, retranslateTabButton, stripHtml } from "./tabStrip";
import type { Tab } from "./tabList";

export class TabElements {
  private stripTabs: HTMLElement | null = null;
  private stack: HTMLElement | null = null;

  constructor(private readonly root: HTMLElement) {}

  build(headerActions: HTMLElement | null | undefined, onNewTab: () => void): void {
    this.buildStrip(onNewTab);
    this.mountHeaderActions(headerActions);
  }

  private buildStrip(onNewTab: () => void): void {
    this.root.classList.add("tab-root");
    this.root.innerHTML = stripHtml();
    this.stripTabs = requireEl<HTMLElement>(this.root, ".tab-strip-tabs");
    this.stack = requireEl<HTMLElement>(this.root, ".tab-stack");
    const newBtn = requireEl<HTMLButtonElement>(this.root, ".tab-new-btn");
    newBtn.innerHTML = plusIcon;
    newBtn.addEventListener("click", () => onNewTab());
  }

  /** Mounts the app-action buttons at the right end of the strip row (they
   * live here instead of a separate app header). */
  private mountHeaderActions(actions: HTMLElement | null | undefined): void {
    if (!actions) return;
    actions.hidden = false;
    requireEl<HTMLElement>(this.root, ".tab-strip").appendChild(actions);
  }

  /**
   * A hidden tab panel in the stack. The panel is a plain visibility wrapper; the
   * grid gets its OWN host child. Grid.init() adds `.grid-root` (display:flex) to
   * whatever element it's given, so if the panel itself were the grid root, that
   * flex rule would override `.tab-hidden`'s display:none and every tab would
   * stay visible side by side.
   */
  addPanel(): { panel: HTMLElement; host: HTMLElement } {
    const { stack } = this.requireStrip();
    const panel = document.createElement("div");
    panel.className = "tab-panel tab-hidden";
    const host = document.createElement("div");
    panel.appendChild(host);
    stack.appendChild(panel);
    return { panel, host };
  }

  private requireStrip(): { stack: HTMLElement; stripTabs: HTMLElement } {
    const { stack, stripTabs } = this;
    if (!stack || !stripTabs) throw new Error("TabManager.init() has not run");
    return { stack, stripTabs };
  }

  /** Puts `tab`'s panel and button before `before`'s, or at the end. */
  place(tab: Tab, before: Tab | undefined): void {
    const { stack, stripTabs } = this.requireStrip();
    const [panelAfter, buttonAfter] = before ? [before.panel, before.button] : [null, null];
    stack.insertBefore(tab.panel, panelAfter);
    stripTabs.insertBefore(tab.button, buttonAfter);
  }

  showActive(tabs: readonly Tab[], activeIndex: number): void {
    tabs.forEach((tab, index) => showTab(tab, index === activeIndex));
  }

  destroy(tab: Tab): void {
    tab.grid.dispose();
    tab.panel.remove();
    tab.button.remove();
  }

  retranslate(tabs: readonly Tab[]): void {
    retranslateStrip(this.root);
    for (const tab of tabs) retranslateTabButton(tab.button);
  }
}

function showTab(tab: Tab, active: boolean): void {
  tab.panel.classList.toggle("tab-hidden", !active);
  tab.button.classList.toggle("tab-active", active);
  tab.button.setAttribute("aria-selected", String(active));
}
