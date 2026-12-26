import { QueryClient, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { BrowserRouter, Navigate, Outlet, Route, Routes, useLocation, useNavigate, useParams } from "react-router";
import { isApiError, setMfaSetupRequiredHandler, setUnauthorizedHandler } from "@/api/client";
import { useUiExtensions } from "@/api/extensions";
import { keys } from "@/api/keys";
import { useAppearance, useMe, useSetupStatus } from "@/api/queries";
import { AppShell } from "@/components/AppShell";
import { Optional } from "@/components/Boundary";
import { ErrorBoundary } from "@/components/ErrorBoundary";
import { Delayed } from "@/components/Skeleton";
import { ErrorState, NotFound, PermissionDenied, TopProgress } from "@/components/States";
import { useBrandSync } from "@/lib/branding";
import { sayPartMissing } from "@/lib/chunkErrors";
import { setReadsServerLog } from "@/lib/errors";
import { recordEntry } from "@/lib/historyTrail";
import { shouldRetry } from "@/lib/retry";
import { gives, useCanAny, usePlaylistsOn, UserContext } from "@/lib/session";
import { setAppearance } from "@/lib/theme";
import { Login } from "@/routes/Login";
import s from "./App.module.css";

// The shell and auth screens are in the initial bundle; every route is its own chunk.
// Toast UI (Radix Toast) also loads after first paint; the toast store keeps early messages.
// (JS budget, scripts/check-budget.mjs).
const Toaster = lazy(() => import("@/components/Toast").then((m) => ({ default: m.Toaster })));
const Home = lazy(() => import("./routes/Home").then((m) => ({ default: m.Home })));
const Setup = lazy(() => import("./routes/Setup"));
const Search = lazy(() => import("./routes/Search"));
const Libraries = lazy(() => import("./routes/Libraries"));
const Library = lazy(() => import("./routes/Library"));
const Item = lazy(() => import("./routes/Item"));
const Playlists = lazy(() => import("./routes/Playlists"));
const Playlist = lazy(() => import("./routes/Playlist"));
const PluginPage = lazy(() => import("./routes/PluginPage"));
const Player = lazy(() => import("./routes/Player"));
const MySettings = lazy(() => import("./routes/settings/MySettings"));
const ServerSettings = lazy(() => import("./routes/settings/ServerSettings"));
// Signed-out pages besides sign-in (DESIGN.md §11.1): each its own small chunk.
const Signup = lazy(() => import("./routes/auth/Signup"));
const ForgotPassword = lazy(() => import("./routes/auth/ForgotPassword"));
const ResetPassword = lazy(() => import("./routes/auth/ResetPassword"));
const VerifyEmail = lazy(() => import("./routes/auth/VerifyEmail"));
const QuickConnect = lazy(() => import("./routes/auth/QuickConnect"));
const ForcedSetup = lazy(() => import("./routes/settings/ForcedSetup"));

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // Cached data shows instantly and refreshes in the background (DESIGN.md §9).
      staleTime: 30_000,
      gcTime: 10 * 60_000,
      retry: (failures, e) => shouldRetry(failures, isApiError(e) ? e.status : undefined),
    },
  },
});

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <TopProgress />
        <HistoryTrail />
        {/* Whatever fails outside a page in the shell (below): sign-in, the player, the shell. */}
        <ErrorBoundary frame={(message) => <Centered>{message}</Centered>}>
          <Boot />
          <Optional>
            <Suspense fallback={null}>
              <Toaster />
            </Suspense>
          </Optional>
        </ErrorBoundary>
      </BrowserRouter>
    </QueryClientProvider>
  );
}

/** Notes which page each history entry shows (`@/lib/historyTrail`), the player's included. */
function HistoryTrail() {
  const { pathname, search } = useLocation();
  useEffect(() => recordEntry(pathname + search), [pathname, search]);
  return null;
}

