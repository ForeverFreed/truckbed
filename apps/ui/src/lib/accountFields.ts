import { isApiError } from "@/api/client";
import { i18n } from "@/i18n";

/** The server's rule for a new username (`check_username`, crates/auth): letters and digits of any script. */
const USERNAME = /^[\p{Alphabetic}\p{N}._@-]{1,64}$/u;

/** What is wrong with the username typed for a new account, or `undefined`. */
export function usernameError(username: string): string | undefined {
  if (!username) return i18n.t("auth.usernameRequired");
  return USERNAME.test(username) ? undefined : i18n.t("auth.usernameRule");
}

/**
 * The field of an account form a refusal (400) is about, or `null` for the form as a whole. The
 * server gives them all one code, so its message says which: it starts with the field's name, or
 * asks for an email address.
 */
export function refusedField(e: unknown): "username" | "password" | "email" | null {
  if (!isApiError(e, 400)) return null;
  if (e.message.startsWith("username ")) return "username";
  if (e.message.startsWith("password ")) return "password";
  return e.message.includes("email address") ? "email" : null;
}
