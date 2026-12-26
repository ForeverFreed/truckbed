import { expect, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, showControls, signIn, signInAs } from "./fixtures";
import { contrast, drawn, type Rgb } from "./look";
import { test } from "./test";

/**
 * What is drawn over the picture can be read whatever the picture is (DESIGN.md §4.1, §8). The
 * worst one is white: here the picture is painted white, and the ground behind every text and
 * mark is read off a screenshot taken with them hidden.
 */

type Found = { what: string; color: Rgb; least: number; box: { x: number; y: number; width: number; height: number } };

/** Every line of text and every mark of a button that is on, in the top bar and the controls. */
const overPicture = (page: Page): Promise<Found[]> =>
  page.evaluate(() => {
    const rgb = (color: string) => color.match(/[\d.]+/g)!.slice(0, 3).map(Number) as [number, number, number];
    const root = document.querySelector("[data-nav-manual]")!;
    const parts = [root.querySelector("h1")!.parentElement!.parentElement!, root.querySelector("[role=slider]")!.closest("[data-nav-manual] > *")!];
    const found: { what: string; color: [number, number, number]; least: number; box: { x: number; y: number; width: number; height: number } }[] = [];
    for (const part of parts) {
      const walk = document.createTreeWalker(part, NodeFilter.SHOW_TEXT);
      for (let node = walk.nextNode(); node; node = walk.nextNode()) {
        if (!node.textContent!.trim()) continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        const { x, y, width, height } = range.getBoundingClientRect();
        if (width === 0 || height === 0) continue;
        const css = getComputedStyle(node.parentElement!);
        // The label of a filled button sits on its own fill.
        if (node.parentElement!.closest("button") && getComputedStyle(node.parentElement!.closest("button")!).backgroundColor !== "rgba(0, 0, 0, 0)") continue;
        found.push({ what: `"${node.textContent!.trim()}"`, color: rgb(css.color), least: 4.5, box: { x, y, width, height } });
      }
      for (const on of Array.from(part.querySelectorAll("[aria-pressed=true]"))) {
        const bar = getComputedStyle(on, "::after");
        const box = on.getBoundingClientRect();
        const [height, bottom, left, right] = [bar.height, bar.bottom, bar.left, bar.right].map((v) => Number.parseFloat(v) || 0) as [number, number, number, number];
        found.push({
          what: `the bar of ${on.getAttribute("aria-label")}`,
          color: rgb(bar.backgroundColor),
          least: 3,
          box: { x: box.x + left, y: box.bottom - bottom - height, width: box.width - left - right, height },
        });
      }
    }
    return found;
  });

/** The picture, white; `hide` takes the text and the marks off it, so what is left is the ground. */
async function whitePicture(page: Page, hide: boolean) {
  await page.evaluate((hidden) => {
    const root = document.querySelector<HTMLElement>("[data-nav-manual]")!;
    for (const el of [root, ...Array.from(root.querySelectorAll<HTMLElement>("video"))]) el.style.setProperty("background", "white", "important");
    for (const el of Array.from(root.querySelectorAll<HTMLElement>("button, h1, h1 ~ span, [role=slider], span"))) el.style.visibility = hidden ? "hidden" : "";
  }, hide);
  await drawn(page);
}

/** The color in each of `boxes` that is hardest to tell from the color drawn there. */
async function grounds(page: Page, found: Found[]): Promise<Rgb[]> {
  const shot = await page.screenshot({ scale: "css" });
  const reader = await page.context().newPage();
  try {
    return await reader.evaluate(
      async ({ png, areas }) => {
        const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
        const canvas = new OffscreenCanvas(image.width, image.height);
        const context = canvas.getContext("2d")!;
        context.drawImage(image, 0, 0);
        const channel = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
        const light = (r: number, g: number, b: number) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
        return areas.map(({ color, box }) => {
          const own = light(...(color as [number, number, number]));
          const { data } = context.getImageData(Math.floor(box.x), Math.floor(box.y), Math.max(1, Math.ceil(box.width)), Math.max(1, Math.ceil(box.height)));
          let nearest: [number, number, number] = [data[0]!, data[1]!, data[2]!];
          for (let i = 0; i < data.length; i += 4) {
            const [r, g, b] = [data[i]!, data[i + 1]!, data[i + 2]!];
            if (Math.abs(light(r, g, b) - own) < Math.abs(light(...nearest) - own)) nearest = [r, g, b];
          }
          return nearest;
        });
      },
      { png: shot.toString("base64"), areas: found },
    );
  } finally {
    await reader.close();
  }
}

test("text and marks over a white picture can be read", async ({ page }, info) => {
  await signIn(page);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20Show&limit=20")).json()) as { id: number; title: string; kind: string }[];
  const series = found.find((i) => i.kind === "series");
  expect(series, "sample series (dev/scripts/gen-media.sh)").toBeTruthy();
  await signInAs(page, `look-video-${info.project.name}-${info.repeatEachIndex}`);
  const children = async (id: number) => (await (await page.request.get(`/api/v1/items/${id}/children`)).json()) as { id: number }[];
  const episode = (await children((await children(series!.id))[0]!.id))[0]!.id;
  await installDirectShell(page);
  // An episode with one after it: the controls have the time and Next episode.
  await openPlayer(page, episode, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(page.getByRole("button", { name: "Next episode" })).toBeVisible();
  const details = page.getByRole("button", { name: "Playback information" });
  await details.click();
  await page.mouse.move(info.project.name === "xs" ? 195 : 700, 400);
  await whitePicture(page, false);
  const drawnThere = await overPicture(page);
  const names = drawnThere.map((f) => f.what).join(", ");
  for (const text of [/^"\/"/, /^"1:00"/, /Next episode/, /Test Pattern Show/, /the bar of Playback information/]) expect(names.split(", ").some((n) => text.test(n)), `${text} among ${names}`).toBe(true);

  await whitePicture(page, true);
  const { width, height } = page.viewportSize()!;
  const middle = { what: "the picture", color: [0, 0, 0] as const, least: 0, box: { x: width * 0.1, y: height * 0.55, width: 1, height: 1 } };
  const [picture, ...behind] = await grounds(page, [middle, ...drawnThere]);
  expect(picture, "the picture itself is white").toEqual([255, 255, 255]);
  const measured = drawnThere.map((f, i) => ({ what: f.what, ratio: Math.round(contrast(f.color, behind[i]!) * 100) / 100, least: f.least, ground: behind[i]!.join(" ") }));
  await info.attach("measured", { body: JSON.stringify(measured, null, 2), contentType: "application/json" });
  expect(
    measured.filter((m) => m.ratio < m.least).map((m) => `${m.what} on rgb(${m.ground}) is ${m.ratio}:1, needs ${m.least}:1`),
    "over a white picture",
  ).toEqual([]);
  await whitePicture(page, false);
  await leavePlayer(page);
});
