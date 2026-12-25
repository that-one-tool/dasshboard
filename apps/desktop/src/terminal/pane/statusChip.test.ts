/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { setLocale, t } from "../../i18n";
import { paneMarkup } from "./paneTemplate";
import { StatusChip } from "./statusChip";

describe("StatusChip", () => {
  let root: HTMLElement;
  let chip: StatusChip;

  const element = (): HTMLElement => root.querySelector<HTMLElement>(".pane-status")!;
  const label = (): string | null => root.querySelector(".pane-status-label")!.textContent;

  beforeEach(() => {
    root = document.createElement("div");
    root.innerHTML = paneMarkup();
    chip = new StatusChip(root);
  });
  afterEach(() => setLocale("en"));

  it("shows a status with its label, class and tooltip", () => {
    chip.render({ status: "connecting", inputHealth: "ok", latencyMs: null });
    expect(label()).toBe(t("pane.status.connecting"));
    expect(element().className).toBe("pane-status pane-status-connecting");
    expect(element().title).toBe(t("pane.status.connecting"));
  });

  it("shows a connected session with late input as not responding, with a hint", () => {
    chip.render({ status: "connected", inputHealth: "stalled", latencyMs: null });
    expect(label()).toBe(t("pane.status.notResponding"));
    expect(element().className).toBe("pane-status pane-status-not-responding");
    expect(element().title).toBe(t("pane.status.notRespondingHint"));
  });

  it("shows a connected session with stopped input as input lost", () => {
    chip.render({ status: "connected", inputHealth: "lost", latencyMs: null });
    expect(label()).toBe(t("pane.status.inputLost"));
    expect(element().className).toBe("pane-status pane-status-input-lost");
    expect(element().title).toBe(t("pane.status.inputLostHint"));
  });

  it("shows an ended session as disconnected even if its input was late", () => {
    chip.render({ status: "disconnected", inputHealth: "stalled", latencyMs: null });
    expect(label()).toBe(t("pane.status.disconnected"));
    expect(element().className).toBe("pane-status pane-status-disconnected");
  });

  it("labels in the current language", () => {
    setLocale("fr");
    chip.render({ status: "idle", inputHealth: "ok", latencyMs: null });
    expect(label()).toBe(t("pane.status.idle"));
  });

  it.each([
    [23, "Connected · 23 ms"],
    [0, "Connected · <1 ms"],
    [null, "Connected"],
  ])("shows a connected session's latency of %s in the label and tooltip", (latencyMs, expected) => {
    chip.render({ status: "connected", inputHealth: "ok", latencyMs });
    expect(label()).toBe(expected);
    expect(element().title).toBe(expected);
  });

  it("shows no latency for a session that is not responding", () => {
    chip.render({ status: "connected", inputHealth: "stalled", latencyMs: 23 });
    expect(label()).toBe(t("pane.status.notResponding"));
    expect(element().title).toBe(t("pane.status.notRespondingHint"));
  });

  it("shows the latency beside the French label", () => {
    setLocale("fr");
    chip.render({ status: "connected", inputHealth: "ok", latencyMs: 23 });
    expect(label()).toBe("Connecté · 23 ms");
  });
});
