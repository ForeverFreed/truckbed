import type { components } from "@truckbed/api-client";
import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, callStatus } from "./client";
import { keys } from "./keys";
import { CLIENT, signedIn } from "./queries";
import { scopes } from "./scopes";

/**
 * Account hooks (docs/architecture.md, "Accounts and sign-in"): sign-up and invites, email links,
 * quick connect, two-step sign-in and passkeys, admin invites. Kept out of `queries.ts` so only the
 * screens that use them (all lazy) download them; the sign-in page itself needs only
 * `useLogin`/`useMfaLogin`.
 */

type Schemas = components["schemas"];
export type Invite = Schemas["InviteDto"];
export type InviteCreated = Schemas["InviteCreated"];
export type Passkey = Schemas["PasskeyDto"];
export type TotpSetup = Schemas["TotpSetup"];

// ---- signed out ------------------------------------------------------------------------

/** What an invite link offers (server name, the address it went to). */
export function useInviteInfo(token: string | null) {
  return useQuery({
    queryKey: keys.auth.invite(token),
    queryFn: token ? ({ signal }) => call(api.GET("/api/v1/auth/invites/{token}", { params: { path: { token } }, signal })) : skipToken,
    retry: false,
    staleTime: Infinity,
  });
}

export type SignupResult = { kind: "signedIn" } | { kind: "checkEmail"; email: string; sent: boolean };

/** Creates an account: signed in at once (201), or after confirming the address (202). */
export function useSignup() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.session,
    mutationFn: async (body: {
      username: string;
      password: string;
      displayName: string | null;
      email: string | null;
      inviteToken: string | null;
      deviceName: string;
    }): Promise<SignupResult> => {
      const { data } = await callStatus(api.POST("/api/v1/auth/signup", { body: { ...body, client: CLIENT } }));
      if ("user" in data) {
        signedIn(qc, data.user);
        return { kind: "signedIn" };
      }
      return { kind: "checkEmail", email: data.email, sent: data.emailSent };
    },
  });
}

/** Asks for a reset link. Always answers the same, whether or not the account exists. */
export function useRequestReset() {
  return useMutation({ scope: scopes.passwordReset, mutationFn: (login: string) => call(api.POST("/api/v1/auth/password-reset", { body: { login } })) });
}

export function useConfirmReset() {
  return useMutation({
    scope: scopes.passwordReset,
    mutationFn: (body: { token: string; newPassword: string }) => call(api.POST("/api/v1/auth/password-reset/confirm", { body })),
  });
}

export type VerifyResult = "signedIn" | "confirmed";

/**
 * Confirms an email address. The token works once, so React's development double effects
 * (StrictMode) must not send it twice: one request per token per page load.
 */
const verifying = new Map<string, Promise<VerifyResult>>();
export function verifyEmail(token: string, onSignedIn: (user: Schemas["UserDto"]) => void): Promise<VerifyResult> {
  let pending = verifying.get(token);
  if (!pending) {
    pending = callStatus(api.POST("/api/v1/auth/verify-email", { body: { token } })).then(({ data, status }) => {
      if (status === 200 && data && "user" in data) {
        onSignedIn(data.user);
        return "signedIn";
      }
      return "confirmed";
    });
    // A failed request (network) may be retried; a used token answers `link_invalid` anyway.
    pending.catch(() => verifying.delete(token));
    verifying.set(token, pending);
  }
  return pending;
}

/** Quick connect, on the device signing in: get a code to show. */
export function startQuickConnect(deviceName: string) {
  return call(api.POST("/api/v1/auth/quick-connect", { body: { deviceName, client: CLIENT } }));
}

/** Quick connect: `null` while waiting for approval, the signed-in user once approved. */
export async function pollQuickConnect(secret: string, signal: AbortSignal): Promise<Schemas["UserDto"] | null> {
  const { data, status } = await callStatus(api.POST("/api/v1/auth/quick-connect/poll", { body: { secret }, signal }));
  if (status === 200 && "user" in data) return data.user;
  return null;
}

// ---- passkeys (sign-in) ----------------------------------------------------------------

export function startPasskeySignIn(mfaToken: string | null) {
  return call(api.POST("/api/v1/auth/passkey/start", { body: { mfaToken } }));
}

