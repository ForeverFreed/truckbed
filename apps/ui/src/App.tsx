import { useEffect, useState } from "react";
import type { ServerInfo } from "@myflix/api-client";
import { api } from "./api";

type Status =
  | { kind: "loading" }
  | { kind: "ok"; info: ServerInfo }
  | { kind: "error"; message: string };

export function App() {
  const [status, setStatus] = useState<Status>({ kind: "loading" });

  useEffect(() => {
    let cancelled = false;
    api
      .GET("/api/v1/system/info")
      .then(({ data, response }) => {
        if (cancelled) return;
        if (data) setStatus({ kind: "ok", info: data });
        else setStatus({ kind: "error", message: `HTTP ${response.status}` });
      })
      .catch((e: unknown) => {
        if (!cancelled) setStatus({ kind: "error", message: String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <main className="shell">
      <header className="brand">
        <span className="brand-mark" aria-hidden="true" />
        <h1>MyFlix</h1>
      </header>
      <section className="card" aria-live="polite">
        {status.kind === "loading" && <p className="muted">Connecting to server…</p>}
        {status.kind === "error" && (
          <p className="error">Can&apos;t reach the server: {status.message}</p>
        )}
        {status.kind === "ok" && (
          <>
            <h2>{status.info.name}</h2>
            <dl className="facts">
              <dt>Version</dt>
              <dd>{status.info.version}</dd>
              <dt>API</dt>
              <dd>v{status.info.apiVersion}</dd>
              <dt>Platform</dt>
              <dd>
                {status.info.os} / {status.info.arch}
              </dd>
            </dl>
          </>
        )}
      </section>
    </main>
  );
}
