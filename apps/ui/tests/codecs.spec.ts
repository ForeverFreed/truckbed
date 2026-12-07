import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type Route } from "@playwright/test";
import { WCAG_TAGS } from "./axe";

/**
 * The codec switches on Server → Transcoding (DESIGN.md §11): one switch per codec for
 * decoding and for encoding on the graphics card, editing `transcoding.hardware_decode_off` and
 * `hardware_encode_off` through the page's save flow. The e2e server has no graphics card, so
 * the tests with one answer `GET /system/transcoding` themselves. Saving a transcoding setting
 * would mark the shared server "restart required" for every other spec, so the save here is
 * answered in the test too; the API tests cover the real one.
 */

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.status(), "admin sign-in").toBe(200);
}

const saveBar = (page: Page) => page.getByRole("region", { name: "Unsaved changes" });
const decodeGroup = (page: Page) => page.getByRole("group", { name: "Decode on the graphics card" });
const encodeGroup = (page: Page) => page.getByRole("group", { name: "Encode on the graphics card" });
/** Screenshots for review, with the other screens' (`ui.spec.ts`). */
const SHOTS = "/state/screens/e2e";
const LABELS = ["H.264", "HEVC", "AV1", "VP9", "VP8", "MPEG-2", "MPEG-4", "VC-1"];
const CODECS = ["h264", "hevc", "av1", "vp9", "vp8", "mpeg2video", "mpeg4", "vc1"];

async function axe(page: Page) {
  const result = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = result.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, "axe").toEqual([]);
}

test("without a graphics card every codec switch is off and says why", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/transcoding");
  const decode = decodeGroup(page);
  await expect(decode).toBeVisible();
  await expect(decode).toHaveAccessibleDescription(/decoded by the processor/);
  for (const name of LABELS) {
    const sw = decode.getByRole("switch", { name, exact: true });
    await expect(sw, name).toBeDisabled();
    await expect(sw, name).not.toBeChecked();
    await expect(sw, name).toHaveAccessibleDescription("No graphics card is in use.");
  }
  const h264 = encodeGroup(page).getByRole("switch", { name: "H.264", exact: true });
  await expect(encodeGroup(page).getByRole("switch")).toHaveCount(1);
  await expect(h264).toBeDisabled();
  await expect(h264).toHaveAccessibleDescription("No graphics card is in use.");
  await expect(page.locator("#setting-transcoding\\.hardware_decode_off")).toContainText("Default: every codec on");
  await axe(page);
});

/** A card that decodes H.264 and 10-bit HEVC and nothing else, and encodes H.264. */
function withCard(off: { decode?: string[]; encode?: string[] } = {}) {
  const decodes: Record<string, number> = { h264: 8, hevc: 10 };
  return {
    encoder: "vaapi",
    device: "/dev/dri/renderD128",
    gpu: { driver: "Test driver", decode: [{ codec: "h264", bitDepth: 8 }, { codec: "hevc", bitDepth: 10 }], encode: ["h264"], tonemap: false },
    renderNodes: ["/dev/dri/renderD128"],
    problem: null,
    decodeCodecs: CODECS.map((codec) => ({
      codec,
      bitDepth: decodes[codec] ?? null,
      off: off.decode?.includes(codec) ?? false,
      unavailable: codec in decodes ? null : "unsupported",
    })),
    encodeCodecs: [{ codec: "h264", bitDepth: null, off: off.encode?.includes("h264") ?? false, unavailable: null }],
  };
}

/**
 * Answers the settings as the server has them, but with `hardware_decode_off` set to `saved`,
 * and answers a save of the transcoding section without sending it. Returns the saved bodies.
 */
