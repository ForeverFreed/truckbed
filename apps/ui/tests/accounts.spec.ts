import { createHmac } from "node:crypto";
import { expect } from "@playwright/test";
import { ACCOUNT_SHOTS, adminApi, BASE, createUser, expectSignedIn, freshPage, PASSWORD } from "./accounts";
import { audit, signIn } from "./fixtures";
import { test } from "./test";

/**
 * Account flows end to end (docs/architecture.md, "Accounts and sign-in"): invite → sign-up,
 * authenticator setup and two-step sign-in (with a recovery code too), quick connect between two
 * browsers, and passkeys with Chromium's virtual authenticator. Each flow uses an account of its
 * own, made through the admin API. They run on one tier: the tiers share one server. Password
 * reset changes server settings, so it is in accounts.alone.spec.ts.
 */

/** The tiers share one server: one tier runs the account flows. */
const lgOnly = (project: string) => test.skip(project !== "lg", "the tiers share one server: one tier runs the account flows");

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

test("authenticator app: set up, then sign in with a code and with a recovery code", async ({ browser, page }, info) => {
  lgOnly(info.project.name);
  const api = await adminApi();
  await createUser(api, "totp-e2e");
  await api.dispose();
  await signIn(page, "totp-e2e", PASSWORD);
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
  const copy = page.getByRole("button", { name: /^Copy [A-Z2-7]+$/ });
  await expect(copy).toHaveAttribute("title", /.+/);
  const secret = await copy.getAttribute("title");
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
  await signIn(phone.page, "qc-e2e", PASSWORD);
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

test("passkeys: add one on the Security page, sign in with it, then remove it", async ({ browser }, info) => {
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
  await signIn(page, "passkey-e2e", PASSWORD);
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

  // Removing it asks for the password too, and a wrong one keeps it.
  await page.goto("/settings/security");
  const remove = page.getByRole("button", { name: "Remove E2E key" });
  await remove.click();
  await dialog.getByLabel("Current password").fill("not the password");
  await dialog.getByRole("button", { name: "Remove passkey" }).click();
  await expect(dialog.getByText("That password isn't right.")).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(remove).toBeVisible();
  await remove.click();
  await expect(dialog.getByLabel("Current password")).toHaveValue("");
  await dialog.getByLabel("Current password").fill(PASSWORD);
  await dialog.getByRole("button", { name: "Remove passkey" }).click();
  await expect(dialog).toBeHidden();
  await expect(remove).toHaveCount(0);
  await context.close();
});

test("two-step setup required: the app waits for a second step", async ({ page }, info) => {
  // The policy is server-wide, so it's simulated: `me` says setup is required (the server
  // would also refuse everything else with 403 mfa_setup_required).
  const api = await adminApi();
  await createUser(api, `forced-${info.project.name}`);
  await api.dispose();
  await signIn(page, `forced-${info.project.name}`, PASSWORD);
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

test("a new email address asks for the current password", async ({ page }, info) => {
  await signIn(page, `viewer-${info.project.name}`);
  const sent: unknown[] = [];
  let answer = { status: 403, json: { code: "wrong_password", message: "test" } as Record<string, unknown> };
  await page.route("**/api/v1/me", (route) => {
    if (route.request().method() !== "PATCH") return route.fallback();
    sent.push(route.request().postDataJSON());
    return route.fulfill(answer);
  });
  const me = (await (await page.request.get("/api/v1/auth/me")).json()) as Record<string, unknown>;
  await page.goto("/settings/profile");
  const email = page.getByLabel("Email", { exact: true });
  const password = page.getByLabel("Current password");
  const save = page.getByRole("button", { name: "Save email" });
  await expect(save).toBeDisabled();
  await expect(password, "asked for only when the address changes").toHaveCount(0);
  await email.fill("new@example.test");
  await save.click();
  await expect(password).toHaveAccessibleDescription("Enter your current password.");
  expect(sent, "nothing sent").toEqual([]);

  await password.fill("a-guess");
  await save.click();
  await expect(password).toHaveAccessibleDescription("That isn't your current password.");
  await expect(email, "what was typed stays").toHaveValue("new@example.test");
  await audit(page, "profile-email-password", { path: `${ACCOUNT_SHOTS}/profile-email-password-${info.project.name}.png`, fullPage: true });
  answer = { status: 409, json: { code: "email_taken", message: "test" } };
  await password.fill(PASSWORD);
  await save.click();
  await expect(email).toHaveAttribute("aria-invalid", "true");
  await expect(email).toHaveAccessibleDescription(/Another account uses that email address\./);
  await expect(password).not.toHaveAttribute("aria-invalid", "true");
  answer = { status: 200, json: { ...me, email: "new@example.test", emailVerified: false } };
  await save.click();
  await expect(page.getByText("Not confirmed")).toBeVisible();
  await expect(password).toHaveCount(0);
  expect(sent[sent.length - 1]).toEqual({ email: "new@example.test", currentPassword: PASSWORD });
});

test("sign-up says at its field what another account has", async ({ page }) => {
  await page.route("**/api/v1/auth/options", (route) =>
    route.fulfill({ json: { openSignup: true, verifyEmail: false, passwordReset: false, quickConnect: true, emailLinks: true } }),
  );
  let code = "username_taken";
  await page.route("**/api/v1/auth/signup", (route) => route.fulfill({ status: 409, json: { code, message: "test" } }));
  await page.goto("/signup");
  const username = page.getByLabel("Username");
  const email = page.getByLabel("Email");
  await username.fill("sam");
  await email.fill("sam@example.test");
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByLabel("Confirm password").fill(PASSWORD);
  await page.getByRole("button", { name: "Create account" }).click();
  await expect(username).toHaveAccessibleDescription(/That username is already taken\./);
  await expect(email).not.toHaveAttribute("aria-invalid", "true");
  code = "email_taken";
  await page.getByRole("button", { name: "Create account" }).click();
  await expect(email).toHaveAccessibleDescription(/Another account uses that email address\./);
  await expect(username).not.toHaveAttribute("aria-invalid", "true");
});

test("sign-up says whether the confirmation link was sent", async ({ page }) => {
  await page.route("**/api/v1/auth/options", (route) =>
    route.fulfill({ json: { openSignup: true, verifyEmail: true, passwordReset: false, quickConnect: true, emailLinks: true } }),
  );
  let emailSent = false;
  await page.route("**/api/v1/auth/signup", (route) => route.fulfill({ status: 202, json: { email: "sam@example.test", emailSent } }));
  const signUp = async () => {
    await page.goto("/signup");
    await page.getByLabel("Username").fill("sam");
    await page.getByLabel("Email").fill("sam@example.test");
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByLabel("Confirm password").fill(PASSWORD);
    await page.getByRole("button", { name: "Create account" }).click();
  };
  await signUp();
  await expect(page.getByRole("heading", { name: "Your account was created" })).toBeVisible();
  await expect(page.getByText("The link to confirm sam@example.test couldn't be sent. Sign in later to get a new one.")).toBeVisible();
  await expect(page.getByRole("link", { name: "Back to sign in" })).toBeVisible();
  emailSent = true;
  await signUp();
  await expect(page.getByRole("heading", { name: "Check your email" })).toBeVisible();
});
