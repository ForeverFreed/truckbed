// Chromium 85 smoke test (DESIGN.md §18.1): the oldest engine we support, 2022 Samsung TVs.
// Drives the real UI on a real server (dev/scripts/ui-e2e.sh) and fails on any script error,
// or when a screen doesn't render. Run by puppeteer-core 5.2, whose protocol matches M85.
// The player opens on a real playback session, but its stream is made up (`fakeStream`): this
// build has no H.264 or AAC, which is what the server converts to. The player's own code, hls.js
// up to its first segment request and the controls run here; taking segments apart, filling the
// buffer, decoding and seeking don't.
const puppeteer = require("puppeteer-core");

const BASE = process.env.E2E_BASE;
const SHOTS = "/state/screens/e2e";
/** How long a state the page is on its way to may take before its check fails. */
const WAIT_MS = 10000;

/**
 * The playlists of a playback session, made up for this engine: two VP9 renditions, which it can
 * play, so hls.js accepts them, attaches its Media Source and asks for the first segment.
 */
const STREAM = {
  "master.m3u8": [
    "#EXTM3U",
    "#EXT-X-VERSION:7",
    '#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720,CODECS="vp09.00.31.08"',
    "c85-720p/index.m3u8",
    '#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS="vp09.00.21.08"',
    "c85-360p/index.m3u8",
  ].join("\n"),
  "index.m3u8": [
    "#EXTM3U",
    "#EXT-X-VERSION:7",
    "#EXT-X-TARGETDURATION:10",
    "#EXT-X-PLAYLIST-TYPE:VOD",
    '#EXT-X-MAP:URI="init.mp4"',
    "#EXTINF:10.0,",
    "0.m4s",
    "#EXTINF:10.0,",
    "1.m4s",
    "#EXT-X-ENDLIST",
  ].join("\n"),
};

/**
 * Answers a session's playlists with `STREAM` and never answers its segments, so the player stays
 * where it waits for its first picture. Everything else reaches the server, the session's start
 * and end included.
 */
const fakeStream = (req) => {
  const file = (/^\/api\/v1\/playback\/[^/]+\/(?:.+\/)?([^/]+\.(?:m3u8|mp4|m4s))$/.exec(new URL(req.url()).pathname) || [])[1];
  if (!file) return req.continue();
  if (STREAM[file]) return req.respond({ status: 200, contentType: "application/vnd.apple.mpegurl", body: STREAM[file] });
  return undefined;
};