async function fakeTranscodingSettings(page: Page, saved: string[]) {
  const puts: Record<string, unknown>[] = [];
  let view: { values: Record<string, Record<string, unknown>>; restartRequired: boolean } | null = null;
  await page.route("**/api/v1/settings", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    const res = await route.fetch();
    expect(res.status(), "GET /settings").toBe(200);
    const real = (await res.json()) as NonNullable<typeof view>;
    view ??= { ...real, values: { ...real.values, transcoding: { ...real.values.transcoding, hardware_decode_off: saved } } };
    await route.fulfill({ json: view });
  });
  await page.route("**/api/v1/settings/transcoding", async (route: Route) => {
    if (route.request().method() !== "PUT") return route.fallback();
    const body = route.request().postDataJSON() as Record<string, unknown>;
    puts.push(body);
    expect(view, "the page read the settings first").not.toBeNull();
    view = { ...view!, restartRequired: true, values: { ...view!.values, transcoding: { ...view!.values.transcoding, ...body } } };
    await route.fulfill({ json: view });
  });
  return puts;
}

test("with a graphics card the switches edit the settings through the save bar", async ({ page }, info) => {
  await signIn(page);
  await page.route("**/api/v1/system/transcoding", (route) => route.fulfill({ json: withCard({ decode: ["vc1"] }) }));
  // `vc1` is off on another machine's card: this one can't decode it, and saving keeps it.
  const puts = await fakeTranscodingSettings(page, ["vc1"]);
  await page.goto("/admin/transcoding");
  const decode = decodeGroup(page);
  const hevc = decode.getByRole("switch", { name: "HEVC", exact: true });
  await expect(hevc).toBeEnabled();
  await expect(hevc).toBeChecked();
  await expect(hevc).toHaveAccessibleDescription("Up to 10-bit");
  const vc1 = decode.getByRole("switch", { name: "VC-1", exact: true });
  await expect(vc1).toBeDisabled();
  await expect(vc1).toHaveAccessibleDescription("This graphics card can't decode it.");
  await axe(page);
  await page.screenshot({ path: `${SHOTS}/codec-switches-${info.project.name}.png`, fullPage: true });

  // Off and on again: back to what's saved, nothing to save.
  await hevc.click();
  await expect(hevc).not.toBeChecked();
  await expect(saveBar(page)).toContainText("1 unsaved change");
  await expect(saveBar(page)).toContainText("Some of these apply after a restart.");
  await hevc.click();
  await expect(saveBar(page)).toHaveCount(0);

  // Encoding off: the processor decodes everything, and the decode group says so.
  const encodeH264 = encodeGroup(page).getByRole("switch", { name: "H.264", exact: true });
  await encodeH264.click();
  await expect(encodeH264).not.toBeChecked();
  await expect(decode).toContainText("While encoding on the graphics card is off, the processor decodes every codec.");
  await encodeH264.click();
  await expect(decode).not.toContainText("While encoding on the graphics card is off");
  await expect(saveBar(page)).toHaveCount(0);

  // Saved: the codec this card doesn't list stays off.
  await hevc.click();
  await saveBar(page).getByRole("button", { name: "Save changes" }).click();
  await expect(saveBar(page)).toHaveCount(0);
  expect(puts).toEqual([{ hardware_decode_off: ["vc1", "hevc"] }]);
  await expect(hevc).not.toBeChecked();

  // Reset to default turns every codec back on.
  await page.locator("#setting-transcoding\\.hardware_decode_off").getByRole("button", { name: /Reset to default/ }).click();
  await expect(hevc).toBeChecked();
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
  await expect(hevc).not.toBeChecked();
});

test("settings search opens the codec switches", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/system/transcoding", (route) => route.fulfill({ json: withCard() }));
  // Phones search from the area's page list; wider screens from the sub-nav.
  await page.goto(page.viewportSize()!.width < 900 ? "/admin" : "/admin/general");
  await page.getByRole("searchbox", { name: "Search Server" }).fill("decode on the graphics");
  await page.getByRole("link", { name: /Decode on the graphics card/ }).click();
  await expect(page).toHaveURL(/\/admin\/transcoding\?field=transcoding\.hardware_decode_off/);
  // The first switch that can be turned is focused.
  await expect(decodeGroup(page).getByRole("switch", { name: "H.264", exact: true })).toBeFocused();
});
