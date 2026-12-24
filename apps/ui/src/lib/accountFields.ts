import { isApiError } from "@/api/client";
import { i18n } from "@/i18n";

/** The server's rule for a new username (`check_username`, crates/auth): letters and digits of any script. */
const USERNAME = /^[\p{Alphabetic}\p{N}._@-]{1,64}$/u;

/** What is wrong with the username typed for a new account, or `undefined`. */
export function usernameError(username: string): string | undefined {
  if (!username) return i18n.t("auth.usernameRequired");
  return USERNAME.test(username) ? undefined : i18n.t("auth.usernameRule");
}

type AccountField = "username" | "password" | "email";

/** The server's code for each field of an account form it refuses. */
const REFUSED = new Map<string, AccountField>([
  ["invalid_username", "username"],
  ["invalid_password", "password"],
  ["invalid_email", "email"],
]);

/** The field of an account form a refusal is about, or `null` for the form as a whole. */
export function refusedField(e: unknown): AccountField | null {
  return isApiError(e, 400) ? (REFUSED.get(e.code) ?? null) : null;
}
