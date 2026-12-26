/** Whether a pane that just connected may take the keyboard. It often did so
 * on its own (auto-reconnect), and must not send the rest of the user's typing
 * to its host. */

import { isDialogOpen } from "../../ui/dom";

/** A pane on its own is the focused one. */
export function mayTakeFocus(paneRoot: HTMLElement, isFocusedPane: () => boolean = () => true): boolean {
  return !isDialogOpen() && holdsKeyboard(paneRoot, isFocusedPane);
}

/** `isFocusedPane` settles it when nothing has focus, as after a reconnect
 * replaced the focused terminal. */
function holdsKeyboard(paneRoot: HTMLElement, isFocusedPane: () => boolean): boolean {
  const active = document.activeElement ?? document.body;
  if (active === document.body) return isFocusedPane();
  return paneRoot.contains(active);
}
