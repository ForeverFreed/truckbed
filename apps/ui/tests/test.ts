import { test as base, type BrowserContext, type Request } from "@playwright/test";

/**
 * The `test` every spec takes (the lint refuses Playwright's own): a playback that a test's pages
 * start ends with the test, passed or failed, without the test doing anything about it.
 *
 * Why that matters: the tests share one server, which converts four videos at once on the
 * processor (`transcoding.max_cpu_transcodes`) and refuses the next one with 503. A playback holds
 * one of the four
 * - from start to end when its own video is converted: a resolution picked in a stream without
 *   renditions, "Try a lower quality", the second try after an engine's failure;
 * - from the first segment of a lower quality on when the file is repackaged. The browser's own
 *   engine (hls.js) starts on one, so a test that plays without a fake engine holds a conversion.
 *   It goes back once the player has been on the original quality for 30 s, or with the playback.
 * Direct play (`installDirectShell`) and a repackaged file in a fake engine hold none.
 *
 * What ends a playback: leaving the player, and closing its page, as a person closes a tab. But
 * Playwright ends a test by closing the browser context, which tells the page nothing, and the
 * server would wait five minutes for the player to come back. So the starts are remembered per
 * test, and what they started is ended through the API once the context is closed.
 *
 * What is left to a test:
 * - `leavePlayer` (fakePlayer.ts), where it checks what leaving does or goes on after it, and
 *   before it signs the player's account out: the playback is ended with that sign-in;
 * - a browser context of its own that plays: `playbacks.watch(await browser.newContext())`.
 *
 * After each phase dev/scripts/ui-e2e.sh asks the server what still plays, and fails on anything.
 */
export const test = base.extend<{ playbacks: Playbacks }>({
  // Only a test with a browser context gets one. It is made before the context, so it ends after it.
  playbacks: async ({}, use) => {
    const playbacks = new Playbacks();
    await use(playbacks);
    await playbacks.end();
  },
  context: async ({ playbacks, context }, use) => {
    await use(playbacks.watch(context));
    await playbacks.answered();
  },
});

/** A playback on the server, and the cookies it was started with: only its own account may end it. */
type Playback = { url: string; cookie: string };

/** How long a test's end waits for the answer to a start. A start that the test holds back gets none. */
const ANSWER_MS = 5_000;

/** The playbacks that the pages of the watched contexts start. */
class Playbacks {
  /** What came of each start; null for one that was refused or never answered. */
  private readonly starts: Promise<Playback | null>[] = [];

  /** Remembers what the pages of `context` start from here on. */
  watch(context: BrowserContext) {
    context.on("request", (request) => {
      if (request.method() === "POST" && /^\/api\/v1\/items\/\d+\/playback$/.test(new URL(request.url()).pathname)) this.starts.push(startedBy(context, request));
    });
    return context;
  }

  /** The starts still on their way are answered: with its page closed, one could no longer be told from the others on the server. */
  async answered() {
    if (this.starts.length === 0) return;
    let timer: NodeJS.Timeout | undefined;
    const limit = new Promise<void>((resolve) => (timer = setTimeout(resolve, ANSWER_MS)));
    await Promise.race([Promise.all(this.starts), limit]);
    clearTimeout(timer);
  }

  /** Ends what was started; the server's 404 for one that is over is fine. The pages are closed by then: an open player would start again. */
  async end() {
    for (const playback of await Promise.all(this.starts)) if (playback) await fetch(playback.url, { method: "DELETE", headers: { cookie: playback.cookie } });
  }
}

/** The playback that `request` started, once the server has answered it. */
async function startedBy(context: BrowserContext, request: Request): Promise<Playback | null> {
  try {
    const [cookies, response] = await Promise.all([context.cookies(request.url()), request.response()]);
    if (response?.status() !== 200) return null;
    const { sessionId } = (await response.json()) as { sessionId: string };
    return { url: new URL(`/api/v1/playback/${sessionId}`, request.url()).href, cookie: cookies.map((c) => `${c.name}=${c.value}`).join("; ") };
  } catch {
    // The page closed before the answer came. If a playback came of it, the run names it at its end.
    return null;
  }
}
