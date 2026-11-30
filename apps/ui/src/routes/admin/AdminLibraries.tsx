import type { Library, LibraryActivity, LibraryKind } from "@nitrate/api-client";
import { useEffect, useState, type FormEvent } from "react";
import { useSearch } from "wouter";
import { ConfirmDialog, Dialog } from "../../components/Dialog";
import { ErrorState, InlineError, Loading, Spinner } from "../../components/States";
import { api, call, errorMessage, useApi } from "../../lib/api";
import { formatDateTime } from "../../lib/format";
import { useSession } from "../../lib/session";
import { FolderPicker } from "./FolderPicker";

const PHASES: Record<string, string> = {
  scanning: "Scanning folders",
  probing: "Analysing files",
  metadata: "Fetching metadata",
  keyframes: "Indexing keyframes",
};

/** Polls scan activity: every 2 s while something runs or is queued, every 15 s otherwise. */
function useActivity(onFinished: () => void) {
  const [activity, setActivity] = useState<LibraryActivity | null>(null);
  const [kick, setKick] = useState(0);
  const busy = !!activity && (!!activity.running || activity.queued.length > 0);

  useEffect(() => {
    let cancelled = false;
    let timer = 0;
    // After a poke (scan just requested), treat the first idle poll as "finished" too:
    // small scans can complete before the first poll sees them running.
    let wasBusy = kick > 0;
    const poll = async () => {
      try {
        const a = await call(api.GET("/api/v1/libraries/activity"));
        if (cancelled) return;
        setActivity(a);
        const nowBusy = !!a.running || a.queued.length > 0;
        if (wasBusy && !nowBusy) onFinished();
        wasBusy = nowBusy;
        timer = window.setTimeout(poll, nowBusy ? 2000 : 15000);
      } catch {
        if (!cancelled) timer = window.setTimeout(poll, 5000);
      }
    };
    void poll();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kick]);

  return { activity, busy, poke: () => setKick((n) => n + 1) };
}

