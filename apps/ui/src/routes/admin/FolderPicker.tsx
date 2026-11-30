import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorState, Loading } from "../../components/States";
import { api, call, useApi } from "../../lib/api";

/** Browse the server's folders (GET /system/directories) and pick one. */
export function FolderPicker({
  initialPath,
  onPick,
  onClose,
}: {
  initialPath?: string;
  onPick: (path: string) => void;
  onClose: () => void;
}) {
  const [path, setPath] = useState(initialPath ?? "");
  const [typed, setTyped] = useState(initialPath ?? "");
  const listing = useApi(
    (signal) => call(api.GET("/api/v1/system/directories", { params: { query: { path } }, signal })),
    [path],
  );
  const go = (p: string) => {
    setPath(p);
    setTyped(p);
  };
  const current = listing.data?.path ?? path;

  return (
    <Dialog title="Choose a folder" onClose={onClose} wide>
      {/* Not a <form>: this dialog is rendered inside the library form, and forms can't nest. */}
      <div className="picker-path">
        <label className="field grow">
          <span className="sr-only">Folder path</span>
          <input
            className="mono"
            value={typed}
            placeholder="/ (filesystem roots)"
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                go(typed.trim());
              }
            }}
            spellCheck={false}
            autoCapitalize="none"
          />
        </label>
        <button type="button" className="btn btn-ghost" onClick={() => go(typed.trim())}>
          Go
        </button>
      </div>
      <div className="picker-list" aria-live="polite">
        {listing.error ? (
          <ErrorState title="Can't open this folder" message={listing.error} />
        ) : listing.loading && !listing.data ? (
          <Loading />
        ) : (
          <ul className="plain">
            {listing.data?.parent !== undefined && listing.data?.parent !== null && (
              <li>
                <button type="button" className="picker-entry" onClick={() => go(listing.data?.parent ?? "")}>
                  <span aria-hidden="true">↰</span> Up one level
                </button>
              </li>
            )}
            {path !== "" && (listing.data?.parent === undefined || listing.data?.parent === null) && (
              <li>
                <button type="button" className="picker-entry" onClick={() => go("")}>
                  <span aria-hidden="true">↰</span> All drives / roots
                </button>
              </li>
            )}
            {listing.data?.directories.map((d) => (
              <li key={d.path}>
                <button type="button" className="picker-entry" onClick={() => go(d.path)}>
                  <span className="folder-icon" aria-hidden="true" /> {d.name}
                </button>
              </li>
            ))}
            {listing.data && listing.data.directories.length === 0 && (
              <li className="muted picker-empty">No subfolders here.</li>
            )}
          </ul>
        )}
      </div>
      <div className="dialog-actions">
        <span className="muted mono picker-current">{current || "Choose a folder"}</span>
        <button type="button" className="btn btn-ghost" onClick={onClose}>
          Cancel
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={!current || !!listing.error}
          onClick={() => onPick(current)}
        >
          Use this folder
        </button>
      </div>
    </Dialog>
  );
}
