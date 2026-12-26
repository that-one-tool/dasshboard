/** The ordered tabs, which one is shown, and their profile links. No DOM. */

import type { Grid } from "../grid";

/** One open tab: its live grid, the panel it lives in, and its strip button. */
export interface Tab {
  grid: Grid;
  /** Grid root (a `.tab-panel`); carries `.tab-hidden` while inactive. */
  panel: HTMLElement;
  /** The tab's button in the strip. */
  button: HTMLElement;
  name: string;
  /** Profile this tab is linked to (drives the badge + dirty diff), or null. */
  linkedProfileId: string | null;
}

export class TabList {
  private tabs: Tab[] = [];
  private current = 0;
  /** The profile links of tabs still being built, so an {@link unlink}
   * that runs meanwhile reaches them too. */
  private readonly pendingLinks = new Set<{ profileId: string | null }>();

  /** In strip order. */
  all(): readonly Tab[] {
    return this.tabs;
  }

  activeIndex(): number {
    return this.current;
  }

  active(): Tab | undefined {
    return this.tabs[this.current];
  }

  select(index: number): boolean {
    if (index < 0 || index >= this.tabs.length) return false;
    this.current = index;
    return true;
  }

  insert(tab: Tab, index: number): void {
    this.tabs.splice(index, 0, tab);
  }

  /** Returns the index to show next, or -1 when no tab is left. */
  remove(tab: Tab): number {
    const index = this.tabs.indexOf(tab);
    const active = this.active();
    this.tabs.splice(index, 1);
    if (this.tabs.length === 0) return -1;
    return this.indexAfterRemoval(active, tab, index);
  }

  /** Closing a background tab keeps the active one; closing the active tab
   * moves to the tab that shifted into its slot (or the new last tab). */
  private indexAfterRemoval(active: Tab | undefined, removed: Tab, index: number): number {
    if (active && active !== removed) return this.tabs.indexOf(active);
    return Math.min(index, this.tabs.length - 1);
  }

  clear(): void {
    this.tabs = [];
  }

  ownerOf(grid: Grid): Tab | undefined {
    return this.tabs.find((tab) => tab.grid === grid);
  }

  /** The still-open tabs owning one of `grids`, in strip order. */
  owning(grids: readonly Grid[]): Tab[] {
    return this.tabs.filter((tab) => grids.includes(tab.grid));
  }

  linkedTo(profileId: string): Tab[] {
    return this.tabs.filter((tab) => tab.linkedProfileId === profileId);
  }

  /** Right after `tab`, or the end once it has been closed. */
  slotAfter(tab: Tab): number {
    const index = this.tabs.indexOf(tab);
    return index >= 0 ? index + 1 : this.tabs.length;
  }

  /** Where the next tab of a batch goes: after the last one it opened, else
   * where the first still-open replaced tab is, else the end. */
  openSlot(opened: readonly Grid[], replacing: readonly Grid[]): number {
    const last = this.tabs.findIndex((tab) => tab.grid === opened.at(-1));
    if (last >= 0) return last + 1;
    return this.indexOrEnd(this.tabs.findIndex((tab) => replacing.includes(tab.grid)));
  }

  private indexOrEnd(index: number): number {
    return index >= 0 ? index : this.tabs.length;
  }

  /** Runs `build`; resolves the profile link of the tab being built, which an
   * {@link unlink} meanwhile may have cleared. */
  async linkWhile(profileId: string | null, build: () => Promise<void>): Promise<string | null> {
    const link = { profileId };
    this.pendingLinks.add(link);
    try {
      await build();
    } finally {
      this.pendingLinks.delete(link);
    }
    return link.profileId;
  }

  /** Every profile id some tab links to, once each — tabs still being built
   * included, so a profile missing on disk is unlinked from them too. */
  linkedProfileIds(): string[] {
    const pending = [...this.pendingLinks].map((link) => link.profileId);
    const ids = [...this.tabs.map((tab) => tab.linkedProfileId), ...pending];
    return [...new Set(ids.filter((id): id is string => id !== null))];
  }

  /** Unlinks every tab pointing at `profileId`, tabs still being built
   * included. True when an open tab changed. */
  unlink(profileId: string): boolean {
    this.unlinkPending(profileId);
    const linked = this.linkedTo(profileId);
    for (const tab of linked) tab.linkedProfileId = null;
    return linked.length > 0;
  }

  private unlinkPending(profileId: string): void {
    for (const link of this.pendingLinks) {
      if (link.profileId === profileId) link.profileId = null;
    }
  }
}