export function finishPasskeySignIn(ceremony: string, credential: Record<string, unknown>, deviceName: string) {
  return call(api.POST("/api/v1/auth/passkey/finish", { body: { ceremony, credential, deviceName } }));
}

// ---- my security -----------------------------------------------------------------------

export function useTotpStatus() {
  return useQuery({ queryKey: keys.security.totp, queryFn: ({ signal }) => call(api.GET("/api/v1/me/totp", { signal })) });
}

/**
 * Refetch everything about your sign-in security: the user (totpEnabled, passkeys,
 * mfaSetupRequired) and the lists. After a change to how you sign in, or once new recovery
 * codes were saved.
 */
export function useRefreshSecurity() {
  const qc = useQueryClient();
  return () =>
    Promise.all([
      qc.invalidateQueries({ queryKey: keys.me }),
      qc.invalidateQueries({ queryKey: keys.security.totp }),
      qc.invalidateQueries({ queryKey: keys.security.passkeys }),
    ]);
}

export function useTotpMutations() {
  const changed = useRefreshSecurity();
  return {
    begin: useMutation({ scope: scopes.account, mutationFn: (password: string) => call(api.POST("/api/v1/me/totp", { body: { password } })) }),
    confirm: useMutation({
      scope: scopes.account,
      mutationFn: (code: string) => call(api.POST("/api/v1/me/totp/confirm", { body: { code } })),
      // Not refetched here: the recovery codes are shown first, and `me` may switch the forced
      // setup screen away. The caller refetches once the codes are saved.
    }),
    disable: useMutation({
      scope: scopes.account,
      mutationFn: (password: string) => call(api.POST("/api/v1/me/totp/disable", { body: { password } })),
      onSuccess: changed,
    }),
    recoveryCodes: useMutation({
      scope: scopes.account,
      mutationFn: (password: string) => call(api.POST("/api/v1/me/totp/recovery-codes", { body: { password } })),
      onSuccess: changed,
    }),
  };
}

export function usePasskeys(enabled = true) {
  return useQuery({
    queryKey: keys.security.passkeys,
    queryFn: ({ signal }) => call(api.GET("/api/v1/me/passkeys", { signal })),
    enabled,
  });
}

export function usePasskeyMutations() {
  const changed = useRefreshSecurity();
  return {
    rename: useMutation({
      scope: scopes.account,
      mutationFn: ({ id, name }: { id: number; name: string }) =>
        call(api.PATCH("/api/v1/me/passkeys/{id}", { params: { path: { id } }, body: { name } })),
      onSuccess: changed,
    }),
    remove: useMutation({
      scope: scopes.account,
      mutationFn: ({ id, password }: { id: number; password: string }) =>
        call(api.POST("/api/v1/me/passkeys/{id}/remove", { params: { path: { id } }, body: { password } })),
      onSuccess: changed,
    }),
  };
}

export function startPasskeyRegistration(password: string) {
  return call(api.POST("/api/v1/me/passkeys/start", { body: { password } }));
}

export function finishPasskeyRegistration(ceremony: string, credential: Record<string, unknown>, name: string) {
  return call(api.POST("/api/v1/me/passkeys/finish", { body: { ceremony, credential, name } }));
}

// ---- admin -----------------------------------------------------------------------------

export function useInvites() {
  return useQuery({ queryKey: keys.invites, queryFn: ({ signal }) => call(api.GET("/api/v1/invites", { signal })) });
}

export function useInviteMutations() {
  const qc = useQueryClient();
  const changed = () => qc.invalidateQueries({ queryKey: keys.invites });
  return {
    create: useMutation({
      scope: scopes.invites,
      mutationFn: (body: Schemas["CreateInviteRequest"]) => call(api.POST("/api/v1/invites", { body })),
      onSuccess: changed,
    }),
    revoke: useMutation({
      scope: scopes.invites,
      mutationFn: (id: number) => call(api.DELETE("/api/v1/invites/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
  };
}

/** `manage_users`: remove someone's authenticator app, recovery codes and passkeys. */
export function useResetUserMfa() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.users,
    mutationFn: (id: number) => call(api.DELETE("/api/v1/users/{id}/mfa", { params: { path: { id } } })),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.users }),
  });
}

export function useTestEmail() {
  return useMutation({ scope: scopes.mail, mutationFn: (to: string | null) => call(api.POST("/api/v1/system/email/test", { body: { to } })) });
}
