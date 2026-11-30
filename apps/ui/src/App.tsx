import type { Library, User } from "@nitrate/api-client";
import { lazy, Suspense, useEffect, useState } from "react";
import { Redirect, Route, Switch, useLocation } from "wouter";
import { Shell } from "./components/Shell";
import { ErrorState, Loading } from "./components/States";
import { ApiError, api, call, errorMessage, setUnauthorizedHandler } from "./lib/api";
import { SessionContext, type Session } from "./lib/session";
import { Home } from "./routes/Home";
import { Login } from "./routes/Login";
import { Setup } from "./routes/Setup";

// Only the shell, auth screens and Home are in the initial bundle; everything else is
// split into route chunks (JS budget, scripts/check-budget.mjs).
const LibraryPage = lazy(() => import("./routes/LibraryPage"));
const ItemPage = lazy(() => import("./routes/ItemPage"));
const Player = lazy(() => import("./routes/Player"));
const Admin = lazy(() => import("./routes/admin/Admin"));

type Boot =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "setup" }
  | { kind: "login" }
  | { kind: "ready"; user: User };

export function App() {
  const [boot, setBoot] = useState<Boot>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [, navigate] = useLocation();

  useEffect(() => {
    setUnauthorizedHandler(() => setBoot({ kind: "login" }));
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const setup = await call(api.GET("/api/v1/setup"));
        if (cancelled) return;
        if (setup.setupRequired) {
          setBoot({ kind: "setup" });
          return;
        }
        const user = await call(api.GET("/api/v1/auth/me"));
        if (!cancelled) setBoot({ kind: "ready", user });
      } catch (e) {
        if (cancelled) return;
        if (e instanceof ApiError && e.status === 401) setBoot({ kind: "login" });
        else setBoot({ kind: "error", message: errorMessage(e) });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [attempt]);

  switch (boot.kind) {
    case "loading":
      return <Loading fullscreen label="Connecting to server…" />;
    case "error":
      return (
        <div className="center-screen">
          <ErrorState message={`Can't reach the server: ${boot.message}`} onRetry={() => setAttempt((n) => n + 1)} />
        </div>
      );
    case "setup":
      return (
        <Setup
          onDone={(user) => {
            setBoot({ kind: "ready", user });
            navigate("/admin/libraries?welcome=1");
          }}
        />
      );
    case "login":
      return <Login onDone={(user) => setBoot({ kind: "ready", user })} />;
    case "ready":
      return (
        <SignedIn
          user={boot.user}
          onSignedOut={() => {
            setBoot({ kind: "login" });
            navigate("/");
          }}
        />
      );
  }
}

function SignedIn({
  user,
  onSignedOut,
}: {
  user: User;
  onSignedOut: () => void;
}) {
  const [libraries, setLibraries] = useState<Library[]>([]);
  const [librariesLoaded, setLibrariesLoaded] = useState(false);
  const [libsNonce, setLibsNonce] = useState(0);

  useEffect(() => {
    let cancelled = false;
    call(api.GET("/api/v1/libraries")).then(
      (libs) => {
        if (cancelled) return;
        setLibraries(libs);
        setLibrariesLoaded(true);
      },
      () => {
        if (!cancelled) setLibrariesLoaded(true);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [libsNonce]);

  const session: Session = {
    user,
    libraries,
    reloadLibraries: () => setLibsNonce((n) => n + 1),
    signOut: () => {
      void api.POST("/api/v1/auth/logout").finally(onSignedOut);
    },
  };

  if (!librariesLoaded) return <Loading fullscreen />;

  return (
    <SessionContext.Provider value={session}>
      <Suspense fallback={<Loading fullscreen />}>
        <Switch>
          <Route path="/play/:id">{(p) => <Player key={p.id} id={Number(p.id)} />}</Route>
          <Route>
            <Shell>
              <Suspense fallback={<Loading />}>
                <Switch>
                  <Route path="/" component={Home} />
                  <Route path="/library/:id">{(p) => <LibraryPage key={p.id} id={Number(p.id)} />}</Route>
                  <Route path="/item/:id">{(p) => <ItemPage key={p.id} id={Number(p.id)} />}</Route>
                  <Route path="/admin" nest>
                    {user.role === "admin" ? <Admin /> : <Redirect to="~/" />}
                  </Route>
                  <Route>
                    <ErrorState title="Page not found" message="There's nothing at this address." />
                  </Route>
                </Switch>
              </Suspense>
            </Shell>
          </Route>
        </Switch>
      </Suspense>
    </SessionContext.Provider>
  );
}