/** Setup → sign in → app. */
function Boot() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const setup = useSetupStatus();
  const ready = setup.data?.setupRequired === false;
  const me = useMe(ready);
  // The theme: the server's while signed out, the user's own where their role allows one.
  const appearance = useAppearance().data;
  useEffect(() => {
    if (appearance) setAppearance(appearance);
  }, [appearance]);
  // The server's name in the browser tab, signed in or out.
  useBrandSync();

  useEffect(() => {
    // The answer to who is signed in decides what shows, not the request that was refused.
    const askAgain = () => void qc.invalidateQueries({ queryKey: keys.me });
    // The session may have ended (expired, revoked, signed out elsewhere).
    setUnauthorizedHandler(askAgain);
    // The server now wants a second sign-in step from this user: `me` says so, and the app
    // switches to the setup screen.
    setMfaSetupRequiredHandler(askAgain);
  }, [qc]);

  const signedIn = Boolean(me.data && !me.data.mfaSetupRequired);
  const scripts = <PluginScripts signedIn={signedIn} />;

  // Data before errors, here and for `me`: a failed refetch keeps the data and sets `error` too,
  // and must not take the running app away (DESIGN.md §9).
  if (!setup.data)
    return setup.error ? (
      <Centered><ErrorState error={setup.error} onRetry={() => void setup.refetch()} page /></Centered>
    ) : (
      <Delayed><Centered /></Delayed>
    );
  if (setup.data.setupRequired)
    return (
      <Suspense fallback={null}>
        <Setup onDone={() => void navigate("/admin/libraries?welcome=1", { replace: true })} />
      </Suspense>
    );
  // Not known yet who is signed in: the first ask, and the one after signing out. Any other keeps
  // the last answer, and with it the page, until a new answer changes it (DESIGN.md §9).
  if (me.data === undefined)
    return me.error ? (
      <Centered><ErrorState error={me.error} onRetry={() => void me.refetch()} page /></Centered>
    ) : (
      <Delayed><Centered /></Delayed>
    );
  if (me.data === null)
    return (
      <>
        {scripts}
        <SignedOut />
      </>
    );
  if (me.data.mfaSetupRequired)
    return (
      <>
        {scripts}
        <Suspense fallback={null}>
          <ForcedSetup user={me.data} />
        </Suspense>
      </>
    );
  return (
    <>
      {scripts}
      <SignedIn user={me.data} />
    </>
  );
}

/** Whether the script loader has run this page load: after that it also hears of an empty list. */
let scriptsLoaded = false;
/** Whether the viewer was told that the loader is missing: once per page load, not once per list. */
let saidMissing = false;

/**
 * Plugin scripts (`docs/plugins.md`, Scripts): the loader (`@/plugins/scripts`, its own chunk)
 * comes only when the server lists scripts for the signed-in account. Once it has run, it is
 * told of every change, an empty list and signing out included, so it can reload the page.
 * Where its code can't be loaded any more, no script has run: the viewer is told, and the next
 * change of the list tries again.
 */
function PluginScripts({ signedIn }: { signedIn: boolean }) {
  const list = useUiExtensions(signedIn).data;
  // Nothing to say while the signed-in account's list is still on its way.
  const scripts = !signedIn ? [] : list ? list.plugins.flatMap((p) => p.scripts.map((s) => ({ plugin: p.id, route: s.route }))) : null;
  const key = scripts && JSON.stringify(scripts);
  useEffect(() => {
    if (key === null) return;
    const wanted = JSON.parse(key) as { plugin: string; route: string }[];
    if (wanted.length === 0 && !scriptsLoaded) return;
    scriptsLoaded = true;
    import("@/plugins/scripts").then(
      (m) => m.syncScripts(wanted),
      () => {
        scriptsLoaded = false;
        if (saidMissing) return;
        saidMissing = true;
        sayPartMissing();
      },
    );
  }, [key]);
  return null;
}

/** Signed out: sign-in, and the pages links and buttons on it lead to. */
function SignedOut() {
  return (
    <Suspense fallback={null}>
      <Routes>
        <Route path="/signup" element={<Signup />} />
        <Route path="/forgot-password" element={<ForgotPassword />} />
        <Route path="/reset-password" element={<ResetPassword />} />
        <Route path="/verify-email" element={<VerifyEmail />} />
        <Route path="/quick-connect" element={<QuickConnect />} />
        {/* Any other address: sign in, then the app opens that page. */}
        <Route path="*" element={<Login />} />
      </Routes>
    </Suspense>
  );
}

