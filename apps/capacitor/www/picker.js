// @ts-check
/// <reference path="../types/shell.d.ts" />

// The server picker: the shell's first screen, and where "Switch server" leads. It finds a
// TruckBed server at the typed address (native code asks the server who it is, since this page
// may not fetch from other origins), warns before plain http:// to a public address, and then
// has the shell reopen with that server's own UI.
import { candidates, needsWarning } from "./address.js";

const TEXT = {
  connect: "Connect",
  connectAnyway: "Connect anyway",
  /** @param {string} host */
  back: (host) => `Back to ${host}`,
  tryAgain: "Try again",
  /** @param {string} host */
  serverUnreachable: (host) => `Couldn't reach ${host}. Check that the server is running and that this device is on the same network.`,
  empty: "Enter the server's address, like 192.168.1.10:8420 or https://media.example.com.",
  looking: "Looking for the server…",
  unreachable: "Couldn't reach a server at that address. Check the address and that this device is on the same network.",
  tls: "The server's certificate isn't trusted by this device.",
  notTruckbed: "That address answered, but it isn't a TruckBed server.",
  /** @param {string} url */
  warning: (url) =>
    `${url} isn't encrypted and isn't on a home network: others on the way can read your password and see what you watch. Use https:// if the server has it.`,
};

const form = /** @type {HTMLFormElement} */ (document.getElementById("form"));
const input = /** @type {HTMLInputElement} */ (document.getElementById("address"));
const button = /** @type {HTMLButtonElement} */ (document.getElementById("connect"));
const back = /** @type {HTMLButtonElement} */ (document.getElementById("back"));
const status = /** @type {HTMLElement} */ (document.getElementById("status"));

const plugin = window.Capacitor?.Plugins?.TruckBedShell;
if (!plugin) throw new Error("truckbed shell: the native bridge is missing");
const shell = plugin;

/** The URL the viewer was warned about: pressing Connect again goes there. */
let warned = "";

/** @param {"" | "error" | "warning"} kind @param {string} text */
function say(kind, text) {
  status.dataset.kind = kind;
  status.textContent = text;
}

/** @param {boolean} busy */
function setBusy(busy) {
  button.disabled = busy;
  input.readOnly = busy;
}

/**
 * The first candidate a TruckBed server answers at, or why none did (the most telling reason).
 * @param {string[]} urls
 * @returns {Promise<{ url: string } | { reason: "unreachable" | "tls" | "not-truckbed" }>}
 */
async function find(urls) {
  /** @type {"unreachable" | "tls" | "not-truckbed"} */
  let reason = "unreachable";
  const tried = new Set();
  const queue = [...urls];
  for (let url = queue.shift(); url; url = queue.shift()) {
    if (tried.has(url)) continue;
    tried.add(url);
    const answer = await shell.probe({ url });
    if (answer.ok) return { url };
    // A redirect (http to https, or to another host) is followed once per address.
    if (answer.reason === "moved" && answer.to) queue.unshift(answer.to);
    else if (answer.reason === "not-truckbed" || (answer.reason === "tls" && reason === "unreachable")) reason = answer.reason;
  }
  return { reason };
}

async function connect() {
  const urls = candidates(input.value);
  if (urls.length === 0) return say("error", TEXT.empty);
  if (warned && urls.includes(warned)) return shell.connect({ url: warned });

  setBusy(true);
  say("", TEXT.looking);
  try {
    const found = await find(urls);
    if ("reason" in found) {
      return say("error", found.reason === "tls" ? TEXT.tls : found.reason === "not-truckbed" ? TEXT.notTruckbed : TEXT.unreachable);
    }
    if (needsWarning(found.url)) {
      warned = found.url;
      button.textContent = TEXT.connectAnyway;
      return say("warning", TEXT.warning(found.url));
    }
    await shell.connect({ url: found.url });
  } finally {
    setBusy(false);
  }
}

form.addEventListener("submit", (e) => {
  e.preventDefault();
  void connect();
});

input.addEventListener("input", () => {
  if (!warned) return;
  warned = "";
  button.textContent = TEXT.connect;
  say("", "");
});

// Opened by "Switch server", or because the server didn't answer: the current server is filled
// in, with a way back to it.
void shell.server().then(({ url, unreachable }) => {
  if (!url) return;
  const host = new URL(url).host;
  input.value = url;
  back.textContent = unreachable ? TEXT.tryAgain : TEXT.back(host);
  back.hidden = false;
  back.addEventListener("click", () => void shell.connect({ url }));
  if (unreachable) say("error", TEXT.serverUnreachable(host));
});
