import type { HardwareInfo } from "@nitrate/api-client";
import { Activity, Cpu, FolderCog, Info, Network, Puzzle, ScrollText, SlidersHorizontal, Users } from "lucide-react";
import { lazy } from "react";
import { useTranslation } from "react-i18next";
import { useHardware, useSettings } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { extraCategories, settingFields, type SettingField } from "@/lib/settingsSchema";
import { RefreshMetadataNotice, RestartNotice } from "./Restart";
import { ServerPage } from "./ServerPage";
import { SettingsArea, type AreaPage, type SearchEntry } from "./SettingsArea";
import { SettingsForm } from "./SettingsForm";
import s from "./Settings.module.css";

const AdminLibraries = lazy(() => import("@/routes/admin/AdminLibraries"));
const AdminUsers = lazy(() => import("@/routes/admin/AdminUsers"));
const ActivityPage = lazy(() => import("./Activity"));
const LogsPage = lazy(() => import("./Logs"));
const AboutPage = lazy(() => import("./About"));

/**
 * The Server area (DESIGN.md §11, admins only): one page per settings category, plus the
 * operations pages (activity, logs, about). Categories the UI doesn't know yet (plugins) get
 * a page of their own from the schema.
 */
export default function ServerSettings() {
  const { t } = useTranslation();
  const settings = useSettings();
  const pages: AreaPage[] = [
    { id: "general", label: t("server.general"), icon: SlidersHorizontal, content: <ServerPage title={t("server.general")}><SettingsForm category="general" page="general" /></ServerPage> },
    { id: "libraries", label: t("server.libraries"), icon: FolderCog, content: <AdminLibraries><SettingsForm category="libraries" page="libraries" title={t("server.librarySettings")} /></AdminLibraries> },
    { id: "users", label: t("server.users"), icon: Users, content: <AdminUsers><SettingsForm category="users" page="users" title={t("server.userSettings")} /></AdminUsers> },
    { id: "transcoding", label: t("server.transcoding"), icon: Cpu, content: <TranscodingPage /> },
    { id: "networking", label: t("server.networking"), icon: Network, content: <ServerPage title={t("server.networking")}><SettingsForm category="networking" page="networking" /></ServerPage> },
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
  const fieldEntry = (f: SettingField): SearchEntry => ({
    page: f.category,
    id: f.id,
    title: f.title,
    description: f.schema.description,
    terms: [f.key, f.sectionTitle, f.schema["x-env"] ?? ""],
  });
  const entries: SearchEntry[] = [
    ...(settings.data ? settingFields(settings.data).map(fieldEntry) : []),
    { page: "libraries", id: "add-library", title: t("admin.libraries.add") },
    { page: "users", id: "add-user", title: t("admin.users.add") },
    { page: "activity", id: "scan-all", title: t("admin.libraries.scanAll"), terms: [t("activity.scans")] },
    { page: "activity", id: "playback", title: t("activity.playbackTitle"), terms: [t("activity.stop")] },
    { page: "logs", id: "log", title: t("logs.title"), terms: [t("logs.download")] },
    { page: "about", id: "restart", title: t("restart.now") },
    { page: "about", id: "export", title: t("about.export") },
    { page: "about", id: "import", title: t("about.import") },
    { page: "about", id: "history", title: t("about.historyTitle") },
  ];
  return (
    <SettingsArea title={t("nav.server")} backLabel={t("nav.serverSettings")} base="/admin" pages={pages} entries={entries} loading={settings.isLoading} notice={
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
        <p className={s.muted}>
          <Badge tone="warning">{t("admin.settings.gpuNotUsed")}</Badge> {info.problem}
        </p>
      )}
      {info.vaapi && (
        <dl className={s.facts}>
          <dt>{t("admin.settings.driver")}</dt>
          <dd>{info.vaapi.driver}</dd>
          <dt>{t("admin.settings.decodes")}</dt>
          <dd>{info.vaapi.decode.map((c) => `${c.codec.toUpperCase()} ${c.bitDepth}-bit`).join(", ") || "—"}</dd>
          <dt>{t("admin.settings.encodes")}</dt>
          <dd>{info.vaapi.encode.map((c) => c.toUpperCase()).join(", ")}</dd>
          <dt>{t("admin.settings.toneMapping")}</dt>
          <dd>{info.vaapi.tonemap ? t("admin.settings.toneMapGpu") : t("admin.settings.toneMapCpu")}</dd>
        </dl>
      )}
      {!gpu && info.renderNodes.length === 0 && <p className={s.muted}>{t("admin.settings.noGpuHint")}</p>}
    </section>
  );
}
