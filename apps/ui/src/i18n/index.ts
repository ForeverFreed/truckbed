import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { en } from "./en";

/**
 * Strings live in locale files, never in components (DESIGN.md §15). English is bundled; other
 * locales get added as lazily loaded files next to `en.ts`. Keys are type-checked against
 * `en` (see `i18next.d.ts`).
 */
export const defaultNS = "translation";
export const resources = { en: { translation: en } } as const;

void i18n.use(initReactI18next).init({
  lng: "en",
  fallbackLng: "en",
  defaultNS,
  resources,
  // React escapes for us.
  interpolation: { escapeValue: false },
  returnNull: false,
});

// `lang` and `dir` on <html>: screen readers pick the voice from `lang`, and RTL styles
// key off `[dir="rtl"]` (Chromium 85 has no `:dir()`).
const applyLanguage = (lng: string) => {
  document.documentElement.lang = lng;
  document.documentElement.dir = i18n.dir(lng);
};
applyLanguage(i18n.language);
i18n.on("languageChanged", applyLanguage);

export { i18n };
