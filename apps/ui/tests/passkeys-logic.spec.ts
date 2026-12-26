import { expect } from "@playwright/test";
import type { components } from "@truckbed/api-client";
import { createPasskey, getPasskey, PasskeyCancelled } from "../src/lib/webauthn";
import { test } from "./test";

/**
 * What the browser is asked for with the server's passkey options (src/lib/webauthn.ts), without a
 * page: the browser is a stand-in that says the prompt was closed. Signing in with a real browser's
 * passkey is in accounts.spec.ts.
 */

type Schemas = components["schemas"];

const base64url = (value: string) => Buffer.from(value).toString("base64url");
const text = (data: BufferSource) => Buffer.from(data as ArrayBuffer).toString();

/** The options `ask` hands to `navigator.credentials`. */
async function askedFor(ask: () => Promise<unknown>) {
  const own = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const asked: (CredentialCreationOptions & CredentialRequestOptions)[] = [];
  const prompt = (options: (typeof asked)[number]) => {
    asked.push(options);
    return Promise.resolve(null);
  };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { credentials: { create: prompt, get: prompt } } });
  try {
    await expect(ask()).rejects.toBeInstanceOf(PasskeyCancelled);
  } finally {
    if (own) Object.defineProperty(globalThis, "navigator", own);
    else Reflect.deleteProperty(globalThis, "navigator");
  }
  expect(asked).toHaveLength(1);
  return asked[0]!.publicKey!;
}

test("signing in asks for the account's passkeys, by the transports a browser knows", async () => {
  const transports: Schemas["PasskeyTransport"][] = ["usb", "test", "hybrid", "unknown"];
  const options: Schemas["PasskeyRequestOptions"] = {
    publicKey: {
      challenge: base64url("challenge?>"),
      timeout: 300_000,
      rpId: "media.example.com",
      allowCredentials: [
        { type: "public-key", id: base64url("one"), transports },
        { type: "public-key", id: base64url("two") },
      ],
      userVerification: "required",
      extensions: { uvm: true },
    },
  };
  const { challenge, allowCredentials, ...rest } = await askedFor(() => getPasskey(options));
  expect(text(challenge)).toBe("challenge?>");
  expect(allowCredentials!.map((c) => ({ ...c, id: text(c.id) }))).toStrictEqual([
    { type: "public-key", id: "one", transports: ["usb", "hybrid"] },
    { type: "public-key", id: "two" },
  ]);
  expect(rest).toStrictEqual({ timeout: 300_000, rpId: "media.example.com", userVerification: "required", extensions: { uvm: true } });
});

test("adding a passkey asks for one the account doesn't have", async () => {
  const given = {
    rp: { id: "media.example.com", name: "TruckBed" },
    pubKeyCredParams: [{ type: "public-key", alg: -7 }],
    timeout: 300_000,
    authenticatorSelection: { residentKey: "preferred", requireResidentKey: false, userVerification: "required" },
    attestation: "none",
    extensions: { credentialProtectionPolicy: "userVerificationRequired", enforceCredentialProtectionPolicy: false, uvm: true, credProps: true },
  } satisfies Partial<Schemas["PasskeyCreation"]>;
  const options: Schemas["PasskeyCreationOptions"] = {
    publicKey: {
      ...given,
      challenge: base64url("challenge"),
      user: { id: base64url("handle"), name: "sam", displayName: "Sam" },
      excludeCredentials: [{ type: "public-key", id: base64url("one") }],
    },
  };
  const { challenge, user, excludeCredentials, ...rest } = await askedFor(() => createPasskey(options));
  expect(text(challenge)).toBe("challenge");
  expect({ ...user, id: text(user.id) }).toStrictEqual({ id: "handle", name: "sam", displayName: "Sam" });
  expect(excludeCredentials!.map((c) => ({ ...c, id: text(c.id) }))).toStrictEqual([{ type: "public-key", id: "one" }]);
  expect(rest).toStrictEqual(given);
});
