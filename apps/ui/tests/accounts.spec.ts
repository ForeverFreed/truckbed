import { createHmac } from "node:crypto";
import { createServer, type Server } from "node:net";
import { expect, request, test, type APIRequestContext, type Browser, type Page } from "@playwright/test";

/**
 * Account flows end to end (docs/architecture.md, "Accounts and sign-in"): invite → sign-up,
 * password reset through a real (fake) SMTP conversation, authenticator setup and two-step sign-in
 * (with a recovery code too), quick connect between two browsers, and passkeys with Chromium's
 * virtual authenticator. Each flow uses an account of its own, made through the admin API. They run
 * on one tier: the tiers share one server, and the reset flow changes server settings (put back at
 * the end).
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = "account-e2e-password";
const ACCOUNT_SHOTS = "/state/screens/account";

/** The tiers share one server: one tier runs the account flows. */
const lgOnly = (project: string) => test.skip(project !== "lg", "the tiers share one server: one tier runs the account flows");

/** An API session as the e2e admin. */
async function adminApi(): Promise<APIRequestContext> {
  const api = await request.newContext({ baseURL: BASE });
  const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD } });
  expect(res.ok()).toBeTruthy();
  return api;
}

/** A user of this test's own (409: made by an earlier attempt, fine). */
async function createUser(api: APIRequestContext, username: string, email?: string) {
  const res = await api.post("/api/v1/users", { data: { username, password: PASSWORD, allLibraries: true, email: email ?? null } });
  expect([201, 409]).toContain(res.status());
}

async function signInWithApi(page: Page, username: string) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status()).toBe(200);
}

/** Signed in: the app shell's account menu is there. */
const expectSignedIn = (page: Page) => expect(page.getByRole("button", { name: /^Account/ })).toBeVisible({ timeout: 15_000 });

async function freshPage(browser: Browser, baseURL = BASE) {
  const context = await browser.newContext({ baseURL, locale: "en-US", colorScheme: "dark", reducedMotion: "reduce", viewport: { width: 1440, height: 900 } });
  return { context, page: await context.newPage() };
}

// ---- RFC 6238 ---------------------------------------------------------------------------