export function AdminLibraries() {
  const session = useSession();
  const search = useSearch();
  const params = new URLSearchParams(search);
  const welcome = params.get("welcome") === "1";
  const libs = useApi((signal) => call(api.GET("/api/v1/libraries", { signal })), []);
  const [adding, setAdding] = useState(welcome || params.get("add") === "1");
  const [editing, setEditing] = useState<Library | null>(null);
  const [deleting, setDeleting] = useState<Library | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const changed = () => {
    libs.reload();
    session.reloadLibraries();
  };
  const { activity, poke } = useActivity(changed);

  const scan = async (lib: Library, refreshMetadata: boolean) => {
    setActionError(null);
    try {
      await call(
        api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id: lib.id }, query: { refreshMetadata } } }),
      );
      poke();
    } catch (e) {
      setActionError(errorMessage(e));
    }
  };
  const scanAll = async () => {
    setActionError(null);
    try {
      await call(api.POST("/api/v1/libraries/scan"));
      poke();
    } catch (e) {
      setActionError(errorMessage(e));
    }
  };
  const remove = async () => {
    if (!deleting) return;
    setDeleteError(null);
    try {
      await call(api.DELETE("/api/v1/libraries/{id}", { params: { path: { id: deleting.id } } }));
      setDeleting(null);
      changed();
    } catch (e) {
      setDeleteError(errorMessage(e));
    }
  };

  const list = libs.data ?? [];
  const nameOf = (id: number) => list.find((l) => l.id === id)?.name ?? `Library ${id}`;

  return (
    <section aria-labelledby="libs-title">
      <div className="section-head">
        <h2 id="libs-title">Libraries</h2>
        <div className="actions">
          {list.length > 0 && (
            <button type="button" className="btn btn-ghost" onClick={scanAll}>
              Scan all
            </button>
          )}
          {!adding && (
            <button type="button" className="btn btn-primary" onClick={() => setAdding(true)}>
              + Add library
            </button>
          )}
        </div>
      </div>

      {welcome && list.length === 0 && (
        <div className="notice">
          <strong>Your admin account is ready.</strong> Next, add your first library: give it a name, pick
          whether it holds movies or TV shows, and choose the folders where those files live on the server.
        </div>
      )}

      <ActivityBar activity={activity} nameOf={nameOf} />
      <InlineError message={actionError} />

      {adding && (
        <AddLibraryForm
          onCancel={() => setAdding(false)}
          onCreated={() => {
            setAdding(false);
            changed();
            poke();
          }}
        />
      )}

      {libs.error && !libs.data ? (
        <ErrorState message={libs.error} onRetry={libs.reload} />
      ) : !libs.data ? (
        <Loading />
      ) : list.length === 0 ? (
        !adding && <p className="muted">No libraries yet.</p>
      ) : (
        <ul className="admin-list">
          {list.map((lib) => {
            const running = activity?.running?.libraryId === lib.id;
            const queued = activity?.queued.includes(lib.id) ?? false;
            return (
              <li key={lib.id} className="admin-card">
                <div className="admin-card-main">
                  <h3>
                    {lib.name} <span className="pill">{lib.kind === "movies" ? "Movies" : "TV shows"}</span>
                    {running && <span className="pill pill-accent">Scanning</span>}
                    {queued && <span className="pill">Queued</span>}
                  </h3>
                  <ul className="plain mono paths">
                    {(lib.paths ?? []).map((p) => (
                      <li key={p}>{p}</li>
                    ))}
                  </ul>
                  <p className="muted small">Last scan: {formatDateTime(lib.lastScanAt)}</p>
                </div>
                <div className="admin-card-actions">
                  <button type="button" className="btn btn-ghost btn-sm" onClick={() => scan(lib, false)} disabled={running || queued}>
                    Scan
                  </button>
                  <button type="button" className="btn btn-ghost btn-sm" onClick={() => scan(lib, true)} disabled={running || queued}>
                    Refresh metadata
                  </button>
                  <button type="button" className="btn btn-ghost btn-sm" onClick={() => setEditing(lib)}>
                    Edit
                  </button>
                  <button
                    type="button"
                    className="btn btn-danger-ghost btn-sm"
                    onClick={() => {
                      setDeleteError(null);
                      setDeleting(lib);
                    }}
                  >
                    Delete
                  </button>
                </div>
              </li>
            );
          })}
        </ul>
      )}

      {editing && (
        <EditLibraryDialog
          library={editing}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            changed();
            poke();
          }}
        />
      )}
      {deleting && (
        <ConfirmDialog
          title={`Delete “${deleting.name}”?`}
          message={
            <p>
              The library and its watch history are removed from Nitrate. Your media files on disk are not touched.
            </p>
          }
          error={deleteError}
          onConfirm={remove}
          onClose={() => setDeleting(null)}
        />
      )}
    </section>
  );
}

