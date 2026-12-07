import type { HardwareInfo } from "@truckbed/api-client";
import { Activity, Cpu, FolderCog, Info, Network, Puzzle, ScrollText, SlidersHorizontal, Users } from "lucide-react";
import { lazy } from "react";
import { useTranslation } from "react-i18next";
import { useHardware, useSettings } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Facts } from "@/components/Facts";
import { serverEntries } from "@/lib/settingsEntries";
import { extraCategories } from "@/lib/settingsSchema";
import { TestEmailButton } from "@/routes/admin/TestEmail";
import shared from "@/styles/shared.module.css";
import { RefreshMetadataNotice, RestartNotice } from "./Restart";
import { ServerPage } from "./ServerPage";
import { SettingsArea, type AreaPage } from "./SettingsArea";
import { SettingsForm } from "./SettingsForm";
import s from "./Settings.module.css";
import "@/i18n/admin";

const AdminLibraries = lazy(() => import("@/routes/admin/AdminLibraries"));
const AdminUsers = lazy(() => import("@/routes/admin/AdminUsers"));
const ActivityPage = lazy(() => import("./Activity"));
const LogsPage = lazy(() => import("./Logs"));
const AboutPage = lazy(() => import("./About"));
const PluginsPage = lazy(() => import("@/routes/admin/Plugins"));

/**
 * The Server area (DESIGN.md §11, admins only): one page per settings category, plus the
 * operations pages (plugins, activity, logs, about). Categories the UI doesn't know yet get a
 * page of their own from the schema.
 */
export default function ServerSettings() {
  const { t } = useTranslation();
  const settings = useSettings();
  const pages: AreaPage[] = [
    { id: "general", label: t("server.general"), icon: SlidersHorizontal, content: <ServerPage title={t("server.general")}><SettingsForm category="general" page="general" /></ServerPage> },
    { id: "libraries", label: t("server.libraries"), icon: FolderCog, content: <AdminLibraries><SettingsForm category="libraries" page="libraries" title={t("server.librarySettings")} /></AdminLibraries> },
    { id: "users", label: t("server.users"), icon: Users, content: <AdminUsers><SettingsForm category="users" page="users" title={t("server.userSettings")} sectionActions={{ email: <TestEmailButton /> }} /></AdminUsers> },
    { id: "transcoding", label: t("server.transcoding"), icon: Cpu, content: <TranscodingPage /> },
    { id: "networking", label: t("server.networking"), icon: Network, content: <ServerPage title={t("server.networking")}><SettingsForm category="networking" page="networking" /></ServerPage> },
    // The plugins and their settings; `/admin/plugins/:id` is a plugin's own page.
    { id: "plugins", label: t("server.plugins"), icon: Puzzle, content: <PluginsPage />, subpages: true },
    { id: "activity", label: t("server.activity"), icon: Activity, content: <ActivityPage /> },
    { id: "logs", label: t("server.logs"), icon: ScrollText, content: <LogsPage /> },
    { id: "about", label: t("server.about"), icon: Info, content: <AboutPage /> },
    ...extraCategories(settings.data).map((c) => ({
      id: c.id,
      label: c.title,
      icon: Puzzle,
      content: (
        <ServerPage title={c.title}>
          <SettingsForm category={c.id} page={c.id} />
        </ServerPage>
      ),
    })),
  ];
  const entries = serverEntries(t, settings.data);
  return (
    <SettingsArea title={t("nav.server")} backLabel={t("nav.serverSettings")} parent={{ to: "/settings", label: t("nav.mySettings") }} base="/admin" pages={pages} entries={entries} loading={settings.isLoading} notice={
        <>
          <RestartNotice />
          <RefreshMetadataNotice />
        </>
      }
    />
  );
}

function TranscodingPage() {
  const { t } = useTranslation();
  const hardware = useHardware();
  return (
    <ServerPage title={t("server.transcoding")}>
      {hardware.data && <HardwarePanel info={hardware.data} />}
      <SettingsForm category="transcoding" page="transcoding" renderNodes={hardware.data?.renderNodes ?? []} />
    </ServerPage>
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
          <dt>{t("admin.settings.decodes")}</dt>
          <dd>{info.gpu.decode.map((c) => `${c.codec.toUpperCase()} ${c.bitDepth}-bit`).join(", ") || "—"}</dd>
          <dt>{t("admin.settings.encodes")}</dt>
          <dd>{info.gpu.encode.map((c) => c.toUpperCase()).join(", ")}</dd>
          <dt>{t("admin.settings.toneMapping")}</dt>
          <dd>{info.gpu.tonemap ? t("admin.settings.toneMapGpu") : t("admin.settings.toneMapCpu")}</dd>
        </Facts>
      )}
      {!gpu && info.renderNodes.length === 0 && <p className={shared.mutedSmall}>{t("admin.settings.noGpuHint")}</p>}
    </section>
  );
}
