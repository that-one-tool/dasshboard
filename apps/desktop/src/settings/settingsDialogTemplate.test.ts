/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect } from "vitest";
import { t } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { settingsDialogHtml } from "./settingsDialogTemplate";

function render(): HTMLElement {
  const root = document.createElement("div");
  root.innerHTML = settingsDialogHtml();
  return root;
}

describe("settingsDialogHtml", () => {
  it("shows the text of its key in every translated element", () => {
    const translated = [...render().querySelectorAll<HTMLElement>("[data-i18n]")];
    expect(translated.length).toBeGreaterThan(0);
    for (const element of translated) {
      expect(element.textContent).toBe(t(element.dataset.i18n as MessageKey));
    }
  });

  it("names an existing panel on every tab", () => {
    const root = render();
    const tabs = [...root.querySelectorAll<HTMLElement>('[role="tab"]')];
    expect(tabs.length).toBeGreaterThan(0);
    for (const tab of tabs) {
      const panel = root.querySelector(`[data-panel="${tab.dataset.tab}"]`);
      expect(panel?.id).toBe(tab.getAttribute("aria-controls"));
      expect(panel?.getAttribute("aria-labelledby")).toBe(tab.id);
    }
  });
});