function ActivityBar({ activity, nameOf }: { activity: LibraryActivity | null; nameOf: (id: number) => string }) {
  const running = activity?.running;
  if (!running && !activity?.queued.length) return null;
  const pct = running && running.total > 0 ? Math.round((running.done / running.total) * 100) : null;
  return (
    <div className="activity" role="status" aria-live="polite">
      <Spinner small />
      <div className="activity-text">
        {running ? (
          <>
            <strong>{nameOf(running.libraryId)}</strong>: {PHASES[running.phase] ?? running.phase}
            {running.total > 0 && (
              <span className="muted">
                {" "}
                {running.done} / {running.total}
              </span>
            )}
          </>
        ) : (
          <span>Waiting to scan…</span>
        )}
        {activity && activity.queued.length > 0 && (
          <span className="muted"> · {activity.queued.length} queued</span>
        )}
        {pct !== null && (
          <div className="progress activity-progress">
            <div className="progress-fill" style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>
    </div>
  );
}

function PathsEditor({ paths, onChange }: { paths: string[]; onChange: (paths: string[]) => void }) {
  const [picking, setPicking] = useState<number | null>(null);
  return (
    <fieldset className="field paths-editor">
      <legend>Folders</legend>
      <small className="muted">Absolute paths as the server sees them (inside the container, if you use Docker).</small>
      {paths.map((p, i) => (
        <div key={i} className="path-row">
          <input
            className="mono"
            value={p}
            placeholder="/media/movies"
            aria-label={`Folder ${i + 1}`}
            spellCheck={false}
            autoCapitalize="none"
            onChange={(e) => onChange(paths.map((x, j) => (j === i ? e.target.value : x)))}
          />
          <button type="button" className="btn btn-ghost" onClick={() => setPicking(i)}>
            Browse…
          </button>
          {paths.length > 1 && (
            <button
              type="button"
              className="btn-icon"
              aria-label={`Remove folder ${i + 1}`}
              onClick={() => onChange(paths.filter((_, j) => j !== i))}
            >
              ✕
            </button>
          )}
        </div>
      ))}
      <div>
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => onChange([...paths, ""])}>
          + Add another folder
        </button>
      </div>
      {picking !== null && (
        <FolderPicker
          initialPath={paths[picking] || undefined}
          onClose={() => setPicking(null)}
          onPick={(path) => {
            onChange(paths.map((x, j) => (j === picking ? path : x)));
            setPicking(null);
          }}
        />
      )}
    </fieldset>
  );
}

function AddLibraryForm({ onCreated, onCancel }: { onCreated: () => void; onCancel: () => void }) {
  const [name, setName] = useState("");
  const [kind, setKind] = useState<LibraryKind>("movies");
  const [paths, setPaths] = useState<string[]>([""]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const clean = paths.map((p) => p.trim()).filter(Boolean);
    if (clean.length === 0) return setError("Add at least one folder.");
    setBusy(true);
    setError(null);
    try {
      await call(api.POST("/api/v1/libraries", { body: { name: name.trim(), kind, paths: clean } }));
      onCreated();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="panel form" onSubmit={submit} aria-labelledby="add-lib-title">
      <h3 id="add-lib-title">Add library</h3>
      <div className="field-row">
        <label className="field">
          <span>Name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Movies" required autoFocus />
        </label>
        <fieldset className="field">
          <legend>Contains</legend>
          <div className="radio-row">
            <label className="radio">
              <input type="radio" name="kind" checked={kind === "movies"} onChange={() => setKind("movies")} /> Movies
            </label>
            <label className="radio">
              <input type="radio" name="kind" checked={kind === "shows"} onChange={() => setKind("shows")} /> TV shows
            </label>
          </div>
        </fieldset>
      </div>
      <PathsEditor paths={paths} onChange={setPaths} />
      <InlineError message={error} />
      <div className="dialog-actions">
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          Cancel
        </button>
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {busy ? "Adding…" : "Add library and scan"}
        </button>
      </div>
    </form>
  );
}

function EditLibraryDialog({
  library,
  onClose,
  onSaved,
}: {
  library: Library;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [name, setName] = useState(library.name);
  const [paths, setPaths] = useState<string[]>(library.paths?.length ? library.paths : [""]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const clean = paths.map((p) => p.trim()).filter(Boolean);
    if (clean.length === 0) return setError("Add at least one folder.");
    setBusy(true);
    setError(null);
    try {
      await call(
        api.PATCH("/api/v1/libraries/{id}", {
          params: { path: { id: library.id } },
          body: { name: name.trim(), paths: clean },
        }),
      );
      onSaved();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog title={`Edit ${library.name}`} onClose={onClose} wide>
      <form className="form" onSubmit={submit}>
        <label className="field">
          <span>Name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} required />
        </label>
        <p className="muted small">Kind: {library.kind === "movies" ? "Movies" : "TV shows"} (can't be changed)</p>
        <PathsEditor paths={paths} onChange={setPaths} />
        <InlineError message={error} />
        <div className="dialog-actions">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Save"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
