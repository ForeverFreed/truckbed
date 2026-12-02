/**
 * WebAuthn (passkeys) for the server's JSON options (DESIGN.md §11, PLAN.md Phase 4). The
 * server sends `{publicKey: {...}}` with binary fields as base64url and expects the browser's
 * credential back in the same form. Chromium 85 (2022 TVs) has neither
 * `PublicKeyCredential.parseCreationOptionsFromJSON` nor `toJSON`, so the conversion is by hand.
 * Loaded lazily: only when a passkey button is pressed or the Security page opens.
 */

/** Passkeys work here: the browser has WebAuthn and the page is a secure context (HTTPS or localhost). */
export function webauthnAvailable(): boolean {
  return typeof window.PublicKeyCredential === "function" && window.isSecureContext;
}

/** The user closed or cancelled the browser's passkey prompt (or it timed out): not an error to show. */
export class PasskeyCancelled extends Error {}

export function toBase64Url(buffer: ArrayBuffer | ArrayBufferView): string {
  const bytes = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function fromBase64Url(value: string): ArrayBuffer {
  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

type Json = Record<string, unknown>;
type Descriptor = { id: string; type: string; transports?: string[] };

const descriptors = (list: unknown) =>
  Array.isArray(list) ? (list as Descriptor[]).map((d) => ({ ...d, id: fromBase64Url(d.id) }) as PublicKeyCredentialDescriptor) : undefined;

/** The server's `{publicKey}` with base64url fields turned into ArrayBuffers. */
function publicKeyOf(options: object): Json {
  const pk = (options as { publicKey?: Json }).publicKey;
  if (!pk || typeof pk.challenge !== "string") throw new Error("passkey options without a challenge");
  return pk;
}

function creationOptions(options: object): PublicKeyCredentialCreationOptions {
  const pk = publicKeyOf(options);
  const user = pk.user as { id: string; name: string; displayName: string };
  const selection = (pk.authenticatorSelection ?? {}) as AuthenticatorSelectionCriteria;
  return {
    ...(pk as unknown as PublicKeyCredentialCreationOptions),
    challenge: fromBase64Url(pk.challenge as string),
    user: { ...user, id: fromBase64Url(user.id) },
    excludeCredentials: descriptors(pk.excludeCredentials),
    // "Sign in with a passkey" (no username) only finds discoverable credentials, but the
    // server's options say `residentKey: "discouraged"`: ask for one where the device can.
    authenticatorSelection: { ...selection, residentKey: selection.residentKey === "required" ? "required" : "preferred" },
  };
}

function requestOptions(options: object): PublicKeyCredentialRequestOptions {
  const pk = publicKeyOf(options);
  return {
    ...(pk as unknown as PublicKeyCredentialRequestOptions),
    challenge: fromBase64Url(pk.challenge as string),
    allowCredentials: descriptors(pk.allowCredentials),
  };
}

function cancelled(e: unknown): boolean {
  // NotAllowedError: the user dismissed the prompt or it timed out. AbortError: we aborted it.
  return e instanceof DOMException && (e.name === "NotAllowedError" || e.name === "AbortError");
}

/** `navigator.credentials.create()` → the registration JSON the server expects. */
export async function createPasskey(options: object): Promise<Json> {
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
export async function getPasskey(options: object): Promise<Json> {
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
