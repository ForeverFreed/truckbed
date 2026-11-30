// Chromium 85 smoke test: load the built spike, exercise router/query/i18n/Radix, report errors.
const puppeteer = require("puppeteer-core");
const http = require("http");
const fs = require("fs");
const path = require("path");

const dist = path.join(__dirname, "dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".woff2": "font/woff2" };
const server = http.createServer((req, res) => {
  let p = path.join(dist, decodeURIComponent(req.url.split("?")[0]));
  if (!fs.existsSync(p) || fs.statSync(p).isDirectory()) p = path.join(dist, "index.html");
  res.writeHead(200, { "content-type": types[path.extname(p)] || "application/octet-stream" });
  fs.createReadStream(p).pipe(res);
});

(async () => {
  await new Promise((r) => server.listen(4173, r));
  const browser = await puppeteer.launch({
    executablePath: "/state/chromium85/chrome-linux/chrome",
    args: ["--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage"],
  });
  const out = {};
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1280, height: 720 });
    page.on("console", (m) => m.type() === "error" && (out.console = (out.console || []).concat(m.text())));
    out.ua = await browser.version();
    await page.goto("http://127.0.0.1:4173/", { waitUntil: "networkidle0" });
    const text = (sel) => page.$eval(sel, (e) => e.textContent).catch(() => null);
    out.i18n = await text("#i18n");
    out.query = await text("#query");
    await page.click("#setsort");
    out.sortParam = (await text("#sort")) + " url=" + page.url();
    await page.click("#menu");
    await page.waitForSelector("#menu-content", { timeout: 3000 }).catch(() => {});
    out.menuOpen = Boolean(await page.$("#menu-content"));
    await page.keyboard.press("ArrowDown");
    out.menuFocus = await page.evaluate(() => document.activeElement && document.activeElement.textContent);
    await page.keyboard.press("Enter");
    await page.waitForSelector("#dialog", { timeout: 3000 }).catch(() => {});
    out.dialogOpen = Boolean(await page.$("#dialog"));
    await page.screenshot({ path: "/state/d0-chromium85-dialog.png" });
    await page.keyboard.press("Escape");
    await new Promise((r) => setTimeout(r, 300));
    out.dialogClosedByEsc = !(await page.$("#dialog"));
    await page.focus("#thumb");
    await page.keyboard.press("ArrowRight");
    out.sliderKey = await text("#vol");
    await page.focus("#tt");
    await new Promise((r) => setTimeout(r, 200));
    out.tooltipOnFocus = await page.evaluate(() => [...document.querySelectorAll("[role=tooltip]")].map((e) => e.textContent).join("|"));
    await page.click("#link");
    out.route = await text("#about");
    await page.goBack();
    out.backRestores = await text("#sort");
    out.fontLoaded = await page.evaluate(() => document.fonts.check('16px "Atkinson Hyperlegible Next"'));
    out.paddingInline = await page.evaluate(() => getComputedStyle(document.querySelector("h1").parentElement).paddingLeft);
    out.errors = await page.evaluate(() => window.__errors);
  } finally {
    await browser.close();
    server.close();
  }
  console.log(JSON.stringify(out, null, 2));
})().catch((e) => { console.error("SMOKE FAILED", e); process.exit(1); });
