import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type Route } from "@playwright/test";
import type { components } from "@truckbed/api-client";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Server → Metrics (DESIGN.md §11): one graph per measurement, a range switch in the URL, graphs
 * that read out as text and step through their points from the keyboard, and the reasons a graph
 * is missing. Most tests answer `GET /system/metrics` themselves, so the graphs don't depend on the
 * machine the tests run on; one reads the real endpoint of the e2e server. The metrics settings
 * aren't saved here (they need a restart, and every spec shares the server): the API tests cover
 * saving them.
 */

type Report = components["schemas"]["MetricsReport"];
type Point = components["schemas"]["MetricPoint"];

/** Screenshots for review, with the other screens' (`ui.spec.ts`). */
const SHOTS = "/state/screens/e2e";
const GB = 1024 ** 3;
const isPhone = (page: Page) => page.viewportSize()!.width < 900;

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.status(), "admin sign-in").toBe(200);
}

async function axe(page: Page, what: string) {
  const result = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = result.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, `${what}: axe`).toEqual([]);
}

/**
 * An hour of 10-second points: the processor climbs from 0 to 99 % and ends at 50 %, the
 * memory holds 2 GB of an 8 GB container limit, and two minutes in the middle are missing.
 */
function report(overrides: Partial<Report> = {}): Report {
  const to = Date.now();
  const from = to - 3600_000;
  const start = Math.ceil(from / 10_000) * 10_000;
  const points: Point[] = [];
  for (let i = 0; i < 360; i++) {
    if (i >= 170 && i < 182) continue;
    const last = i === 359;
    points.push({
      at: start + i * 10_000,
      cpu: last ? 50 : i % 100,
      memoryUsed: 2 * GB,
      memoryTotal: 8 * GB,
      gpuBusy: last ? 30 : 10,
      gpuMemoryUsed: GB,
      gpuMemoryTotal: 16 * GB,
      received: 1000,
      sent: last ? 2_500_000 : 125_000,
    });
  }
  return {
    range: "hour",
    from,
    to,
    stepSeconds: 10,
    enabled: true,
    sampleSeconds: 10,
    retentionDays: 30,
    sources: { cpu: true, memory: true, memoryLimit: true, gpu: { vendor: "amd", name: null, memory: true }, gpuUnavailable: null },
    points,
    ...overrides,
  };
}

/** Answers the metrics endpoint with `body` and returns the ranges asked for. */
async function answer(page: Page, body: (range: string) => Report): Promise<string[]> {
  const asked: string[] = [];
  await page.route("**/api/v1/system/metrics*", (route: Route) => {
    const range = new URL(route.request().url()).searchParams.get("range") ?? "hour";
    asked.push(range);
    return route.fulfill({ json: { ...body(range), range } });
  });
  return asked;
}

const graph = (page: Page, name: string) => page.getByRole("slider", { name, exact: true });

test("one graph per measurement, each with its figures as text, and the range in the URL", async ({ page }, info) => {
  await signIn(page);
  const asked = await answer(page, () => report());
  await page.goto("/admin/metrics");
  await expect(page.getByRole("heading", { name: "Metrics", level: 1 })).toBeVisible();
  if (!isPhone(page)) await expect(page.getByRole("navigation", { name: "Server pages" }).getByRole("link", { name: "Metrics" })).toBeVisible();

  for (const name of ["Processor", "Memory", "Graphics card", "Graphics card memory", "Data sent", "Data received"]) {
    await expect(graph(page, name), name).toBeVisible();
  }
  const cpu = graph(page, "Processor");
  await expect(cpu).toHaveAttribute("aria-valuetext", /^Now 50%\. Average \d+(\.\d)?% and peak 99% over the last hour\.$/);
  const cpuFigure = page.getByRole("figure").filter({ has: cpu });
  await expect(cpuFigure).toContainText("Now 50%");
  await expect(cpuFigure).toContainText(/Average \d+(\.\d)?% · Peak 99%/);
  // The memory's scale is the container's limit, and says so.
  await expect(page.getByRole("figure").filter({ has: graph(page, "Memory") })).toContainText("In use, of the 8 GB the server's container may use.");
  await expect(page.getByRole("figure").filter({ has: graph(page, "Data sent") })).toContainText("Now 20 Mbps");
  await expect(page.getByText(/no graphics card graphs/)).toHaveCount(0);

  // The line breaks where nothing was measured: two runs, so two subpaths.
  const subpaths = await cpuFigure.locator("svg path").last().getAttribute("d");
  expect(subpaths?.match(/M/g)?.length, "the gap in the middle").toBe(2);

  await settled(page);
  await axe(page, "Server → Metrics");
  await page.screenshot({ path: `${SHOTS}/pw-${info.project.name}-admin-metrics-graphs.png`, fullPage: true });

  // The range switch: the URL keeps it, and the server is asked for it.
  await page.getByRole("combobox", { name: "Time range" }).click();
  await page.getByRole("option", { name: "Last 7 days" }).click();
  await expect(page).toHaveURL(/\/admin\/metrics\?range=week$/);
  await expect.poll(() => asked.includes("week"), { message: "asked for a week" }).toBe(true);
  await expect(graph(page, "Processor")).toHaveAttribute("aria-valuetext", /over the last 7 days\.$/);
  await page.reload();
  await expect(page.getByRole("combobox", { name: "Time range" })).toHaveText("Last 7 days");
});

