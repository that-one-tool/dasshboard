/** The Files panel's open edits: their list on screen, and whether they end or
 * stay when a connection goes. */

import { chooseEditConflict, confirm } from "../../ui/confirm";
import { EditSessions, type EditSessionsHooks } from "../editSessions";
import { renderEditList } from "../editList";
import type { PanelFeedback } from "./panelFeedback";

export interface PanelEditsDeps {
  /** Where the list is drawn. */
  container: () => HTMLElement;
  feedback: PanelFeedback;
  runTransfer: EditSessionsHooks["runTransfer"];
  isListed: (deviceId: string) => boolean;
  /** An edit opened, ended or changed status. */
  onChange: () => void;
}

export class PanelEdits {
  /** Public for `EntryOperations`, which opens the edits. */
  readonly sessions: EditSessions;

  constructor(private readonly deps: PanelEditsDeps) {
    this.sessions = new EditSessions({
      runTransfer: deps.runTransfer,
      confirm: (message) => confirm(message),
      chooseConflict: chooseEditConflict,
      onChange: () => this.onChange(),
      onError: (error) => deps.feedback.report(error),
      onSuccess: (message) => deps.feedback.success(message),
    });
  }

  render(): void {
    renderEditList(this.deps.container(), this.sessions.entries(), {
      onReopen: (editId) => void this.sessions.relaunch(editId),
      onStop: (editId) => void this.sessions.stop(editId),
    });
  }

  handleChange(editId: string): Promise<void> {
    return this.sessions.handleChange(editId);
  }

  hasEdits(deviceId: string): boolean {
    return this.sessions.hasEdits(deviceId);
  }

  unsyncedCount(deviceId: string): number {
    return this.sessions.unsyncedCount(deviceId);
  }

  syncUnsynced(deviceId: string): Promise<void> {
    return this.sessions.syncUnsynced(deviceId);
  }

  /** The device's connection is going away, and its edits with it unless the
   * backend keeps them. */
  release(deviceId: string, keepEdits: boolean): void {
    if (!keepEdits) this.sessions.closeDevice(deviceId);
  }

  /** End the edits kept for devices since deleted. */
  async endUnlisted(): Promise<void> {
    const deviceIds = new Set(this.sessions.entries().map((entry) => entry.info.deviceId));
    const unlisted = [...deviceIds].filter((deviceId) => !this.deps.isListed(deviceId));
    await Promise.all(unlisted.map((deviceId) => this.sessions.endDevice(deviceId)));
  }

  private onChange(): void {
    this.render();
    this.deps.onChange();
  }
}