function Centered({ children }: { children?: ReactNode }) {
  return <div className={s.centered}>{children}</div>;
}

function SignedIn({ user }: { user: NonNullable<ReturnType<typeof useMe>["data"]> }) {
  const readsLog = gives(user, "logs");
  useEffect(() => {
    setReadsServerLog(readsLog);
    return () => setReadsServerLog(false);
  }, [readsLog]);
  return (
    <UserContext.Provider value={user}>
      <Routes>
        {/* Signed-out pages: a signed-in visitor goes home, except for email links. */}
        <Route path="/signup" element={<Navigate to="/" replace />} />
        <Route path="/forgot-password" element={<Navigate to="/" replace />} />
        <Route path="/quick-connect" element={<Navigate to="/" replace />} />
        <Route
          path="/verify-email"
          element={
            <Suspense fallback={null}>
              <VerifyEmail signedInAlready />
            </Suspense>
          }
        />
        <Route
          path="/reset-password"
          element={
            <Suspense fallback={null}>
              <ResetPassword />
            </Suspense>
          }
        />
        <Route
          path="/play/:id"
          element={
            <Suspense fallback={<div className={s.playerFallback} />}>
              <Keyed>{(id) => <Player key={id} id={id} />}</Keyed>
            </Suspense>
          }
        />
        <Route
          element={
            <AppShell>
              {/* Inside the shell, so the way to other pages stays (DESIGN.md §9). */}
              <ErrorBoundary>
                <Suspense fallback={null}>
                  <Outlet />
                </Suspense>
              </ErrorBoundary>
            </AppShell>
          }
        >
          <Route index element={<Home />} />
          <Route path="search" element={<Search />} />
          <Route path="libraries" element={<Libraries />} />
          <Route path="library/:id" element={<Keyed>{(id) => <Library key={id} id={id} />}</Keyed>} />
          <Route path="item/:id" element={<Keyed>{(id) => <Item key={id} id={id} />}</Keyed>} />
          <Route path="playlists" element={<PlaylistsArea><Playlists /></PlaylistsArea>} />
          <Route path="playlist/:id" element={<PlaylistsArea><Keyed>{(id) => <Playlist key={id} id={id} />}</Keyed></PlaylistsArea>} />
          <Route path="plugin/:pluginId/:pageId" element={<PluginPage />} />
          {/* My settings and Server (DESIGN.md §11); each picks its page from `:page`. */}
          <Route path="settings/:page?" element={<MySettings />} />
          <Route path="profile" element={<Navigate to="/settings" replace />} />
          <Route path="admin" element={<ServerArea />}>
            <Route path="settings" element={<Navigate to="/admin/general" replace />} />
            <Route path=":page?" element={<ServerSettings />} />
            <Route path=":page/:sub" element={<ServerSettings />} />
          </Route>
          <Route path="*" element={<PageNotFound />} />
        </Route>
      </Routes>
    </UserContext.Provider>
  );
}

/** Passes the numeric `:id` route param; anything else is a 404. */
function Keyed({ children }: { children: (id: number) => ReactNode }) {
  const { id } = useParams();
  const n = Number(id);
  if (!Number.isInteger(n) || n <= 0) return <PageNotFound />;
  return <>{children(n)}</>;
}

/**
 * The Server area exists for users whose role manages something; for everyone else a deep link
 * says so plainly (DESIGN.md §2.4, §17). The area itself leaves out the pages a role doesn't open.
 */
function ServerArea() {
  return useCanAny() ? <Outlet /> : <PermissionDenied />;
}

/** Playlists are there for a role that has them; a deep link from any other says so (DESIGN.md §2.4). */
function PlaylistsArea({ children }: { children: ReactNode }) {
  return usePlaylistsOn() ? <>{children}</> : <PermissionDenied />;
}

function PageNotFound() {
  const { t } = useTranslation();
  return <NotFound title={t("states.pageNotFoundTitle")} body={t("states.pageNotFoundBody")} />;
}