test("a graph steps through its points from the keyboard", async ({ page }) => {
  await signIn(page);
  await answer(page, () => report());
  await page.goto("/admin/metrics");
  const cpu = graph(page, "Processor");
  await cpu.focus();
  await expect(cpu).toBeFocused();
  await expect(cpu).toHaveAttribute("aria-valuetext", /^Now 50%/);
  const newest = Number(await cpu.getAttribute("aria-valuenow"));

  // Left: the point before the newest, read out as its time and value.
  await page.keyboard.press("ArrowLeft");
  await expect(cpu).toBeFocused();
  await expect(cpu).toHaveAttribute("aria-valuenow", String(newest - 1));
  await expect(cpu).toHaveAttribute("aria-valuetext", /^.+: 58%$/);
  const figure = page.getByRole("figure").filter({ has: cpu });
  await expect(figure).toContainText(/: 58%/);
  // Home: the oldest point; Escape: back to the summary.
  await page.keyboard.press("Home");
  await expect(cpu).toHaveAttribute("aria-valuenow", "0");
  await expect(cpu).toHaveAttribute("aria-valuetext", /^.+: 0%$/);
  await page.keyboard.press("Escape");
  await expect(cpu).toHaveAttribute("aria-valuetext", /^Now 50%/);
  await expect(figure).toContainText("Now 50%");
});

test("without a card the page says why, and nothing measured says so", async ({ page }) => {
  await signIn(page);
  let current = report({ sources: { cpu: true, memory: true, memoryLimit: false, gpu: null, gpuUnavailable: "intel" } });
  await answer(page, () => current);
  await page.goto("/admin/metrics");
  await expect(graph(page, "Processor")).toBeVisible();
  await expect(page.getByText("Intel graphics cards aren't measured yet, so there are no graphics card graphs.")).toBeVisible();
  await expect(graph(page, "Graphics card")).toHaveCount(0);
  await expect(graph(page, "Graphics card memory")).toHaveCount(0);
  await expect(page.getByRole("figure").filter({ has: graph(page, "Memory") })).toContainText("In use, of 8 GB.");

  // Recording off, nothing in the range.
  current = report({ enabled: false, points: [] });
  await page.reload();
  await expect(page.getByText(/^The server isn't recording metrics/)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Nothing measured yet" })).toBeVisible();
  await expect(page.getByText("Nothing was recorded in this period.")).toBeVisible();
  await expect(page.getByRole("slider")).toHaveCount(0);
  // The settings that turn it on are on the same page.
  await expect(page.getByLabel("Record system metrics")).toBeVisible();
  await settled(page);
  await axe(page, "Server → Metrics, nothing recorded");
});

test("the real server's figures come out as graphs", async ({ page }, info) => {
  await signIn(page);
  // The e2e server samples every 10 s from the moment it starts.
  await expect
    .poll(
      async () => {
        const res = await page.request.get("/api/v1/system/metrics?range=hour");
        expect(res.status(), "GET /system/metrics").toBe(200);
        const body = (await res.json()) as Report;
        return body.points.filter((p) => p.cpu !== null).length;
      },
      { message: "a processor figure from the e2e server", timeout: 30_000 },
    )
    .toBeGreaterThan(0);
  await page.goto("/admin/metrics");
  const cpu = graph(page, "Processor");
  await expect(cpu).toBeVisible();
  await expect(cpu).toHaveAttribute("aria-valuetext", /^Now \d/);
  await expect(graph(page, "Memory")).toBeVisible();
  await expect(graph(page, "Data sent")).toBeVisible();
  await expect(page.getByLabel("Record system metrics")).toBeChecked();
  await settled(page);
  await axe(page, "Server → Metrics, the real server");
  await page.screenshot({ path: `${SHOTS}/pw-${info.project.name}-admin-metrics.png`, fullPage: true });
});
