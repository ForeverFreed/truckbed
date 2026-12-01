import { QueryClient, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { BrowserRouter, Navigate, Outlet, Route, Routes, useNavigate, useParams } from "react-router";
import { isApiError, setUnauthorizedHandler } from "@/api/client";
import { signedOut, useMe, useSetupStatus } from "@/api/queries";
import { AppShell } from "@/components/AppShell";
import { Delayed } from "@/components/Skeleton";
import { ErrorState, NotFound, PermissionDenied, TopProgress } from "@/components/States";
import { TooltipProvider } from "@/components/Tooltip";
import { useIsAdmin, UserContext } from "@/lib/session";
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
const Profile = lazy(() => import("./routes/Profile"));
const Player = lazy(() => import("./routes/Player"));
const AdminLibraries = lazy(() => import("./routes/admin/AdminLibraries"));
const AdminUsers = lazy(() => import("./routes/admin/AdminUsers"));
const AdminSettings = lazy(() => import("./routes/admin/AdminSettings"));

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // Cached data shows instantly and refreshes in the background (DESIGN.md §9).
      staleTime: 30_000,
      gcTime: 10 * 60_000,
      retry: (count, e) => !isApiError(e) || (e.status >= 500 && count < 2),
      refetchOnWindowFocus: true,
    },
  },
});

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <BrowserRouter>
          <TopProgress />
          <Boot />
        </BrowserRouter>
        <Suspense fallback={null}>
          <Toaster />
        </Suspense>
      </TooltipProvider>
    </QueryClientProvider>
  );
}

/** Setup → sign in → app. */
function Boot() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const setup = useSetupStatus();
  const ready = setup.data?.setupRequired === false;
  const me = useMe(ready);

  useEffect(() => {
    // The session ended (expired, revoked, signed out elsewhere): drop user data, ask again.
    setUnauthorizedHandler(() => signedOut(qc));
  }, [qc]);

  if (setup.error) return <Centered><ErrorState error={setup.error} onRetry={() => void setup.refetch()} page /></Centered>;
  if (!setup.data) return <Delayed><Centered /></Delayed>;
  if (setup.data.setupRequired)
    return (
      <Suspense fallback={null}>
        <Setup onDone={() => void navigate("/admin/libraries?welcome=1", { replace: true })} />
      </Suspense>
    );
  if (me.data) return <SignedIn user={me.data} />;
  if (me.error && !isApiError(me.error, 401))
    return <Centered><ErrorState error={me.error} onRetry={() => void me.refetch()} page /></Centered>;
  if (me.error) return <Login />;
  return null;
}

function Centered({ children }: { children?: ReactNode }) {
  return <div className={s.centered}>{children}</div>;
}

function SignedIn({ user }: { user: NonNullable<ReturnType<typeof useMe>["data"]> }) {
  return (
    <UserContext.Provider value={user}>
      <Routes>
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
              <Suspense fallback={null}>
                <Outlet />
              </Suspense>
            </AppShell>
          }
        >
          <Route index element={<Home />} />
          <Route path="search" element={<Search />} />
          <Route path="libraries" element={<Libraries />} />
          <Route path="library/:id" element={<Keyed>{(id) => <Library key={id} id={id} />}</Keyed>} />
          <Route path="item/:id" element={<Keyed>{(id) => <Item key={id} id={id} />}</Keyed>} />
          <Route path="profile" element={<Profile />} />
          <Route path="admin" element={<AdminOnly />}>
            <Route index element={<Navigate to="libraries" replace />} />
            <Route path="libraries" element={<AdminLibraries />} />
            <Route path="users" element={<AdminUsers />} />
            <Route path="settings" element={<AdminSettings />} />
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

/** Admin pages are absent for everyone else; a deep link says so plainly (DESIGN.md §2.4, §17). */
function AdminOnly() {
  return useIsAdmin() ? <Outlet /> : <PermissionDenied />;
}

function PageNotFound() {
  const { t } = useTranslation();
  return <NotFound title={t("states.pageNotFoundTitle")} body={t("states.pageNotFoundBody")} />;
}