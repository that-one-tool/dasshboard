/**
 * The saved-profile list of the sidebar: header buttons, one row per profile
 * and the loaded profile's status dot. It only renders and passes clicks on.
 */

import type { Profile } from "../ipc";
import {
  pencilIcon,
  trashIcon,
  starIcon,
  starFillIcon,
  plusIcon,
  saveIcon,
  saveAsIcon,
  exportIcon,
  importIcon,
} from "../ui/icons";
import { listen } from "../ui/dom";
import { t } from "../i18n";

export interface ProfileListView {
  profiles: readonly Profile[];
  defaultId: string | null;
  loadedId: string | null;
}

export interface ProfileListActions {
  onSave(): void;
  onSaveAs(): void;
  onExport(): void;
  onImport(): void;
  onLoad(profile: Profile): void;
  onOpenInTab(profile: Profile): void;
  onRename(profile: Profile): void;
  onDelete(profile: Profile): void;
  onToggleDefault(profile: Profile, isDefault: boolean): void;
}

export function renderProfileList(
  list: HTMLElement,
  view: ProfileListView,
  actions: ProfileListActions,
): void {
  list.innerHTML = headerHtml();
  wireHeader(list, actions);
  if (view.profiles.length === 0) return void list.appendChild(emptyNote());
  for (const profile of view.profiles) list.appendChild(profileItem(profile, view, actions));
}

export function showProfileDirty(list: HTMLElement, dirty: boolean): void {
  const dot = list.querySelector<HTMLElement>(".profile-item-loaded .profile-status-dot");
  if (!dot) return;
  dot.classList.toggle("dirty", dirty);
  dot.title = dirty ? t("profiles.bar.dirty") : t("profiles.item.current");
}

function headerHtml(): string {
  return `
    <div class="sidebar-section-title">
      <span class="sidebar-section-title-text">${t("profiles.title")}</span>
      <div class="profile-header-actions">
        <button type="button" class="btn btn-icon profile-export-btn"
          title="${t("profiles.export.title")}" aria-label="${t("common.export")}">${exportIcon}</button>
        <button type="button" class="btn btn-icon profile-import-btn"
          title="${t("profiles.import.title")}" aria-label="${t("common.import")}">${importIcon}</button>
        <button type="button" class="btn btn-icon" data-action="save"
          title="${t("profiles.bar.save")}" aria-label="${t("profiles.bar.save")}">${saveIcon}</button>
        <button type="button" class="btn btn-icon" data-action="save-as"
          title="${t("profiles.bar.saveAs")}" aria-label="${t("profiles.bar.saveAs")}">${saveAsIcon}</button>
      </div>
    </div>
  `;
}

function wireHeader(list: HTMLElement, actions: ProfileListActions): void {
  listen(list, '[data-action="save"]', "click", () => actions.onSave());
  listen(list, '[data-action="save-as"]', "click", () => actions.onSaveAs());
  listen(list, ".profile-export-btn", "click", () => actions.onExport());
  listen(list, ".profile-import-btn", "click", () => actions.onImport());
}

function emptyNote(): HTMLElement {
  const empty = document.createElement("p");
  empty.className = "sidebar-empty";
  empty.textContent = t("profiles.empty");
  return empty;
}

function profileItem(
  profile: Profile,
  view: ProfileListView,
  actions: ProfileListActions,
): HTMLElement {
  const item = document.createElement("div");
  item.className = "profile-item";
  const isDefault = profile.id === view.defaultId;
  const isLoaded = profile.id === view.loadedId;
  item.classList.toggle("profile-item-loaded", isLoaded);
  item.innerHTML = loadButtonHtml(isLoaded) + itemActionsHtml(isDefault);
  const nameEl = item.querySelector<HTMLElement>(".profile-item-name");
  if (nameEl) nameEl.textContent = profile.name;
  wireItem(item, profile, isDefault, actions);
  return item;
}

function loadButtonHtml(isLoaded: boolean): string {
  return `
    <button type="button" class="profile-name" data-action="load"
      title="${t("profiles.item.load")}">
      <span class="profile-status-dot"${isLoaded ? "" : " hidden"}
        title="${t("profiles.item.current")}" aria-hidden="true">&bull;</span>
      <span class="profile-item-name"></span>
    </button>
  `;
}

function itemActionsHtml(isDefault: boolean): string {
  return `
    <div class="profile-item-actions">
      <button type="button" class="btn btn-icon" data-action="open-tab"
        title="${t("profiles.item.openInTab")}" aria-label="${t("profiles.item.openInTab")}">${plusIcon}</button>
      ${defaultButtonHtml(isDefault)}
      <button type="button" class="btn btn-icon" data-action="rename"
        title="${t("profiles.item.rename")}" aria-label="${t("profiles.item.rename")}">${pencilIcon}</button>
      <button type="button" class="btn btn-icon btn-danger" data-action="delete"
        title="${t("profiles.item.delete")}" aria-label="${t("profiles.item.delete")}">${trashIcon}</button>
    </div>
  `;
}

function defaultButtonHtml(isDefault: boolean): string {
  const star = isDefault
    ? { activeClass: " btn-star-active", label: t("profiles.item.unsetDefault"), icon: starFillIcon }
    : { activeClass: "", label: t("profiles.item.setDefault"), icon: starIcon };
  return `<button type="button" class="btn btn-icon${star.activeClass}"
    data-action="default"
    title="${star.label}"
    aria-label="${star.label}"
    aria-pressed="${isDefault}">${star.icon}</button>`;
}

function wireItem(
  item: HTMLElement,
  profile: Profile,
  isDefault: boolean,
  actions: ProfileListActions,
): void {
  listen(item, '[data-action="load"]', "click", () => actions.onLoad(profile));
  listen(item, '[data-action="open-tab"]', "click", () => actions.onOpenInTab(profile));
  listen(item, '[data-action="default"]', "click", () => actions.onToggleDefault(profile, isDefault));
  listen(item, '[data-action="rename"]', "click", () => actions.onRename(profile));
  listen(item, '[data-action="delete"]', "click", () => actions.onDelete(profile));
}
