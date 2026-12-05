// @ts-check

// What the server picker does with a typed address: which URLs to try, and whether an address
// is on a home network (plain http:// to anything else gets a warning first; docs/decisions.md,
// "Android shell"). No DOM in here, so `node --test` runs it.

/** The port a TruckBed server listens on unless its owner changed it. */
const DEFAULT_PORT = 8420;

/**
 * A server URL as the shell stores it: scheme, host, port and path, with no trailing slash,
 * query or fragment. `null` when it isn't an http(s) URL.
 * @param {string} url
 * @returns {string | null}
 */
export function normalize(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
  if (!parsed.hostname || parsed.username || parsed.password) return null;
  return parsed.origin + parsed.pathname.replace(/\/+$/, "");
}

/**
 * The URLs to try for what was typed, in order. With a scheme: that URL only. Without one:
 * https, then http, then http on TruckBed's own port when none was given.
 * @param {string} input
 * @returns {string[]}
 */
export function candidates(input) {
  const typed = input.trim();
  if (!typed || /\s/.test(typed)) return [];
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(typed)) {
    const url = normalize(typed);
    return url ? [url] : [];
  }
  const https = normalize(`https://${typed}`);
  const http = normalize(`http://${typed}`);
  if (!https || !http) return [];
  const list = [https, http];
  const parsed = new URL(http);
  if (!parsed.port) {
    parsed.port = String(DEFAULT_PORT);
    const withPort = normalize(parsed.href);
    if (withPort) list.push(withPort);
  }
  return list;
}

/**
 * Whether a host name or address is on a home network, this device, or a private overlay
 * network: private and link-local IP ranges, the shared range VPNs such as Tailscale use
 * (100.64.0.0/10), names with no dot, and the suffixes home networks use.
 * @param {string} hostname as `URL.hostname` gives it (IPv6 in brackets)
 */
export function isPrivateHost(hostname) {
  const host = hostname.toLowerCase().replace(/\.$/, "");
  if (host.startsWith("[")) {
    const v6 = host.slice(1, -1);
    // Loopback, unique local (fc00::/7) and link-local (fe80::/10).
    return v6 === "::1" || /^f[cd][0-9a-f]{2}:/.test(v6) || /^fe[89ab][0-9a-f]:/.test(v6);
  }
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (v4) {
    const a = Number(v4[1]);
    const b = Number(v4[2]);
    return (
      a === 10 ||
      a === 127 ||
      (a === 169 && b === 254) ||
      (a === 172 && b >= 16 && b <= 31) ||
      (a === 192 && b === 168) ||
      (a === 100 && b >= 64 && b <= 127)
    );
  }
  if (!host.includes(".")) return true;
  return /\.(local|localhost|lan|home|internal|home\.arpa|ts\.net)$/.test(host);
}

/**
 * Whether connecting to `url` needs the viewer's say-so first: plain http:// to an address
 * that isn't private, where anyone on the way can read the password.
 * @param {string} url a normalized server URL
 */
export function needsWarning(url) {
  const parsed = new URL(url);
  return parsed.protocol === "http:" && !isPrivateHost(parsed.hostname);
}
