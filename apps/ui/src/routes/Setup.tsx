import type { User } from "@nitrate/api-client";
import { useState, type FormEvent } from "react";
import { Brand } from "../components/Shell";
import { InlineError } from "../components/States";
import { ApiError, api, call, errorMessage } from "../lib/api";

export function Setup({ onDone }: { onDone: (user: User) => void }) {
  const [token, setToken] = useState("");
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (password.length < 8) return setError("The password must be at least 8 characters.");
    if (password !== confirm) return setError("The passwords don't match.");
    setBusy(true);
    setError(null);
    try {
      const res = await call(
        api.POST("/api/v1/setup", {
          body: {
            setupToken: token.trim(),
            username: username.trim(),
            password,
            displayName: displayName.trim() || null,
          },
        }),
      );
      onDone(res.user);
    } catch (err) {
      if (err instanceof ApiError && (err.status === 401 || err.status === 403))
        setError("That setup token isn't right. Copy it again from the server log or the setup-token file.");
      else if (err instanceof ApiError && err.status === 409)
        setError("This server is already set up. Reload the page to sign in.");
      else setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="auth-page">
      <form className="auth-card auth-card-wide form" onSubmit={submit}>
        <Brand />
        <h1>Welcome to Nitrate</h1>
        <p className="muted">Create the administrator account to finish setting up this server.</p>

        <label className="field">
          <span>Setup token</span>
          <input
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            className="mono"
            value={token}
            onChange={(e) => setToken(e.target.value)}
            required
            autoFocus
            aria-describedby="token-help"
          />
        </label>
        <div id="token-help" className="help-box">
          <p>
            The setup token proves you own this server. It's printed in the server log when Nitrate starts,
            and saved to the file <code>setup-token</code> in the server's config folder.
          </p>
          <p>With Docker, for example:</p>
          <pre>
            <code>docker exec nitrate cat /config/setup-token</code>
          </pre>
          <p className="muted">or look for “setup token” in <code>docker logs nitrate</code>.</p>
        </div>

        <label className="field">
          <span>Username</span>
          <input
            autoComplete="username"
            autoCapitalize="none"
            spellCheck={false}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
          />
        </label>
        <label className="field">
          <span>
            Display name <span className="muted">(optional)</span>
          </span>
          <input autoComplete="name" value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
        </label>
        <div className="field-row">
          <label className="field">
            <span>Password</span>
            <input
              type="password"
              autoComplete="new-password"
              minLength={8}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              required
            />
            <small className="muted">At least 8 characters.</small>
          </label>
          <label className="field">
            <span>Confirm password</span>
            <input
              type="password"
              autoComplete="new-password"
              value={confirm}
              onChange={(e) => setConfirm(e.target.value)}
              required
            />
          </label>
        </div>
        <InlineError message={error} />
        <button type="submit" className="btn btn-primary btn-block" disabled={busy}>
          {busy ? "Creating account…" : "Create admin account"}
        </button>
      </form>
    </div>
  );
}
