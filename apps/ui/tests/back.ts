import type { Page, TestInfo } from "@playwright/test";

/** Back as this tier has it: a TV remote's Back key (webOS), the browser's own elsewhere. */
export async function goBack(page: Page, info: TestInfo) {
  if (info.project.name !== "tv") {
    await page.goBack();
    return;
  }
  const cdp = await page.context().newCDPSession(page);
  const back = { key: "GoBack", windowsVirtualKeyCode: 461, nativeVirtualKeyCode: 461 };
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...back });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", ...back });
  await cdp.detach();
}
