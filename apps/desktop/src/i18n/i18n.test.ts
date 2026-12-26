/**
 * @vitest-environment happy-dom
 *
 * Tests for the i18n runtime: locale resolution (stored → OS → English),
 * interpolation, plural selection per locale, translation completeness of the
 * French table, DOM translation, and locale-change notifications.
 *
 * The suite restores English at the end of each test so the default-locale
 * assumption the rest of the app's tests rely on is never left perturbed.
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import { en } from "./en";
import { app as enApp } from "./en/app";
import { sidebar as enSidebar } from "./en/sidebar";
import { files as enFiles } from "./en/files";
import { fr } from "./fr";
import { es } from "./es";
import { de } from "./de";
import { it as italian } from "./it";
import { pt } from "./pt";
import { zh } from "./zh";
import { ja } from "./ja";
import {
  SUPPORTED_LOCALES,
  applyDomTranslations,
  getLocale,
  isSupportedLocale,
  onLocaleChange,
  resolveLocale,
  setLocale,
  t,
  tp,
  translateIn,
} from "./index";

afterEach(() => {
  setLocale("en");
  vi.restoreAllMocks();
});

describe("translation tables", () => {
  const tables = { fr, es, de, it: italian, pt, zh, ja } as const;

  it("puts no key in two parts of the English table", () => {
    const partKeys = [enApp, enSidebar, enFiles].flatMap((part) => Object.keys(part));
    expect(partKeys.length).toBe(Object.keys(en).length);
  });

  for (const [name, table] of Object.entries(tables)) {
    it(`${name} defines every English key (no missing translations)`, () => {
      const missing = Object.keys(en).filter((k) => !(k in table));
      expect(missing).toEqual([]);
    });

    it(`${name} adds no keys English lacks (no stale keys)`, () => {
      const extra = Object.keys(table).filter((k) => !(k in en));
      expect(extra).toEqual([]);
    });
  }
});

describe("t", () => {
  it("returns the English string by default", () => {
    expect(t("common.close")).toBe("Close");
  });

  it("returns the active locale's string after setLocale", () => {
    setLocale("fr");
    expect(t("common.close")).toBe("Fermer");
  });

  it("interpolates named parameters", () => {
    expect(t("sftp.downloadedToast", { name: "web01" })).toBe("Downloaded web01");
  });

  it("leaves an unmatched placeholder in place", () => {
    // `error.prefix` expects {message}; passing none leaves the token.
    expect(t("error.prefix")).toBe("Error: {message}");
  });
});

describe("tp (plural)", () => {
  it("selects the English one/other forms by n === 1", () => {
    expect(tp("sftp.count", 1)).toBe("1 item");
    expect(tp("sftp.count", 3)).toBe("3 items");
    expect(tp("sftp.count", 0)).toBe("0 items");
  });

  it("treats 0 and 1 as singular in French", () => {
    setLocale("fr");
    expect(tp("sftp.count", 0)).toBe("0 élément"); // fr singular, count interpolated
    expect(tp("sftp.count", 1)).toBe("1 élément");
    expect(tp("sftp.count", 2)).toBe("2 éléments");
  });

  // French (and Brazilian Portuguese) count 0 as singular, so a singular
  // form that spells out "1" would read "1 élément" for an empty folder.
  it("shows the real count in every singular form", () => {
    setLocale("fr");
    expect(tp("sftp.count", 0)).toBe("0 élément");
    const tables = { en, fr, es, de, it: italian, pt, zh, ja };
    for (const [name, table] of Object.entries(tables)) {
      for (const [key, value] of Object.entries(table)) {
        if (key.endsWith(".one")) expect(value, `${name} ${key}`).not.toMatch(/(^|[^\d{])1([^\d}]|$)/);
      }
    }
  });

  it("uses the one form for exactly 1 in Italian", () => {
    setLocale("it");
    expect(tp("sftp.count", 1)).toBe("1 elemento");
    expect(tp("sftp.count", 0)).toBe("0 elementi");
  });

  it("always uses the other form for Chinese and Japanese (no plural)", () => {
    setLocale("zh");
    expect(tp("sftp.count", 1)).toBe("1 项");
    expect(tp("sftp.count", 3)).toBe("3 项");
    setLocale("ja");
    expect(tp("sftp.count", 1)).toBe("1 件");
    expect(tp("sftp.count", 3)).toBe("3 件");
  });

  it("merges extra params alongside the count", () => {
    expect(tp("devices.importedSshSkipped", 2, { skipped: 3 })).toBe(
      "Imported 2 devices from SSH config (3 skipped)",
    );
  });
});

describe("resolveLocale", () => {
  it("prefers a stored supported locale", () => {
    expect(resolveLocale("fr", ["en-US"])).toBe("fr");
  });

  it("falls back to the OS primary subtag when no stored locale", () => {
    expect(resolveLocale(null, ["fr-CA", "en"])).toBe("fr");
  });

  it("resolves each shipped OS locale from its primary subtag", () => {
    expect(resolveLocale(null, ["de-DE"])).toBe("de");
    expect(resolveLocale(null, ["es-ES"])).toBe("es");
    expect(resolveLocale(null, ["it-IT"])).toBe("it");
    expect(resolveLocale(null, ["pt-BR"])).toBe("pt");
    expect(resolveLocale(null, ["zh-Hans-CN"])).toBe("zh");
    expect(resolveLocale(null, ["ja-JP"])).toBe("ja");
  });

  it("falls back to English for an unsupported OS locale", () => {
    expect(resolveLocale(null, ["ko-KR", "ru"])).toBe("en");
  });

  it("ignores an unsupported stored value and uses the OS", () => {
    expect(resolveLocale("ko", ["fr"])).toBe("fr");
  });

  it("returns English when nothing matches and no OS info", () => {
    expect(resolveLocale(undefined, [])).toBe("en");
  });
});

describe("isSupportedLocale", () => {
  it("accepts shipped locales and rejects others", () => {
    for (const loc of SUPPORTED_LOCALES) expect(isSupportedLocale(loc)).toBe(true);
    expect(isSupportedLocale("ko")).toBe(false);
    expect(isSupportedLocale(null)).toBe(false);
  });
});

describe("setLocale + onLocaleChange", () => {
  it("notifies subscribers on a real change, not a no-op", () => {
    const spy = vi.fn();
    const off = onLocaleChange(spy);
    setLocale("en"); // already English → no notification
    expect(spy).not.toHaveBeenCalled();
    setLocale("fr");
    expect(spy).toHaveBeenCalledTimes(1);
    expect(getLocale()).toBe("fr");
    off();
    setLocale("en");
    expect(spy).toHaveBeenCalledTimes(1); // unsubscribed
  });

  it("coerces an unsupported locale to English", () => {
    setLocale("ko" as never);
    expect(getLocale()).toBe("en");
  });
});

describe("applyDomTranslations", () => {
  it("translates text, title, and aria-label attributes", () => {
    setLocale("fr");
    const root = document.createElement("div");
    root.innerHTML = `
      <span data-i18n="common.save"></span>
      <button data-i18n-title="devices.add.title" data-i18n-aria="devices.add.title"></button>
      <span data-i18n="not.a.real.key">keep</span>
    `;
    applyDomTranslations(root);
    expect(root.querySelector("span")?.textContent).toBe("Enregistrer");
    const btn = root.querySelector("button");
    expect(btn?.getAttribute("title")).toBe("Ajouter un appareil");
    expect(btn?.getAttribute("aria-label")).toBe("Ajouter un appareil");
    // An unknown key is left untouched (non-fatal).
    expect(root.querySelectorAll("span")[1]?.textContent).toBe("keep");
  });
});

describe("translateIn", () => {
  afterEach(() => setLocale("en"));

  it("translates in the given locale, whatever the current one", () => {
    setLocale("fr");
    expect(translateIn("de", "settings.language.system")).toBe(de["settings.language.system"]);
    expect(translateIn("en", "settings.language.system")).toBe(en["settings.language.system"]);
    expect(t("settings.language.system")).toBe(fr["settings.language.system"]);
  });
});
