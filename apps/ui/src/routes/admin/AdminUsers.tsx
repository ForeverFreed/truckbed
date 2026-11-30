import type { Role, User } from "@nitrate/api-client";
import { useState, type FormEvent } from "react";
import { ConfirmDialog, Dialog } from "../../components/Dialog";
import { ErrorState, InlineError, Loading } from "../../components/States";
import { ApiError, api, call, errorMessage, useApi } from "../../lib/api";
import { formatDateTime, pluralize } from "../../lib/format";
import { useSession } from "../../lib/session";

export function AdminUsers() {
  const { user: me } = useSession();
  const users = useApi((signal) => call(api.GET("/api/v1/users", { signal })), []);
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<User | null>(null);
  const [deleting, setDeleting] = useState<User | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const remove = async () => {
    if (!deleting) return;
    setDeleteError(null);
    try {
      await call(api.DELETE("/api/v1/users/{id}", { params: { path: { id: deleting.id } } }));
      setDeleting(null);
      users.reload();
    } catch (e) {
      setDeleteError(
        e instanceof ApiError && e.status === 409 ? `${e.message}. You can't delete yourself or the last admin.` : errorMessage(e),
      );
    }
  };

  return (
    <section aria-labelledby="users-title">
      <div className="section-head">
        <h2 id="users-title">Users</h2>
        <button type="button" className="btn btn-primary" onClick={() => setCreating(true)}>
          + Add user
        </button>
      </div>
      {users.error && !users.data ? (
        <ErrorState message={users.error} onRetry={users.reload} />
      ) : !users.data ? (
        <Loading />
      ) : (
        <ul className="admin-list">
          {users.data.map((u) => (
            <li key={u.id} className="admin-card">
              <div className="admin-card-main">
                <h3>
                  {u.displayName || u.username}
                  {u.id === me.id && <span className="pill pill-accent">You</span>}
                  <span className="pill">{u.role === "admin" ? "Admin" : "User"}</span>
                  {u.disabled && <span className="pill pill-danger">Disabled</span>}
                </h3>
                <p className="muted small">
                  @{u.username} · {u.role === "admin" || u.allLibraries ? "All libraries" : pluralize(u.libraryIds.length, "library", "libraries")} · Created{" "}
                  {formatDateTime(u.createdAt)}
                </p>
              </div>
              <div className="admin-card-actions">
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => setEditing(u)}>
                  Edit
                </button>
                <button
                  type="button"
                  className="btn btn-danger-ghost btn-sm"
                  disabled={u.id === me.id}
                  title={u.id === me.id ? "You can't delete your own account" : undefined}
                  onClick={() => {
                    setDeleteError(null);
                    setDeleting(u);
                  }}
                >
                  Delete
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {creating && (
        <UserDialog
          onClose={() => setCreating(false)}
          onSaved={() => {
            setCreating(false);
            users.reload();
          }}
        />
      )}
      {editing && (
        <UserDialog
          user={editing}
          isSelf={editing.id === me.id}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            users.reload();
          }}
        />
      )}
      {deleting && (
        <ConfirmDialog
          title={`Delete ${deleting.displayName || deleting.username}?`}
          message={<p>Their account, sessions and watch history are removed. This can't be undone.</p>}
          error={deleteError}
          onConfirm={remove}
          onClose={() => setDeleting(null)}
        />
      )}
    </section>
  );
}

function UserDialog({
  user,
  isSelf,
  onClose,
  onSaved,
}: {
  user?: User;
  isSelf?: boolean;
  onClose: () => void;
  onSaved: () => void;
}) {
  const { libraries } = useSession();
  const [username, setUsername] = useState(user?.username ?? "");
  const [displayName, setDisplayName] = useState(user?.displayName ?? "");
  const [role, setRole] = useState<Role>(user?.role ?? "user");
  const [allLibraries, setAllLibraries] = useState(user?.allLibraries ?? true);
  const [libraryIds, setLibraryIds] = useState<number[]>(user?.libraryIds ?? []);
  const [disabled, setDisabled] = useState(user?.disabled ?? false);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const toggleLib = (id: number) =>
    setLibraryIds((ids) => (ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if ((!user || password) && password.length < 8)
      return setError("The password must be at least 8 characters.");
    setBusy(true);
    setError(null);
    try {
      if (user) {
        await call(
          api.PATCH("/api/v1/users/{id}", {
            params: { path: { id: user.id } },
            body: {
              displayName: displayName.trim(),
              role,
              allLibraries,
              libraryIds,
              disabled,
              password: password || null,
            },
          }),
        );
      } else {
        await call(
          api.POST("/api/v1/users", {
            body: {
              username: username.trim(),
              password,
              displayName: displayName.trim() || null,
              role,
              allLibraries,
              libraryIds,
            },
          }),
        );
      }
      onSaved();
    } catch (err) {
      setError(
        err instanceof ApiError && err.status === 409 && !user
          ? "That username is already taken."
          : errorMessage(err),
      );
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog title={user ? `Edit ${user.displayName || user.username}` : "Add user"} onClose={onClose} wide>
      <form className="form" onSubmit={submit}>
        <div className="field-row">
          <label className="field">
            <span>Username</span>
            <input
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              required
              disabled={!!user}
              data-autofocus={!user || undefined}
            />
          </label>
          <label className="field">
            <span>Display name</span>
            <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} data-autofocus={!!user || undefined} />
          </label>
        </div>
        <label className="field">
          <span>{user ? "Reset password" : "Password"}</span>
          <input
            type="password"
            autoComplete="new-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required={!user}
            minLength={8}
            placeholder={user ? "Leave empty to keep the current password" : undefined}
          />
          <small className="muted">
            At least 8 characters.{user ? " Setting a new one signs the user out everywhere." : ""}
          </small>
        </label>
        <fieldset className="field">
          <legend>Role</legend>
          <div className="radio-row">
            <label className="radio">
              <input type="radio" name="role" checked={role === "user"} onChange={() => setRole("user")} disabled={isSelf} /> User
            </label>
            <label className="radio">
              <input type="radio" name="role" checked={role === "admin"} onChange={() => setRole("admin")} disabled={isSelf} /> Admin
            </label>
          </div>
        </fieldset>
        {role === "user" && (
          <fieldset className="field">
            <legend>Library access</legend>
            <div className="radio-row">
              <label className="radio">
                <input type="radio" name="access" checked={allLibraries} onChange={() => setAllLibraries(true)} /> All
                libraries (including future ones)
              </label>
              <label className="radio">
                <input type="radio" name="access" checked={!allLibraries} onChange={() => setAllLibraries(false)} /> Only
                selected libraries
              </label>
            </div>
            {!allLibraries && (
              <div className="checklist">
                {libraries.length === 0 && <p className="muted small">There are no libraries yet.</p>}
                {libraries.map((lib) => (
                  <label key={lib.id} className="radio">
                    <input type="checkbox" checked={libraryIds.includes(lib.id)} onChange={() => toggleLib(lib.id)} />{" "}
                    {lib.name}
                  </label>
                ))}
              </div>
            )}
          </fieldset>
        )}
        {user && !isSelf && (
          <label className="radio">
            <input type="checkbox" checked={disabled} onChange={(e) => setDisabled(e.target.checked)} /> Disable this
            account (they can't sign in)
          </label>
        )}
        {user && <p className="muted small">Created {formatDateTime(user.createdAt)}</p>}
        <InlineError message={error} />
        <div className="dialog-actions">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : user ? "Save" : "Create user"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
