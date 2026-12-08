import { frameScript } from "./frameScript";

/**
 * A plugin page's document as the app frames it (`docs/plugins.md`, Pages): the page's own
 * markup with the app's policy and the bridge in front of it.
 */

/** A host name as an image source can name it: letters, digits, `-` and dots, nothing else. */
const HOST = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,62})(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,62}))*$/;

/**
 * The page's policy: inline scripts and styles only, pictures, sound and video from data and
 * blobs (and, for pictures, the plugin's approved hosts over https), fonts from data, no
 * connections, no form submissions, no `<base>`. `*` (any host) adds none: a page gets its
 * pictures from such a plugin through its routes.
 */
export function pagePolicy(imageHosts: string[]): string {
  const hosts = imageHosts.filter((h) => HOST.test(h)).map((h) => ` https://${h.toLowerCase()}`);
  return [
    "default-src 'none'",
    "script-src 'unsafe-inline'",
    "style-src 'unsafe-inline'",
    `img-src data: blob:${Array.from(new Set(hosts)).join("")}`,
    "media-src data: blob:",
    "font-src data:",
    "connect-src 'none'",
    "form-action 'none'",
    "base-uri 'none'",
  ].join("; ");
}

const escapeAttribute = (value: string) => value.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** A leading doctype (after a byte order mark, white space and comments): it stays first. */
const DOCTYPE = /^\uFEFF?(?:\s|<!--[\s\S]*?-->)*<!doctype\b[^>]*>/i;

/**
 * `srcdoc` for the frame: the policy and the bridge come before any of the plugin's markup,
 * so they're in force when it's parsed. A document with a doctype keeps it first (and its
 * mode); one without (a bare fragment, or `<html>` with none) gets `<!doctype html>`, so it
 * never renders in quirks mode. The plugin's `<html>`, `<head>` and their attributes follow
 * and are merged by the parser as usual.
 */
export function pageSrcdoc(html: string, imageHosts: string[]): string {
  const head = `<meta http-equiv="Content-Security-Policy" content="${escapeAttribute(pagePolicy(imageHosts))}"><script>${frameScript()}</script>`;
  const doctype = DOCTYPE.exec(html);
  return doctype ? doctype[0] + head + html.slice(doctype[0].length) : `<!doctype html>${head}${html}`;
}