function base32(secret: string): Buffer {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0;
  let value = 0;
  const out: number[] = [];
  for (const c of secret.replace(/=+$/, "").toUpperCase()) {
    value = (value << 5) | alphabet.indexOf(c);
    bits += 5;
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return Buffer.from(out);
}

/** The 6-digit code for `step` (30 s steps since the epoch): HMAC-SHA1, dynamic truncation. */
function totp(secret: string, step = Math.floor(Date.now() / 30_000)): string {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const mac = createHmac("sha1", base32(secret)).update(counter).digest();
  const offset = mac[mac.length - 1]! & 0x0f;
  const n = (mac.readUInt32BE(offset) & 0x7fffffff) % 1_000_000;
  return String(n).padStart(6, "0");
}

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

// ---- the flows --------------------------------------------------------------------------

test("an invite link: sign up signed out, land signed in", async ({ browser, page }, info) => {
  lgOnly(info.project.name);
  const api = await adminApi();
  const admin = await page.request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD } });
  expect(admin.ok()).toBeTruthy();
  await page.goto("/admin/users");
  await page.getByRole("button", { name: "Invite", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Note").fill("for the e2e test");
  await dialog.getByRole("button", { name: "Create invite" }).click();
  await expect(dialog.getByRole("heading", { name: "Invite created" })).toBeVisible();
  const link = await dialog.getByLabel("Invite link").inputValue();
  expect(link).toMatch(/\/signup\?invite=/);
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/invite-created-lg.png` });
  await dialog.getByRole("button", { name: "Done" }).click();
  await expect(page.getByRole("heading", { name: "for the e2e test" })).toBeVisible();

  const visitor = await freshPage(browser);
  await visitor.page.goto(link!);
  await expect(visitor.page.getByText(/You're invited to/)).toBeVisible();
  await visitor.page.screenshot({ path: `${ACCOUNT_SHOTS}/signup-invite-lg.png` });
  await visitor.page.getByLabel("Username").fill("invited-e2e");
  await visitor.page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await visitor.page.getByLabel("Confirm password").fill(PASSWORD);
  await visitor.page.getByRole("button", { name: "Create account" }).click();
  await expectSignedIn(visitor.page);
  await expect(visitor.page).toHaveURL(`${BASE}/`);
  await visitor.context.close();

  // Used up now: the admin list says so.
  const invites = (await (await api.get("/api/v1/invites")).json()) as { note: string; uses: number; usable: boolean }[];
  expect(invites.find((i) => i.note === "for the e2e test")).toMatchObject({ uses: 1, usable: false });
  await api.dispose();
});

test("forgot password: the emailed link sets a new one", async ({ browser }, info) => {
  lgOnly(info.project.name);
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

test("authenticator app: set up, then sign in with a code and with a recovery code", async ({ browser, page }, info) => {
  lgOnly(info.project.name);
  const api = await adminApi();
  await createUser(api, "totp-e2e");
  await api.dispose();
  await signInWithApi(page, "totp-e2e");
  await page.goto("/settings/security");
  await page.getByRole("button", { name: "Set up authenticator app" }).click();
  const confirm = page.getByRole("dialog");
  // A wrong password stays in the dialog.
  await confirm.getByLabel("Current password").fill("not-my-password");
  await confirm.getByRole("button", { name: "Continue" }).click();
  await expect(confirm.getByText("That password isn't right.")).toBeVisible();
  await confirm.getByLabel("Current password").fill(PASSWORD);
  await confirm.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("img", { name: "QR code for your authenticator app" })).toBeVisible();
  const secret = await page.getByRole("button", { name: /^Copy [A-Z2-7]+$/ }).getAttribute("title");
  expect(secret).toBeTruthy();
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/security-setup-lg.png`, fullPage: true });
  const step = Math.floor(Date.now() / 30_000);
  await page.getByLabel("Enter the 6-digit code the app shows").fill(totp(secret!, step));
  await page.getByRole("button", { name: "Turn on" }).click();
  const codes = page.getByRole("list", { name: "Save your recovery codes" }).getByRole("listitem");
  await expect(codes).toHaveCount(10);
  const recovery = (await codes.allTextContents()).map((c) => c.trim());
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/security-recovery-codes-lg.png`, fullPage: true });
  await expect(page.getByRole("button", { name: "Done" })).toBeDisabled();
  await page.getByText("I saved these codes").click();
  await page.getByRole("button", { name: "Done" }).click();
  await expect(page.getByText("10 recovery codes left")).toBeVisible();
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/security-on-lg.png`, fullPage: true });

  // Signed out: password, then a code. The setup used this step's code, and each step works
  // once, so the next step's (accepted within the allowed clock skew).
  const second = await freshPage(browser);
  await second.page.goto("/");
  await second.page.getByLabel("Username or email").fill("totp-e2e");
  await second.page.getByLabel("Password").fill(PASSWORD);
  await second.page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(second.page.getByRole("heading", { name: "Two-step sign-in" })).toBeVisible();
  await second.page.screenshot({ path: `${ACCOUNT_SHOTS}/login-second-step-lg.png` });
  await second.page.getByLabel("Code", { exact: true }).fill("000000");
  await second.page.getByRole("button", { name: "Verify" }).click();
  await expect(second.page.getByText(/That code isn't right/)).toBeVisible();
  await second.page.getByLabel("Code", { exact: true }).fill(totp(secret!, Math.max(step + 1, Math.floor(Date.now() / 30_000))));
  await second.page.getByRole("button", { name: "Verify" }).click();
  await expectSignedIn(second.page);
  await second.context.close();

  // And once with a recovery code instead.
  const third = await freshPage(browser);
  await third.page.goto("/");
  await third.page.getByLabel("Username or email").fill("totp-e2e");
  await third.page.getByLabel("Password").fill(PASSWORD);
  await third.page.getByRole("button", { name: "Sign in", exact: true }).click();
  await third.page.getByRole("button", { name: "Use a recovery code instead" }).click();
  await third.page.getByLabel("Recovery code").fill(recovery[0]!);
  await third.page.getByRole("button", { name: "Verify" }).click();
  await expectSignedIn(third.page);
  await third.page.goto("/settings/security");
  await expect(third.page.getByText("9 recovery codes left")).toBeVisible();
  await third.context.close();
});

