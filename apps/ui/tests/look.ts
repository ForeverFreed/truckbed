import { expect, type Locator, type Page } from "@playwright/test";

/**
 * What the look specs share: showing a page in each of the themes without saving one, and
 * measuring what is drawn there (DESIGN.md §4.1, §13): the color of an edge, a mark or a text
 * against what it sits on.
 */

const LOOKS = [
  { id: "dark", name: "TruckBed Dark", scheme: "dark" },
  { id: "light", name: "Light", scheme: "light" },
  { id: "midnight", name: "Midnight", scheme: "dark" },
  { id: "aurora", name: "Aurora", scheme: "dark" },
] as const;

/** The least contrast WCAG asks for: of a control's edge or a mark (1.4.11), and of text (1.4.3). */
export const MARK = 3;
export const TEXT = 4.5;

/**
 * Call before the page loads. The server's answer about the theme is made up in the browser, so
 * other tests' pages keep theirs; the function returned puts the page in each theme in turn, the
 * way `lib/theme.ts` does, and runs `check` in it.
 */
export async function themed(page: Page) {
  let worn: (typeof LOOKS)[number] = LOOKS[0];
  await page.route("**/api/v1/appearance", (route) =>
    route.fulfill({
      json: {
        choice: { matchDevice: false, theme: worn.id, darkTheme: "dark", lightTheme: "light" },
        source: "server",
        themes: LOOKS.map((look) => ({ ...look, builtin: true, animated: look.id === "aurora" })),
      },
    }),
  );
  return async (check: (theme: string) => Promise<void>) => {
    for (const look of LOOKS) {
      worn = look;
      await page.evaluate(({ id, scheme }) => {
        document.documentElement.setAttribute("data-theme", id);
        document.documentElement.setAttribute("data-scheme", scheme);
      }, look);
      await drawn(page);
      await check(look.name);
    }
  };
}

/** Every color that was fading to another has got there. */
export const drawn = (page: Page) =>
  page.evaluate(async () => {
    // Reading a style starts the transitions a change just set off.
    void getComputedStyle(document.body).color;
    await new Promise((resolve) => requestAnimationFrame(resolve));
    await Promise.all(document.getAnimations().flatMap((a) => (a instanceof CSSTransition ? [a.finished.catch(() => undefined)] : [])));
  });

export type Rgb = readonly [number, number, number];

export type Paint = {
  /** Text or icon color. */
  color: Rgb;
  /** What the element is filled with; the ground's color when it has no fill. */
  fill: Rgb;
  filled: boolean;
  /** What is behind the element: the nearest fills of what it sits in. */
  ground: Rgb;
  /** The borders, top, right, bottom, left: drawn ones only have a width above 0 and aren't transparent. */
  edges: { width: number; color: Rgb; drawn: boolean }[];
  outline: { width: number; color: Rgb; drawn: boolean };
  shadow: string;
  /** Whether it is drawn at all (a pseudo-element without content isn't). */
  exists: boolean;
  width: number;
  height: number;
};

/** What `what`, or a pseudo-element of it, is painted with. */
export async function paint(what: Locator, pseudo?: "::before" | "::after"): Promise<Paint> {
  // An element that is replaced while it is read (a button, when its tooltip's code arrives) has no style.
  let at: Paint | null = null;
  await expect.poll(async () => (at = await read(what, pseudo)) !== null, "the element is on the page").toBe(true);
  return at!;
}

const read = (what: Locator, pseudo?: "::before" | "::after"): Promise<Paint | null> =>
  what.evaluate((el, part) => {
    if (!el.isConnected) return null;
    type Channels = [number, number, number, number];
    const channels = (color: string): Channels => {
      const n = (color.match(/[\d.]+/g) ?? []).map(Number);
      return [n[0] ?? 0, n[1] ?? 0, n[2] ?? 0, n[3] ?? 1];
    };
    const over = ([r, g, b, a]: Channels, on: Rgb): Rgb => [r * a + on[0] * (1 - a), g * a + on[1] * (1 - a), b * a + on[2] * (1 - a)];
    type Rgb = [number, number, number];
    const own = getComputedStyle(el, part);
    let ground: Rgb = [255, 255, 255];
    const behind: Element[] = [];
    for (let e: Element | null = part ? el : el.parentElement; e; e = e.parentElement) behind.unshift(e);
    for (const e of behind) ground = over(channels(getComputedStyle(e).backgroundColor), ground);
    const background = channels(own.backgroundColor);
    const fill = over(background, ground);
    const line = (width: string, style: string, color: string) => {
      const c = channels(color);
      return { width: parseFloat(width), color: over(c, ground), drawn: style !== "none" && parseFloat(width) > 0 && c[3] > 0 };
    };
    const box = part ? { width: parseFloat(own.width) || 0, height: parseFloat(own.height) || 0 } : el.getBoundingClientRect();
    return {
      color: over(channels(own.color), fill),
      fill,
      filled: background[3] > 0,
      ground,
      edges: [
        line(own.borderTopWidth, own.borderTopStyle, own.borderTopColor),
        line(own.borderRightWidth, own.borderRightStyle, own.borderRightColor),
        line(own.borderBottomWidth, own.borderBottomStyle, own.borderBottomColor),
        line(own.borderLeftWidth, own.borderLeftStyle, own.borderLeftColor),
      ],
      outline: line(own.outlineWidth, own.outlineStyle, own.outlineColor),
      shadow: own.boxShadow,
      exists: !part || (own.content !== "none" && own.content !== "normal" && own.display !== "none"),
      width: box.width,
      height: box.height,
    };
  }, pseudo);

/** The WCAG 2 contrast ratio of two colors, 1 to 21. */
export function contrast(a: Rgb, b: Rgb): number {
  const channel = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
  const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
  const [lighter, darker] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (lighter + 0.05) / (darker + 0.05);
}

/** `a` is told from `b` at `least`:1 or more. */
export function expectContrast(a: Rgb, b: Rgb, least: number, what: string) {
  const ratio = contrast(a, b);
  const hex = (color: Rgb) => `#${color.map((c) => Math.round(c).toString(16).padStart(2, "0")).join("")}`;
  expect(ratio, `${what}: ${hex(a)} on ${hex(b)} is ${ratio.toFixed(2)}:1, needs ${least}:1`).toBeGreaterThanOrEqual(least);
}

/** The value a color token has on the page, as `paint` gives colors. */
export const token = (page: Page, name: string): Promise<Rgb> =>
  page.evaluate((variable) => {
    const probe = document.createElement("i");
    probe.style.cssText = `forced-color-adjust: none; color: var(${variable})`;
    document.body.append(probe);
    const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g)!.map(Number);
    probe.remove();
    return [r!, g!, b!] as [number, number, number];
  }, name);
