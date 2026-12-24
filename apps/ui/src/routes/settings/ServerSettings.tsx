import type { HardwareInfo } from "@truckbed/api-client";
import { Activity, Bell, ChartColumn, Cpu, FolderCog, Gauge, Info, MonitorPlay, Network, Palette, Puzzle, ScrollText, ShieldCheck, SlidersHorizontal, Users } from "lucide-react";
import { lazy } from "react";
import { useTranslation } from "react-i18next";
import { useHardware, useSettings } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Facts } from "@/components/Facts";
import { ErrorState } from "@/components/States";
import { TestEmailButton } from "@/components/TestEmail";
import { Page } from "@/components/Page";
import { useAccess } from "@/lib/session";
import { isServerPage, serverEntries, serverPages } from "@/lib/settingsEntries";
import shared from "@/styles/shared.module.css";
import { RefreshMetadataNotice, RestartNotice } from "./Restart";
import { SettingsArea, type AreaPage } from "./SettingsArea";
import { SettingsForm } from "./SettingsForm";
import s from "./Settings.module.css";
import "@/i18n/admin";

const AdminLibraries = lazy(() => import("@/routes/admin/AdminLibraries"));
const AdminUsers = lazy(() => import("@/routes/admin/AdminUsers"));
const AdminRoles = lazy(() => import("@/routes/admin/AdminRoles"));
const AppearancePage = lazy(() => import("@/routes/admin/Appearance"));
const ActivityPage = lazy(() => import("./Activity"));
const LogsPage = lazy(() => import("./Logs"));
const AboutPage = lazy(() => import("./About"));
const PluginsPage = lazy(() => import("@/routes/admin/Plugins"));
const StatisticsPage = lazy(() => import("@/routes/admin/Statistics"));
const MetricsPage = lazy(() => import("./Metrics"));
const NotificationsPage = lazy(() => import("@/routes/admin/Notifications"));

/** A page that is its settings form and nothing else. */
const settingsPage = (id: string, title: string) => (
  <Page title={title}>
    <SettingsForm category={id} page={id} />
  </Page>
);

/**
 * The Server area (DESIGN.md §11): one page per settings category, plus the pages that manage
 * things (themes, libraries, users, roles, plugins, notification destinations) and the
 * operations pages (activity, statistics, metrics, logs, about). It shows the pages the user's
 * permissions and settings areas open (`serverPages`), each with the parts they cover; a known
 * page the role doesn't open says so. Categories the UI doesn't know yet get a page of their own
 * from the schema.
 */
export default function ServerSettings() {
  const { t } = useTranslation();
  const can = useAccess();
  const settings = useSettings();
  const known: Record<string, Pick<AreaPage, "icon" | "content" | "subpages">> = {
    general: { icon: SlidersHorizontal, content: settingsPage("general", t("server.general")) },
    // The server's theme and the custom themes; `/admin/appearance/:id` is the theme configurator.
    appearance: { icon: Palette, content: <AppearancePage />, subpages: true },
    libraries: {
      icon: FolderCog,
      content: can("manage_libraries") ? (
        <AdminLibraries>
          <SettingsForm category="libraries" page="libraries" title={t("server.librarySettings")} />
        </AdminLibraries>
      ) : (
        settingsPage("libraries", t("server.libraries"))
      ),
    },
    users: {
      icon: Users,
      content: can("manage_users") ? (
        <AdminUsers>
          <SettingsForm category="users" page="users" title={t("server.userSettings")} sectionActions={{ email: <TestEmailButton /> }} />
        </AdminUsers>
      ) : (
        <Page title={t("server.users")}>
          <SettingsForm category="users" page="users" sectionActions={{ email: <TestEmailButton /> }} />
        </Page>
      ),
    },
    roles: { icon: ShieldCheck, content: <AdminRoles /> },
    transcoding: { icon: Cpu, content: <TranscodingPage /> },
    playback: { icon: MonitorPlay, content: settingsPage("playback", t("server.playback")) },
    networking: { icon: Network, content: settingsPage("networking", t("server.networking")) },
    // The plugins and their settings; `/admin/plugins/:id` is a plugin's own page.
    plugins: can("manage_plugins")
      ? { icon: Puzzle, content: <PluginsPage />, subpages: true }
      : { icon: Puzzle, content: settingsPage("plugins", t("server.plugins")) },
    // Where the server tells its owner what happens: destinations and their events.
    notifications: { icon: Bell, content: <NotificationsPage /> },
    activity: { icon: Activity, content: <ActivityPage /> },
    // Most played and each user's totals; `/admin/statistics/:id` is one user's history.
    statistics: { icon: ChartColumn, content: <StatisticsPage />, subpages: true },
    // CPU, memory, graphics card and network use over time, then the metrics settings.
    metrics: { icon: Gauge, content: <MetricsPage /> },
    logs: { icon: ScrollText, content: <LogsPage /> },
    about: { icon: Info, content: <AboutPage /> },
  };
  const pages: AreaPage[] = serverPages(t, settings.data, can).map((p) => ({ ...p, ...(known[p.id] ?? { icon: Puzzle, content: settingsPage(p.id, p.label) }) }));
  const entries = serverEntries(t, settings.data, can);
  return (
    <SettingsArea
      title={t("nav.server")}
      backLabel={t("nav.serverSettings")}
      parent={{ to: "/settings", label: t("nav.mySettings") }}
      base="/admin"
      pages={pages}
      entries={entries}
      loading={can("any_area") && settings.isPending}
      failed={settings.error && !settings.data ? <ErrorState error={settings.error} onRetry={() => void settings.refetch()} /> : undefined}
      denied={isServerPage}
      notice={
        can("any_area") && (
          <>
            <RestartNotice />
            <RefreshMetadataNotice />
          </>
        )
      }
    />
  );
}

function TranscodingPage() {
  const { t } = useTranslation();
  const hardware = useHardware();
  return (
    <Page title={t("server.transcoding")}>
      {hardware.data && <HardwarePanel info={hardware.data} />}
      <SettingsForm
        category="transcoding"
        page="transcoding"
        renderNodes={hardware.data?.renderNodes ?? []}
        hardware={hardware.data ?? (hardware.isPending ? "loading" : undefined)}
      />
    </Page>
  );
}

function HardwarePanel({ info }: { info: HardwareInfo }) {
  const { t } = useTranslation();
  const gpu = info.encoder !== "software";
  return (
    <section className={s.hardware} aria-labelledby="hw-title">
      <h2 id="hw-title" className={s.hardwareTitle}>
        {t("admin.settings.hardwareTitle")}
      </h2>
      <p>{gpu ? t("admin.settings.usingGpu", { api: info.encoder.toUpperCase(), device: info.device ?? "" }) : t("admin.settings.usingCpu")}</p>
      {info.problem && (
        <p className={shared.mutedSmall}>
          <Badge tone="warning">{t("admin.settings.gpuNotUsed")}</Badge> {info.problem}
        </p>
      )}
      {info.gpu && (
        <Facts mono>
          <dt>{t("admin.settings.driver")}</dt>
          <dd>{info.gpu.driver}</dd>
          <dt>{t("admin.settings.toneMapping")}</dt>
          <dd>{info.gpu.tonemap ? t("admin.settings.toneMapGpu") : gpu ? t("admin.settings.toneMapCpu") : t("admin.settings.toneMapCpuOnly")}</dd>
        </Facts>
      )}
      {!gpu && info.renderNodes.length === 0 && <p className={shared.mutedSmall}>{t("admin.settings.noGpuHint")}</p>}
    </section>
  );
}