test("quick connect: a code shown signed out, approved from Devices", async ({ browser }, info) => {
  lgOnly(info.project.name);
  const api = await adminApi();
  await createUser(api, "qc-e2e");
  await api.dispose();
  const tv = await freshPage(browser);
  await tv.page.goto("/");
  await tv.page.getByRole("link", { name: "Sign in with a code" }).click();
  const label = tv.page.getByText(/^Your code: /);
  await expect(label).toBeAttached();
  const code = (await label.textContent())!.replace("Your code: ", "").replace(/\s/g, "");
  expect(code).toMatch(/^[A-Z0-9]{6}$/);
  await tv.page.screenshot({ path: `${ACCOUNT_SHOTS}/quick-connect-code-lg.png` });

  const phone = await freshPage(browser);
  await signInWithApi(phone.page, "qc-e2e");
  await phone.page.goto("/settings/devices");
  // Case and the dash don't matter.
  await phone.page.getByLabel("Code", { exact: true }).fill(`${code.slice(0, 3).toLowerCase()}-${code.slice(3)}`);
  await phone.page.getByRole("button", { name: "Approve" }).click();
  await expect(phone.page.getByText(/is now signed in as you/)).toBeVisible();
  await phone.page.screenshot({ path: `${ACCOUNT_SHOTS}/devices-approved-lg.png` });
  await expectSignedIn(tv.page);
  await expect(tv.page).toHaveURL(`${BASE}/`);
  await tv.context.close();
  await phone.context.close();
});

test("passkeys: add one on the Security page, then sign in with it", async ({ browser }, info) => {
  lgOnly(info.project.name);
  const api = await adminApi();
  await createUser(api, "passkey-e2e");
  await api.dispose();
  // WebAuthn needs a secure context and a domain as relying party: localhost, not 127.0.0.1.
  const base = BASE.replace("127.0.0.1", "localhost");
  const { context, page } = await freshPage(browser, base);
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", {
    options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true },
  });
  await signInWithApi(page, "passkey-e2e");
  await page.goto("/settings/security");
  await page.getByRole("button", { name: "Add passkey" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("E2E key");
  await dialog.getByLabel("Current password").fill(PASSWORD);
  await dialog.getByRole("button", { name: "Add passkey" }).click();
  await expect(page.getByRole("button", { name: "Rename E2E key" })).toBeVisible();
  await expect(page.getByText(/Works on localhost/)).toBeVisible();
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/security-passkey-lg.png`, fullPage: true });

  await context.clearCookies();
  await page.goto("/");
  await page.getByRole("button", { name: "Sign in with a passkey" }).click();
  await expectSignedIn(page);
  // The password now needs the passkey as a second step.
  await context.clearCookies();
  await page.goto("/");
  await page.getByLabel("Username or email").fill("passkey-e2e");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await page.getByRole("button", { name: "Use a passkey" }).click();
  await expectSignedIn(page);
  await context.close();
});

test("two-step setup required: the app waits for a second step", async ({ page }, info) => {
  // The policy is server-wide, so it's simulated: `me` says setup is required (the server
  // would also refuse everything else with 403 mfa_setup_required).
  const api = await adminApi();
  await createUser(api, `forced-${info.project.name}`);
  await api.dispose();
  await signInWithApi(page, `forced-${info.project.name}`);
  await page.route("**/api/v1/auth/me", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, json: { ...(await res.json()), mfaSetupRequired: true } });
  });
  await page.goto("/library/1");
  await expect(page.getByRole("heading", { name: "Set up two-step sign-in" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Set up authenticator app" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Sign out" })).toBeVisible();
  // Nothing of the app shell.
  await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/forced-setup-${info.project.name}.png`, fullPage: true });
});

test("list settings are one entry per line", async ({ page }, info) => {
  lgOnly(info.project.name);
  const res = await page.request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD } });
  expect(res.ok()).toBeTruthy();
  await page.goto("/admin/networking?field=server.trusted_proxies");
  const field = page.getByLabel("Trusted proxies");
  await expect(field).toBeVisible();
  await expect(field).toHaveValue("127.0.0.0/8\n::1");
  await field.fill(`${await field.inputValue()}\n203.0.113.7\n\n`);
  await expect(page.getByRole("region", { name: "Unsaved changes" })).toContainText("1 unsaved change");
  await page.screenshot({ path: `${ACCOUNT_SHOTS}/trusted-proxies-lg.png` });
  await page.getByRole("region", { name: "Unsaved changes" }).getByRole("button", { name: "Discard" }).click();
});
