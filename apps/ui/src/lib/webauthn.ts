import type { components } from "@truckbed/api-client";

/**
 * WebAuthn (passkeys) for the server's JSON options (DESIGN.md §11). The
 * server sends `{publicKey: {...}}` with binary fields as base64url and expects the browser's
 * credential back in the same form. Chromium 85 (2022 TVs) has neither
 * `PublicKeyCredential.parseCreationOptionsFromJSON` nor `toJSON`, so the conversion is by hand.
 * Loaded lazily: only when a passkey button is pressed or the Security page opens.
 */

/** Passkeys work here: the browser has WebAuthn and the page is a secure context (HTTPS or localhost). */
export function webauthnAvailable(): boolean {
  return typeof window.PublicKeyCredential === "function" && window.isSecureContext;
}

/** The user closed or canceled the browser's passkey prompt (or it timed out): not an error to show. */
export class PasskeyCancelled extends Error {}

function toBase64Url(buffer: ArrayBuffer | ArrayBufferView): string {
  const bytes = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function fromBase64Url(value: string): ArrayBuffer {
  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

type Json = Record<string, unknown>;
type Schemas = components["schemas"];

declare global {
  /** User verification methods: an extension of WebAuthn Level 1 that TypeScript doesn't list. Browsers ignore one they don't know. */
  interface AuthenticationExtensionsClientInputs {
    uvm?: boolean;
  }
}

/** The server's options with the base64url fields turned into ArrayBuffers. */
function creationOptions({ publicKey }: Schemas["PasskeyCreationOptions"]): PublicKeyCredentialCreationOptions {
  return {
    ...publicKey,
    challenge: fromBase64Url(publicKey.challenge),
    user: { ...publicKey.user, id: fromBase64Url(publicKey.user.id) },
    excludeCredentials: publicKey.excludeCredentials.map((c) => ({ ...c, id: fromBase64Url(c.id) })),
  };
}

function requestOptions({ publicKey }: Schemas["PasskeyRequestOptions"]): PublicKeyCredentialRequestOptions {
  return {
    ...publicKey,
    challenge: fromBase64Url(publicKey.challenge),
    allowCredentials: publicKey.allowCredentials.map(({ transports, ...c }) => ({
      ...c,
      id: fromBase64Url(c.id),
      // A hint, and these two name no transport a browser has.
      ...(transports && { transports: transports.filter((t) => t !== "test" && t !== "unknown") }),
    })),
  };
}

function cancelled(e: unknown): boolean {
  // NotAllowedError: the user dismissed the prompt or it timed out. AbortError: we aborted it.
  return e instanceof DOMException && (e.name === "NotAllowedError" || e.name === "AbortError");
}

/** `navigator.credentials.create()` → the registration JSON the server expects. */
export async function createPasskey(options: Schemas["PasskeyCreationOptions"]): Promise<Json> {
  let credential: Credential | null;
  try {
    credential = await navigator.credentials.create({ publicKey: creationOptions(options) });
  } catch (e) {
    if (cancelled(e)) throw new PasskeyCancelled();
    throw e;
  }
  if (!credential) throw new PasskeyCancelled();
  const c = credential as PublicKeyCredential;
  const response = c.response as AuthenticatorAttestationResponse;
  const transports = typeof response.getTransports === "function" ? response.getTransports() : undefined;
  return {
    id: c.id,
    rawId: toBase64Url(c.rawId),
    type: c.type,
    response: {
      attestationObject: toBase64Url(response.attestationObject),
      clientDataJSON: toBase64Url(response.clientDataJSON),
      ...(transports ? { transports } : {}),
    },
    extensions: c.getClientExtensionResults(),
  };
}

/** `navigator.credentials.get()` → the assertion JSON the server expects. */
export async function getPasskey(options: Schemas["PasskeyRequestOptions"]): Promise<Json> {
  let credential: Credential | null;
  try {
    credential = await navigator.credentials.get({ publicKey: requestOptions(options) });
  } catch (e) {
    if (cancelled(e)) throw new PasskeyCancelled();
    throw e;
  }
  if (!credential) throw new PasskeyCancelled();
  const c = credential as PublicKeyCredential;
  const response = c.response as AuthenticatorAssertionResponse;
  return {
    id: c.id,
    rawId: toBase64Url(c.rawId),
    type: c.type,
    response: {
      authenticatorData: toBase64Url(response.authenticatorData),
      clientDataJSON: toBase64Url(response.clientDataJSON),
      signature: toBase64Url(response.signature),
      userHandle: response.userHandle ? toBase64Url(response.userHandle) : null,
    },
    extensions: c.getClientExtensionResults(),
  };
}
