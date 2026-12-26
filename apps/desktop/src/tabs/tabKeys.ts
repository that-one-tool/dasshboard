/** The tab keyboard shortcuts at work (capture phase, so tab combos win over
 * xterm's key handling). The key map lives in `tabShortcuts.ts`. */

import { isDialogOpen } from "../ui/dom";
import { tabShortcut, type TabAction, type TabJump, type TabShortcut } from "./tabShortcuts";

/** What the shortcuts act on. */
export interface TabKeyTarget {
  /** False while saved tabs are restoring. */
  isReady(): boolean;
  count(): number;
  activeIndex(): number;
  newTab(): void;
  closeTab(index: number): void;
  duplicateTab(index: number): void;
  activate(index: number): void;
}

export class TabKeys {
  constructor(private readonly target: TabKeyTarget) {}

  attach(): void {
    window.addEventListener("keydown", this.onKeyDown, true);
  }

  detach(): void {
    window.removeEventListener("keydown", this.onKeyDown, true);
  }

  private onKeyDown = (e: KeyboardEvent): void => {
    const shortcut = tabShortcut(e);
    if (!shortcut || !this.claims(shortcut)) return;
    e.preventDefault();
    e.stopPropagation();
    this.runShortcut(shortcut);
  };

  /** Whether a shortcut is the strip's to take. Not while a dialog holds the
   * keyboard, nor a jump to a tab that doesn't exist: the key then reaches the
   * terminal, where Ctrl+3..8 send control codes (Ctrl+5 is the telnet escape). */
  private claims(shortcut: TabShortcut): boolean {
    if (isDialogOpen()) return false;
    return typeof shortcut === "string" || this.jumpIndex(shortcut) < this.target.count();
  }

  /** Swallowed but not run while saved tabs are restoring: a tab opened then
   * would shift the indices the restore is filling in. */
  private runShortcut(shortcut: TabShortcut): void {
    if (!this.target.isReady()) return;
    if (typeof shortcut === "object") this.jump(shortcut);
    else this.shortcutActions[shortcut]();
  }

  private readonly shortcutActions: Record<TabAction, () => void> = {
    new: () => this.target.newTab(),
    close: () => this.target.closeTab(this.target.activeIndex()),
    duplicate: () => this.target.duplicateTab(this.target.activeIndex()),
    next: () => this.cycle(1),
    previous: () => this.cycle(-1),
  };

  private jump(shortcut: TabJump): void {
    this.target.activate(this.jumpIndex(shortcut));
  }

  private jumpIndex({ jumpTo }: TabJump): number {
    return jumpTo === "last" ? this.target.count() - 1 : jumpTo;
  }

  private cycle(delta: number): void {
    const count = this.target.count();
    if (count <= 1) return;
    this.target.activate((this.target.activeIndex() + delta + count) % count);
  }
}
