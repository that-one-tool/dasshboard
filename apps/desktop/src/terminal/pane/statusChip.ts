/** A pane's status chip: its label, class and tooltip. */

import { t } from "../../i18n";
import type { MessageKey } from "../../i18n/en";
import { requireEl } from "../../ui/dom";
import { formatLatency } from "../../ui/latency";
import type { ConnectionState, ConnectionStatus } from "../connection/terminalConnection";
import type { InputHealth } from "../inputQueue";

/** What the chip shows: the status, or a connected session whose input is late
 * (`not-responding`) or stopped for good (`input-lost`). */
type ShownStatus = ConnectionStatus | "not-responding" | "input-lost";

const STATUS_LABEL_KEYS: Record<ShownStatus, MessageKey> = {
  "not-responding": "pane.status.notResponding",
  "input-lost": "pane.status.inputLost",
  idle: "pane.status.idle",
  connecting: "pane.status.connecting",
  connected: "pane.status.connected",
  disconnected: "pane.status.disconnected",
  exited: "pane.status.exited",
  error: "pane.status.error",
};

const STATUS_HINT_KEYS: Partial<Record<ShownStatus, MessageKey>> = {
  "not-responding": "pane.status.notRespondingHint",
  "input-lost": "pane.status.inputLostHint",
};

const INPUT_HEALTH_STATUS: Partial<Record<InputHealth, ShownStatus>> = {
  stalled: "not-responding",
  lost: "input-lost",
};

export type ChipState = Pick<ConnectionState, "status" | "inputHealth" | "latencyMs">;

export class StatusChip {
  private readonly chip: HTMLElement;

  constructor(root: HTMLElement) {
    this.chip = requireEl<HTMLElement>(root, ".pane-status");
  }

  render(state: ChipState): void {
    const shown = chipStatus(state);
    this.chip.className = `pane-status pane-status-${shown}`;
    const label = chipLabel(shown, state.latencyMs);
    requireEl<HTMLElement>(this.chip, ".pane-status-label").textContent = label;
    const hintKey = STATUS_HINT_KEYS[shown];
    this.chip.title = hintKey ? t(hintKey) : label;
  }
}

function chipLabel(shown: ShownStatus, latencyMs: number | null): string {
  const label = t(STATUS_LABEL_KEYS[shown]);
  if (shown !== "connected" || latencyMs === null) return label;
  return `${label} · ${formatLatency(latencyMs)}`;
}

function chipStatus({ status, inputHealth }: ChipState): ShownStatus {
  const inputStatus = INPUT_HEALTH_STATUS[inputHealth];
  return inputStatus && status === "connected" ? inputStatus : status;
}
