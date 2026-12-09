import { i18n } from "@/i18n";

/** A readable device name for the session list, e.g. "Chrome on Linux". Browser and system names aren't translated. */
export function browserName(): string {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /Firefox\//.test(ua)
      ? "Firefox"
      : /Chrome\//.test(ua)
        ? "Chrome"
        : /Safari\//.test(ua)
          ? "Safari"
          : i18n.t("device.browser");
  const os = /Windows/.test(ua)
    ? "Windows"
    : /Android/.test(ua)
      ? "Android"
      : /iPhone|iPad/.test(ua)
        ? "iOS"
        : /Mac OS/.test(ua)
          ? "macOS"
          : /Web0S|webOS/.test(ua)
            ? "webOS"
            : /Tizen/.test(ua)
              ? "Tizen"
              : /Linux/.test(ua)
                ? "Linux"
                : "";
  return os ? i18n.t("device.browserOn", { browser, os }) : browser;
}
