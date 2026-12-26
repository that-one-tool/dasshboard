/** Markup of the settings dialog, in the current locale. */

import { SUPPORTED_LOCALES, localeName, resolveLocale, t, translateIn } from "../i18n";
import type { MessageKey } from "../i18n/en";

export function settingsDialogHtml(): string {
  return `
    <div class="dialog-overlay"></div>
    <div class="dialog-content settings-content">
      <div class="dialog-header"><h2 id="settings-title" data-i18n="settings.title">${t("settings.title")}</h2></div>
      ${tabListHtml()}
      <div class="settings-body">
        ${generalPanelHtml()}
        ${connectionsPanelHtml()}
      </div>
      <div class="form-actions">
        <button type="button" class="btn btn-secondary" data-action="close" data-i18n="common.close">${t("common.close")}</button>
      </div>
    </div>
  `;
}

function tabListHtml(): string {
  return `
    <div class="settings-tabs" role="tablist"
      data-i18n-aria="settings.title" aria-label="${t("settings.title")}">
      ${tabHtml("general", true)}
      ${tabHtml("connections", false)}
    </div>
  `;
}

function tabHtml(name: "general" | "connections", selected: boolean): string {
  const key = `settings.tab.${name}` as const;
  return `<button type="button" class="settings-tab" role="tab" id="settings-tab-${name}"
    data-tab="${name}" aria-controls="settings-panel-${name}" aria-selected="${selected}"
    data-i18n="${key}" tabindex="${selected ? 0 : -1}">${t(key)}</button>`;
}

function generalPanelHtml(): string {
  return `
    <div class="settings-panel" role="tabpanel" id="settings-panel-general"
      data-panel="general" aria-labelledby="settings-tab-general">
      ${fieldHtml("settings.language", `<select class="settings-language">${languageOptionsHtml()}</select>`)}
      ${fieldHtml("settings.fontFamily", `<input type="text" class="settings-font-family" />`)}
      ${fieldHtml("settings.fontSize", `<input type="number" class="settings-font-size" min="6" max="40" step="1" />`)}
      ${fieldHtml(
        "settings.scrollback",
        `<input type="number" class="settings-scrollback" min="0" max="100000" step="100" />`,
        "settings.scrollback.hint",
      )}
      ${checkboxHtml("settings-check-updates", "settings.updates.checkOnLaunch")}
      ${checkboxHtml("settings-close-to-tray", "settings.tray.closeToTray")}
    </div>
  `;
}

function connectionsPanelHtml(): string {
  return `
    <div class="settings-panel" role="tabpanel" id="settings-panel-connections"
      data-panel="connections" aria-labelledby="settings-tab-connections" hidden>
      ${fieldHtml(
        "settings.keepalive.interval",
        `<input type="number" class="settings-keepalive-interval" min="0" max="3600" step="5" />`,
        "settings.keepalive.interval.hint",
      )}
      ${fieldHtml(
        "settings.keepalive.countMax",
        `<input type="number" class="settings-keepalive-count" min="1" max="10" step="1" />`,
        "settings.keepalive.countMax.hint",
      )}
      ${sftpFieldsHtml()}
    </div>
  `;
}

function sftpFieldsHtml(): string {
  return `
    ${fieldHtml(
      "settings.sftp.idleDisconnect",
      `<input type="number" class="settings-sftp-idle" min="0" max="1440" step="1" />`,
      "settings.sftp.idleDisconnect.hint",
    )}
    ${fieldHtml(
      "settings.sftp.editor",
      `<input type="text" class="settings-sftp-editor" spellcheck="false" autocomplete="off" />`,
      "settings.sftp.editor.hint",
    )}
  `;
}

/** The language <select>: a "System default" option (value "") that clears
 * the stored language back to OS-follow, then one option per shipped locale.
 * Like the locale names, the system entry is named in its own language: the
 * OS one (no `data-i18n`, so a language switch leaves it as is). */
function languageOptionsHtml(): string {
  const osLocale = resolveLocale(null);
  const systemLabel = translateIn(osLocale, "settings.language.system");
  return [
    `<option value="" lang="${osLocale}">${systemLabel}</option>`,
    ...SUPPORTED_LOCALES.map(
      (loc) => `<option value="${loc}" lang="${loc}">${localeName(loc)}</option>`,
    ),
  ].join("");
}

function fieldHtml(label: MessageKey, control: string, hint?: MessageKey): string {
  return `
    <label class="form-field">
      <span data-i18n="${label}">${t(label)}</span>
      ${control}
      ${hint ? hintHtml(hint) : ""}
    </label>
  `;
}

function hintHtml(key: MessageKey): string {
  return `<small class="form-hint" data-i18n="${key}">${t(key)}</small>`;
}

function checkboxHtml(
  name: "settings-check-updates" | "settings-close-to-tray",
  key: "settings.updates.checkOnLaunch" | "settings.tray.closeToTray",
): string {
  const hintKey = `${key}.hint` as const;
  return `
    <div class="form-group form-group-checkbox">
      <label>
        <input type="checkbox" class="${name}"
          aria-describedby="${name}-hint" />
        <span data-i18n="${key}">${t(key)}</span>
      </label>
      <small class="form-hint" id="${name}-hint"
      data-i18n="${hintKey}">${t(hintKey)}</small>
    </div>
  `;
}