async function main() {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME85,
    args: ["--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--lang=en-US"],
  });
  const problems = [];
  let page;
  const checks = {};
  const check = (name, ok, detail) => {
    checks[name] = ok ? "ok" : `FAIL ${detail ?? ""}`;
    if (!ok) problems.push(detail ? `${name}: ${detail}` : name);
  };
  /**
   * Checks that the page comes to a state: `reached` (run in the page, with `args`) turns true.
   * If it doesn't, the check fails and says what was awaited and what `seen` finds instead.
   */
  const checkReaches = async (name, awaited, reached, seen, ...args) => {
    const error = await page.waitForFunction(reached, { timeout: WAIT_MS }, ...args).then(
      () => null,
      (e) => e,
    );
    check(name, !error, error && `waited for ${awaited}; found ${JSON.stringify(await page.evaluate(seen))} (${error.message})`);
  };
  try {
    page = await browser.newPage();
    page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
    page.on("console", (m) => {
      // 401 before sign-in is expected; anything else logged as an error is a failure.
      if (m.type() === "error" && !/401/.test(m.text())) problems.push(`console: ${m.text()}`);
    });
    // The browser's own question before a page with unsaved changes is left (a check that fails
    // before Discard): answered, because an open one stops every later step, this script's end too.
    page.on("dialog", (d) => {
      problems.push(`dialog (${d.type()}): ${d.message()}`);
      void d.accept();
    });
    const api = [];
    page.on("response", (r) => r.url().includes("/api/") && api.push(`${r.request().method()} ${r.url().replace(BASE, "")} ${r.status()}`));
    page.on("requestfailed", (r) => api.push(`${r.method()} ${r.url().replace(BASE, "")} failed: ${r.failure()?.errorText}`));
    page.apiLog = api;
    await page.setViewport({ width: 1920, height: 1080 });
    checks.browser = await browser.version();

    // Sign in through the real form. (Pages load with "load", not "networkidle0": the live
    // event stream keeps a request open while the app runs.)
    await page.goto(`${BASE}/`, { waitUntil: "load" });
    await page.waitForSelector("input[autocomplete=username]", { timeout: 10000 });
    await page.type("input[autocomplete=username]", process.env.E2E_USER);
    await page.type("input[type=password]", process.env.E2E_PASSWORD);
    await page.keyboard.press("Enter");
    await page.waitForSelector("nav a[href^='/library/']", { timeout: 10000 });
    await page.waitForFunction(() => [...document.querySelectorAll("h2")].some((h) => /Recently added/.test(h.textContent)), { timeout: 10000 }).catch(() => {});
    const headings = await page.$$eval("h2", (els) => els.map((e) => e.textContent));
    check("home renders rows", headings.some((h) => /Recently added/.test(h)), JSON.stringify(headings));
    check("fonts load", await page.evaluate(() => document.fonts.check('16px "Atkinson Hyperlegible Next"')));
    // Direction-dependent offsets must survive lowering for Chromium 85 (DESIGN.md §18.1): the
    // sidebar sits at the left edge and nothing in <main> starts underneath it.
    const layout = await page.evaluate(() => {
      const nav = document.querySelector("nav").getBoundingClientRect();
      const card = document.querySelector("main a[href^='/item/']");
      const heading = document.querySelector("main h2");
      return {
        navLeft: nav.left,
        navRight: nav.right,
        cardLeft: card ? card.getBoundingClientRect().left : null,
        headingLeft: heading ? heading.getBoundingClientRect().left : null,
      };
    });
    check(
      "sidebar at the edge, content beside it",
      layout.navLeft < 20 && layout.navRight > 150 && layout.cardLeft !== null && layout.cardLeft >= layout.navRight,
      JSON.stringify(layout),
    );
    // Page gutters are token-valued logical paddings; a dropped shorthand puts text flush
    // against the sidebar.
    check("page gutter applied", layout.headingLeft !== null && layout.headingLeft - layout.navRight >= 16, JSON.stringify(layout));
    await page.screenshot({ path: `${SHOTS}/c85-tv-home.png` });

    // Library grid (virtualized). Wait for the library page itself: Home's cards match the same
    // selector, and on a slow machine the page switch lands after them (and then moves focus).
    await page.click("nav a[href^='/library/']");
    await page
      .waitForFunction(() => location.pathname.startsWith("/library/") && document.querySelector("main [role=search]") && document.querySelector("main a[href^='/item/']"), { timeout: 10000 })
      .catch(() => {});
    const cards = await page.$$eval("main a[href^='/item/']", (a) => a.length);
    check("library grid renders cards", cards > 0, String(cards));
    await page.screenshot({ path: `${SHOTS}/c85-tv-library.png` });

    // Radix menu: opens from the keyboard, Esc closes it, focus goes back to the trigger.
    const focused = () =>
      page.evaluate(() => {
        const a = document.activeElement;
        return a ? `${a.tagName.toLowerCase()} ${a.getAttribute("aria-label") || a.getAttribute("href") || a.id || ""}`.trim() : "none";
      });
    await page.waitForSelector("button[aria-label^='Account']", { timeout: 10000 });
    await page.focus("button[aria-label^='Account']");
    const before = await focused();
    await page.keyboard.press("Enter");
    await page.waitForSelector("[role=menu]", { timeout: 3000 }).catch(() => {});
    check("profile menu opens", Boolean(await page.$("[role=menu]")), `focus before Enter: ${before}; now: ${await focused()}`);
    await page.keyboard.press("Escape");
    // Wait for the outcome, not a fixed time: on a busy 2-core CI runner Radix's focus
    // restore can land later than 300 ms. A real regression still fails after 3 s.
    await page.waitForFunction(() => !document.querySelector("[role=menu]"), { timeout: 3000 }).catch(() => {});
    check("Esc closes menu", !(await page.$("[role=menu]")));
    await page
      .waitForFunction(() => (document.activeElement?.getAttribute("aria-label") || "").startsWith("Account"), { timeout: 3000 })
      .catch(() => {});
    check(
      "focus returns to trigger",
      await page.evaluate(() => (document.activeElement?.getAttribute("aria-label") || "").startsWith("Account")),
      `focused: ${await focused()}`,
    );

    // Item details (focus + Enter, as a remote does: a pointer click at the card's center
    // would hit its Play button), then Back restores the library URL.
    await page.focus("main a[href^='/item/']");
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => location.pathname.startsWith("/item/"), { timeout: 10000 });
    // Check the element that was waited for: querying again can race a re-render.
    const heading = await page.waitForSelector("h1", { timeout: 10000 });
    check("item page renders", Boolean(heading));
    await page.goBack();
    await page.waitForSelector("a[href^='/item/']", { timeout: 10000 });
    check("Back returns to library", /\/library\//.test(page.url()), page.url());

    // Search (URL-backed).
    await page.goto(`${BASE}/search?q=test`, { waitUntil: "load" });
    await page.waitForSelector("main a[href^='/item/']", { timeout: 10000 }).catch(() => {});
    const results = await page.$$eval("a[href^='/item/']", (a) => a.length);
    check("search finds sample titles", results > 0, String(results));

    // A plugin's section of results (DESIGN.md §6.11), faked: the answer is read from a stream
    // and drawn as rows that stay inside the page, and an action replaces its item.
    await page.setRequestInterception(true);
    const fakePlugin = (r) => {
      const url = new URL(r.url());
      if (url.pathname === "/api/v1/ui/extensions") {
        const plugins = [{ id: "c85", name: "C85", slots: [{ slot: "search_results", title: "From a plugin", route: "/search" }], pages: [], scripts: [], imageHosts: [] }];
        return r.respond({ status: 200, contentType: "application/json", body: JSON.stringify({ plugins }) });
      }
      if (url.pathname === "/api/v1/plugins/c85/http/search") {
        const item = { id: "dune", title: "Dune from a plugin", subtitle: "2021 · Movie", status: r.method() === "POST" ? "Requested" : "Available" };
        const body = r.method() === "POST" ? { message: "Requested", item } : { items: [{ ...item, actions: [{ id: "request", label: "Request" }] }] };
        return r.respond({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
      }
      return r.continue();
    };
    page.on("request", fakePlugin);
    await page.goto(`${BASE}/search?q=test`, { waitUntil: "load" });
    const slot = await page
      .waitForFunction(() => [...document.querySelectorAll("main section li")].find((li) => /Dune from a plugin/.test(li.textContent)), { timeout: 10000 })
      .catch(() => null);
    const slotLayout = await page.evaluate(() => {
      const li = [...document.querySelectorAll("main section li")].find((el) => /Dune from a plugin/.test(el.textContent));
      const main = document.querySelector("main").getBoundingClientRect();
      const r = li ? li.getBoundingClientRect() : null;
      return r && { width: r.width, inside: r.left >= main.left && r.right <= main.right + 0.5 };
    });
    check("plugin section renders inside the page", Boolean(slot) && slotLayout && slotLayout.width > 100 && slotLayout.inside, JSON.stringify(slotLayout));
    await page.evaluate(() => [...document.querySelectorAll("main section button")].find((b) => /Request/.test(b.textContent)).click());
    const replaced = await page
      .waitForFunction(() => [...document.querySelectorAll("main section li")].some((li) => /Requested/.test(li.textContent)), { timeout: 10000 })
      .catch(() => null);
    check("plugin action replaces its item", Boolean(replaced));
    page.off("request", fakePlugin);
    await page.setRequestInterception(false);

    // A playlist (DESIGN.md §6.4): its rows render, and dragging a row's handle, with pointer
    // events rather than the drag-and-drop API, reorders it on the server.
    const made = await page.evaluate(async () => {
      const found = await (await fetch("/api/v1/search?q=Test%20Pattern&limit=20")).json();
      const ids = found.filter((i) => i.kind === "movie").map((i) => i.id).slice(0, 2);
      const res = await fetch("/api/v1/playlists", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: `c85-${Date.now()}` }) });
      if (res.status !== 201) return { error: `create ${res.status}` };
      const { id } = await res.json();
      const add = await fetch(`/api/v1/playlists/${id}/items`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ itemIds: ids }) });
      return add.status === 200 && ids.length === 2 ? { id, ids } : { error: `add ${add.status} of ${ids.length}` };
    });
    check("playlist made", !made.error, made.error);
    if (!made.error) {
      await page.goto(`${BASE}/playlist/${made.id}`, { waitUntil: "load" });
      await page.waitForSelector("main li[aria-posinset='2'] [title^='Drag to move']", { timeout: 10000 }).catch(() => {});
      const handle = await page.$("main li[aria-posinset='2'] [title^='Drag to move']");
      const top = await page.$("main li[aria-posinset='1']");
      check("playlist rows render", Boolean(handle && top));
      if (handle && top) {
        const from = await handle.boundingBox();
        const to = await top.boundingBox();
        const x = from.x + from.width / 2;
        await page.mouse.move(x, from.y + from.height / 2);
        await page.mouse.down();
        for (let step = 1; step <= 10; step += 1) await page.mouse.move(x, from.y + from.height / 2 + ((to.y + 4 - from.y) * step) / 10);
        await page.mouse.up();
        const moved = await page
          .waitForFunction(
            async (id, first) => (await (await fetch(`/api/v1/playlists/${id}`)).json()).entries[0].item.id === first,
            { timeout: 5000, polling: 200 },
            made.id,
            made.ids[1],
          )
          .then(() => true)
          .catch(() => false);
        check("dragging reorders a playlist", moved);
        await page.screenshot({ path: `${SHOTS}/c85-tv-playlist.png` });
      }
    }

    // The player (DESIGN.md §8), opened from the title's page so its Back has a page to go to.
    const movie = await page.evaluate(async () => {
      const found = await (await fetch("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json();
      return found.find((i) => i.title === "Test Pattern One").id;
    });
    await page.goto(`${BASE}/item/${movie}`, { waitUntil: "load" });
    await page.waitForSelector(`main a[href^='/play/${movie}']`, { timeout: WAIT_MS });
    await page.setRequestInterception(true);
    page.on("request", fakeStream);
    const sessionStart = page.waitForResponse((res) => res.request().method() === "POST" && res.url().endsWith(`/items/${movie}/playback`), { timeout: WAIT_MS }).catch(() => null);
    const segment = page.waitForRequest((req) => /\/c85-\d+p\/(init\.mp4|\d+\.m4s)$/.test(req.url()), { timeout: WAIT_MS }).then(
      () => true,
      () => false,
    );
    await page.focus(`main a[href^='/play/${movie}']`);
    await page.keyboard.press("Enter");
    const started = await sessionStart;
    if (!started || started.status() !== 200) throw new Error(`waited for the player to start a playback session: ${started ? `HTTP ${started.status()}` : "it never asked for one"}`);
    const { sessionId } = await started.json();
    await checkReaches(
      "player shows the title, the seek bar and Back",
      "Test Pattern One as the heading, a Seek slider and a Back button, all on screen",
      () =>
        ["h1", "[role=slider][aria-label='Seek']", "button[aria-label='Back']"].every((selector) => {
          const el = document.querySelector(selector);
          const box = el && el.getBoundingClientRect();
          return box && box.width > 0 && box.height > 0 && box.top >= 0 && box.bottom <= innerHeight;
        }) && document.querySelector("h1").textContent === "Test Pattern One",
      () => document.body.innerText,
    );
    check("hls.js asks for the first segment", await segment, `waited ${WAIT_MS} ms for a request for a segment of the made-up stream`);
    await checkReaches(
      "the stream is attached to the video",
      "a Media Source (blob:) as the video's source, and no error on the screen",
      () => document.querySelector("video").src.startsWith("blob:") && !document.querySelector("[role=alert]"),
      () => ({ src: document.querySelector("video") && document.querySelector("video").src, alert: [...document.querySelectorAll("[role=alert]")].map((el) => el.textContent) }),
    );
    await checkReaches(
      "the server lists the playback",
      `${sessionId} in the server's list of playbacks`,
      async (id) => (await (await fetch("/api/v1/playback")).json()).some((playback) => playback.id === id),
      async () => (await fetch("/api/v1/playback")).text(),
      sessionId,
    );
    await page.focus("button[aria-label='Quality']");
    await page.keyboard.press("Enter");
    await checkReaches(
      "the quality menu lists the renditions",
      "720p and 360p in the open menu",
      () => ["720p", "360p"].every((name) => [...document.querySelectorAll("[role=menuitemradio]")].some((el) => el.textContent.startsWith(name))),
      () => [...document.querySelectorAll("[role=menuitemradio]")].map((el) => el.textContent),
    );
    await page.screenshot({ path: `${SHOTS}/c85-tv-player.png` });
    await page.keyboard.press("Escape");
    await checkReaches("Esc closes the quality menu", "no open menu", () => !document.querySelector("[role=menu]"), () => document.querySelector("[role=menu]").textContent);
    // Leaving through the app ends the session, which holds one of the server's streams until then.
    await page.click("button[aria-label='Back']");
    await checkReaches("Back leaves the player", "the title's page", (id) => location.pathname === `/item/${id}`, () => location.pathname, movie);
    await checkReaches(
      "leaving the player ends its session",
      `the server's list of playbacks without ${sessionId}`,
      async (id) => {
        const res = await fetch("/api/v1/playback");
        return res.status === 200 && !(await res.json()).some((playback) => playback.id === id);
      },
      async () => (await fetch("/api/v1/playback")).text(),
      sessionId,
    );
    page.off("request", fakeStream);
    await page.setRequestInterception(false);

    // Admin: settings are generated from the schema (the old /admin/settings URL redirects).
    await page.goto(`${BASE}/admin/settings`, { waitUntil: "load" });
    await page.waitForFunction(() => location.pathname === "/admin/general", { timeout: 10000 }).catch(() => {});
    check("old settings URL redirects", page.url().endsWith("/admin/general"), page.url());
    await page.goto(`${BASE}/admin/transcoding`, { waitUntil: "load" });
    await page.waitForSelector("form input", { timeout: 10000 }).catch(() => {});
    // Common options only: the rest wait in the collapsed Advanced section.
    const fields = await page.$$eval("form input, form button[role=combobox], form button[role=switch]", (e) => e.length);
    check("admin settings form renders", fields >= 3, String(fields));
    await page.evaluate(() => [...document.querySelectorAll("form button")].find((b) => b.textContent.trim() === "Advanced").click());
    await checkReaches(
      "Advanced opens",
      `more than the ${fields} common fields in the form`,
      (common) => document.querySelectorAll("form input, form button[role=combobox], form button[role=switch]").length > common,
      () => document.querySelectorAll("form input, form button[role=combobox], form button[role=switch]").length,
      fields,
    );
    // An edit shows the sticky save bar; Discard puts it away.
    await page.focus("form input[type=number]");
    await page.keyboard.type("7");
    await page.waitForSelector("[aria-label='Unsaved changes']", { timeout: 3000 }).catch(() => {});
    check("save bar on edit", Boolean(await page.$("[aria-label='Unsaved changes']")));
    await page.evaluate(() => [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Discard").click());
    await checkReaches(
      "discard clears the bar",
      "the save bar to go away",
      () => !document.querySelector("[aria-label='Unsaved changes']"),
      () => document.querySelector("[aria-label='Unsaved changes']").textContent,
    );
    await page.screenshot({ path: `${SHOTS}/c85-tv-admin-transcoding.png` });
    // Live log (virtualized) and the settings sub-nav.
    await page.goto(`${BASE}/admin/logs`, { waitUntil: "load" });
    await page.waitForSelector("[aria-label='Server log'] button", { timeout: 10000 }).catch(() => {});
    check("log lines render", Boolean(await page.$("[aria-label='Server log'] button")));
    // The page list waits for the settings, which can arrive after the log's lines.
    await checkReaches(
      "server sub-nav",
      "Logs and About in the Server area's page list",
      () => ["Logs", "About"].every((name) => [...document.querySelectorAll("aside nav a")].some((a) => a.textContent.trim() === name)),
      () => [...document.querySelectorAll("aside nav a")].map((a) => a.textContent.trim()),
    );

    // A plugin page (docs/plugins.md, Pages) with the server's answers replaced: srcdoc, the
    // sandbox, the policy in a meta element and the postMessage bridge, on the oldest engine.
    const fakePluginPage = (req) => {
      const path = new URL(req.url()).pathname;
      if (path === "/api/v1/ui/extensions")
        return req.respond({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ plugins: [{ id: "c85", name: "C85", slots: [], pages: [{ id: "main", title: "C85 page", route: "/page" }], scripts: [], imageHosts: [] }] }),
        });
      if (path === "/api/v1/plugins/c85/http/page")
        return req.respond({ status: 200, contentType: "text/html", body: "<p id=mode></p><script>document.getElementById('mode').textContent = document.compatMode</script>" });
      if (path === "/api/v1/plugins/c85/http/echo") return req.respond({ status: 200, contentType: "application/json", body: '{"echo":true}' });
      return req.continue();
    };
    await page.setRequestInterception(true);
    page.on("request", fakePluginPage);
    await page.goto(`${BASE}/plugin/c85/main`, { waitUntil: "load" });
    await page.waitForSelector("iframe[title='C85 page']", { timeout: 10000 }).catch(() => {});
    const pluginFrame = page.frames().find((f) => f !== page.mainFrame());
    const framed = pluginFrame
      ? await pluginFrame
          .waitForFunction(() => window.truckbed && document.getElementById("mode") && document.getElementById("mode").textContent, { timeout: 10000 })
          .then(() =>
            pluginFrame.evaluate(async () => {
              await window.truckbed.ready;
              const echo = await (await window.truckbed.fetch("/echo")).json();
              return {
                mode: document.getElementById("mode").textContent,
                policy: Boolean(document.querySelector("meta[http-equiv='Content-Security-Policy']")),
                bg: getComputedStyle(document.documentElement).getPropertyValue("--bg").trim(),
                echo: echo.echo,
              };
            }),
          )
          .catch((e) => ({ error: String(e && e.message) }))
      : { error: "no frame" };
    const sandbox = await page.$eval("iframe[title='C85 page']", (f) => f.getAttribute("sandbox")).catch(() => null);
    check(
      "plugin page renders in its frame",
      framed.mode === "CSS1Compat" && framed.policy && Boolean(framed.bg) && framed.echo === true && sandbox === "allow-scripts allow-forms",
      JSON.stringify({ framed, sandbox }),
    );
    await page.screenshot({ path: `${SHOTS}/c85-tv-plugin-page.png` });
    page.off("request", fakePluginPage);
    await page.setRequestInterception(false);

    // 10-foot mode (DESIGN.md §12.4) on the engine of 2022 Samsung TVs: a remote's arrows,
    // OK and Back. `?tv=1` forces it (and is remembered); `?tv=auto` puts detection back.
    await page.goto(`${BASE}/?tv=1`, { waitUntil: "load" });
    // Every row is in before the first key: one that arrives later moves the ones under it.
    await checkReaches(
      "10-foot home loads its rows",
      "a Recently added row, and nothing still loading",
      () => [...document.querySelectorAll("h2")].some((h) => /Recently added/.test(h.textContent)) && !document.querySelector("[data-busy], [data-skeleton]"),
      () => ({ headings: [...document.querySelectorAll("h2")].map((h) => h.textContent), loading: document.querySelectorAll("[data-busy], [data-skeleton]").length }),
    );
    await checkReaches(
      "10-foot mode on",
      "data-tv on <html> and a 24px root font size",
      () => document.documentElement.hasAttribute("data-tv") && getComputedStyle(document.documentElement).fontSize === "24px",
      () => ({ tv: document.documentElement.hasAttribute("data-tv"), fontSize: getComputedStyle(document.documentElement).fontSize }),
    );
    const active = () =>
      page.evaluate(() => {
        const el = document.activeElement;
        return { href: el && el.getAttribute("href"), body: el === document.body || !el, inMain: Boolean(el && el.closest("main")) };
      });
    await page.keyboard.press("ArrowDown");
    const first = await active();
    check("arrow enters the first row", first.inMain && /^\/(item|play)\//.test(first.href || ""), JSON.stringify(first));
    await page.keyboard.press("ArrowRight");
    const second = await active();
    check("arrow moves along the row", Boolean(second.href) && second.href !== first.href, JSON.stringify(second));
    for (let i = 0; i < 6 && !/^\/item\//.test((await active()).href || ""); i++) await page.keyboard.press("ArrowDown");
    const card = await active();
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => location.pathname.startsWith("/item/"), { timeout: 10000 });
    await page.waitForSelector("main [data-nav-entry]", { timeout: 10000 });
    await checkReaches(
      "focus not on body after opening",
      "focus on an element of the page",
      () => document.activeElement && document.activeElement !== document.body,
      () => document.activeElement && document.activeElement.tagName,
    );
    await page.screenshot({ path: `${SHOTS}/c85-tv10ft-item.png` });
    // Tizen's Back key (10009), as the TV sends it.
    const cdp = await page.target().createCDPSession();
    for (const type of ["rawKeyDown", "keyUp"])
      await cdp.send("Input.dispatchKeyEvent", { type, key: "XF86Back", windowsVirtualKeyCode: 10009, nativeVirtualKeyCode: 10009 });
    await page.waitForFunction(() => location.pathname === "/", { timeout: 10000 }).catch(() => {});
    check("remote Back returns home", new URL(page.url()).pathname === "/", page.url());
    await page.waitForFunction((href) => document.activeElement && document.activeElement.getAttribute("href") === href, { timeout: 3000 }, card.href).catch(() => {});
    const back = await active();
    check("focus back on the card", back.href === card.href, `${JSON.stringify(back)} vs ${card.href}`);
    await page.screenshot({ path: `${SHOTS}/c85-tv10ft-home.png` });
    await page.goto(`${BASE}/?tv=auto`, { waitUntil: "load" });

    // Phone layout: bottom tab bar instead of the sidebar.
    await page.setViewport({ width: 390, height: 844, isMobile: true, hasTouch: true });
    await page.goto(`${BASE}/`, { waitUntil: "load" });
    await page.waitForSelector("nav a[href='/settings']", { timeout: 10000 }).catch(() => {});
    const tabbar = await page.$$eval("nav a", (a) => a.filter((x) => x.getBoundingClientRect().bottom > 780).length);
    check("phone tab bar", tabbar >= 4, String(tabbar));
    await page.screenshot({ path: `${SHOTS}/c85-xs-home.png` });
  } catch (e) {
    // Leave evidence: what the page showed when it failed.
    if (page) {
      await page.screenshot({ path: `${SHOTS}/c85-failure.png` }).catch(() => {});
      const text = await page.evaluate(() => document.body.innerText.slice(0, 500)).catch(() => "");
      problems.push(`at ${page.url()}: ${text.replace(/\s+/g, " ")}`);
      problems.push(`API calls:\n    ${(page.apiLog || []).slice(-15).join("\n    ")}`);
    }
    problems.push(String(e && e.message));
  } finally {
    await browser.close();
  }
  console.log(JSON.stringify(checks, null, 2));
  if (problems.length) {
    console.error(`Chromium 85 smoke FAILED:\n  ${problems.join("\n  ")}`);
    process.exit(1);
  }
}

main().catch((e) => {
  console.error("Chromium 85 smoke FAILED:", e);
  process.exit(1);
});