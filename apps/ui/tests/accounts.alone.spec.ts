import { createServer, type Server } from "node:net";
import { expect, type APIRequestContext } from "@playwright/test";
import { ACCOUNT_SHOTS, adminApi, BASE, createUser, expectSignedIn, freshPage } from "./accounts";
import { test } from "./test";

/**
 * Password reset end to end (docs/architecture.md, "Accounts and sign-in"): the emailed link
 * through a real (fake) SMTP conversation, and the admin's test email. It turns on email, the
 * public URL and password reset for the whole server (every sign-in page then offers "Forgot
 * password?"), so it runs alone, after the tiers (`*.alone.spec.ts`, playwright.config.ts), and
 * puts the settings back even when it fails.
 */

// ---- a fake SMTP server -----------------------------------------------------------------

/** Accepts every message and keeps its text (headers and body). */
async function fakeSmtp(): Promise<{ port: number; mails: string[]; server: Server }> {
  const mails: string[] = [];
  const server = createServer((socket) => {
    socket.write("220 fake.test ESMTP\r\n");
    let buffer = "";
    let inData = false;
    let mail = "";
    socket.on("data", (chunk) => {
      buffer += chunk.toString("utf8");
      let end: number;
      while ((end = buffer.indexOf("\r\n")) >= 0) {
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        if (inData) {
          if (line === ".") {
            inData = false;
            mails.push(mail);
            mail = "";
            socket.write("250 2.0.0 queued\r\n");
          } else mail += `${line.startsWith("..") ? line.slice(1) : line}\n`;
          continue;
        }
        const verb = line.slice(0, 4).toUpperCase();
        if (verb === "DATA") {
          inData = true;
          socket.write("354 go ahead\r\n");
        } else if (verb === "QUIT") {
          socket.end("221 bye\r\n");
        } else socket.write("250 ok\r\n");
      }
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("no port");
  return { port: address.port, mails, server };
}

/** A mail's body text, decoded from quoted-printable or base64 when it says so. */
function mailText(raw: string): string {
  const split = raw.indexOf("\n\n");
  const headers = raw.slice(0, split);
  const body = raw.slice(split + 2);
  if (/content-transfer-encoding:\s*base64/i.test(headers)) return Buffer.from(body.replace(/\s+/g, ""), "base64").toString("utf8");
  if (/content-transfer-encoding:\s*quoted-printable/i.test(headers))
    return body.replace(/=\n/g, "").replace(/=([0-9A-F]{2})/gi, (_, hex: string) => String.fromCharCode(parseInt(hex, 16)));
  return body;
}

const putSettings = (api: APIRequestContext, section: string, values: Record<string, unknown>) =>
  api.put(`/api/v1/settings/${section}`, { data: values, headers: { "If-Match": "*" } });

// ---- the flow ---------------------------------------------------------------------------

test("forgot password: the emailed link sets a new one", async ({ browser }) => {
  const api = await adminApi();
  const smtp = await fakeSmtp();
  try {
    await createUser(api, "reset-e2e", "reset-e2e@example.test");
    expect((await putSettings(api, "email", { smtp_host: "127.0.0.1", smtp_port: smtp.port, smtp_security: "none", from_address: "TruckBed <truckbed@example.test>" })).ok()).toBeTruthy();
    expect((await putSettings(api, "server", { public_url: BASE })).ok()).toBeTruthy();
    expect((await putSettings(api, "auth", { password_reset: true })).ok()).toBeTruthy();

    const { context, page } = await freshPage(browser);
    await page.goto("/");
    await page.getByRole("link", { name: "Forgot password?" }).click();
    // The page, not just the URL: the sign-in form stays up while the page's chunk loads.
    await expect(page.getByRole("heading", { name: "Reset your password" })).toBeVisible();
    await page.getByLabel("Username or email").fill("reset-e2e@example.test");
    await page.getByRole("button", { name: "Send link" }).click();
    await expect(page.getByRole("heading", { name: "Check your email" })).toBeVisible();
    await page.screenshot({ path: `${ACCOUNT_SHOTS}/forgot-sent-lg.png` });

    await expect.poll(() => smtp.mails.length, { timeout: 15_000 }).toBeGreaterThan(0);
    const text = mailText(smtp.mails[0]!);
    const link = /https?:\/\/\S+\/reset-password\?token=[\w-]+/.exec(text)?.[0];
    expect(link, text).toBeTruthy();
    await page.goto(link!);
    await page.getByLabel("New password").fill("a-brand-new-password");
    await page.getByLabel("Confirm password").fill("a-brand-new-password");
    await page.getByRole("button", { name: "Set password" }).click();
    await expect(page.getByRole("heading", { name: "Password changed" })).toBeVisible();
    // The link works once.
    await page.reload();
    await page.getByLabel("New password").fill("another-new-password");
    await page.getByLabel("Confirm password").fill("another-new-password");
    await page.getByRole("button", { name: "Set password" }).click();
    await expect(page.getByRole("heading", { name: "This link doesn't work any more" })).toBeVisible();

    await page.goto("/");
    await page.getByLabel("Username or email").fill("reset-e2e");
    await page.getByLabel("Password").fill("a-brand-new-password");
    await page.getByRole("button", { name: "Sign in", exact: true }).click();
    await expectSignedIn(page);
    await context.close();

    // The admin's "Send test email" goes through the same mail server.
    const admin = await freshPage(browser);
    const signedIn = await admin.page.request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD } });
    expect(signedIn.ok()).toBeTruthy();
    await admin.page.goto("/admin/users");
    await admin.page.getByRole("button", { name: "Send test email" }).click();
    const dialog = admin.page.getByRole("dialog");
    await dialog.getByLabel("Send to").fill("someone@example.test");
    const before = smtp.mails.length;
    await dialog.getByRole("button", { name: "Send", exact: true }).click();
    await expect(dialog.getByText("Sent to someone@example.test.", { exact: false })).toBeVisible();
    await admin.page.screenshot({ path: `${ACCOUNT_SHOTS}/test-email-sent-lg.png` });
    expect(smtp.mails.length).toBeGreaterThan(before);
    await admin.context.close();
  } finally {
    await putSettings(api, "auth", { password_reset: null });
    await putSettings(api, "server", { public_url: null });
    await putSettings(api, "email", { smtp_host: null, smtp_port: null, smtp_security: null, from_address: null });
    smtp.server.close();
    await api.dispose();
  }
});
