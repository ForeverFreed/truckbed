import type { Problem } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { CircleAlert, TriangleAlert } from "lucide-react";
import { useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useProblems } from "@/api/queries";
import { cx } from "@/lib/cx";
import { useCan } from "@/lib/session";
import { Disclosure } from "./Disclosure";
import { Icon } from "./Icon";
import { Popover } from "./Popover";
import s from "./ProblemsIndicator.module.css";
import { Tooltip } from "./Tooltip";
// The plugin and notification problems' strings live with the Server area's (like this indicator, not for everyone).
import "@/i18n/admin";

const KNOWN = [
  "gpu_unavailable",
  "ffmpeg_missing",
  "ffprobe_missing",
  "library_folder_missing",
  "library_folders_overlap",
  "scan_failures",
  "library_titles_missing",
  "errors_logged",
  "restart_required",
  "email_links_unavailable",
  "plugins_unavailable",
  "setting_fallback",
  "plugin_needs_approval",
  "plugin_misconfigured",
  "plugin_stopped",
  "plugin_file_invalid",
  "notification_failing",
] as const;
type Known = (typeof KNOWN)[number];

const FIX: Record<Known, string> = {
  gpu_unavailable: "/admin/transcoding",
  ffmpeg_missing: "/admin/transcoding",
  ffprobe_missing: "/admin/libraries",
  library_folder_missing: "/admin/libraries",
  library_folders_overlap: "/admin/libraries",
  scan_failures: "/admin/logs?level=warn",
  library_titles_missing: "/admin/libraries",
  errors_logged: "/admin/logs?level=error",
  restart_required: "/admin/about",
  email_links_unavailable: "/admin/users?field=email.smtp_host",
  plugins_unavailable: "/admin/plugins",
  setting_fallback: "/admin/transcoding",
  plugin_needs_approval: "/admin/plugins",
  plugin_misconfigured: "/admin/plugins",
  plugin_stopped: "/admin/plugins",
  plugin_file_invalid: "/admin/plugins",
  notification_failing: "/admin/notifications",
};

/** Where a problem is fixed; some depend on what's missing. */
function fixOf(p: Problem, known: Known): string {
  if (known === "email_links_unavailable" && missingOf(p).join() === "publicUrl") return "/admin/networking?field=server.public_url";
  // The page a setting is on follows from its section.
  if (known === "setting_fallback") {
    const setting = p.params.setting ?? "";
    return `${setting.startsWith("logging.") ? "/admin/logs" : FIX[known]}?field=${encodeURIComponent(setting)}`;
  }
  // A plugin's own problems: its page (the plugins page when the server didn't say which).
  if (known.startsWith("plugin_") && known !== "plugin_file_invalid" && p.params.pluginId)
    return `/admin/plugins/${encodeURIComponent(p.params.pluginId)}`;
  return FIX[known];
}

/** `email_links_unavailable`: what's missing, `smtp` and/or `publicUrl`. */
const missingOf = (p: Problem) => (p.params.missing ?? "").split(",").filter(Boolean);

const isKnown = (code: string): code is Known => (KNOWN as readonly string[]).includes(code);

/** Plain words for a problem, with its params filled in; unknown codes get a generic line. */
function problemText(p: Problem, t: TFunction): string {
  const v = p.params;
  switch (p.code) {
    case "gpu_unavailable":
      return t("problems.gpu_unavailable");
    case "ffmpeg_missing":
      return t("problems.ffmpeg_missing", { path: v.path ?? "" });
    case "ffprobe_missing":
      return t("problems.ffprobe_missing", { path: v.path ?? "" });
    case "library_folder_missing":
      return t("problems.library_folder_missing", { library: v.library ?? "", path: v.path ?? "" });
    case "library_folders_overlap":
      return t("problems.library_folders_overlap", {
        library: v.library ?? "",
        path: v.path ?? "",
        otherLibrary: v.otherLibrary ?? "",
        otherPath: v.otherPath ?? "",
      });
    case "scan_failures":
      return t("problems.scan_failures", { library: v.library ?? "", count: Number(v.count ?? 0) });
    case "library_titles_missing":
      return t("problems.library_titles_missing", { library: v.library ?? "", count: Number(v.count ?? 0), days: v.days ?? "" });
    case "errors_logged":
      return t("problems.errors_logged", { count: Number(v.count ?? 0) });
    case "restart_required":
      return t("problems.restart_required");
    case "email_links_unavailable": {
      const missing = missingOf(p);
      const smtp = missing.includes("smtp");
      const url = missing.includes("publicUrl");
      return smtp && url
        ? t("problems.email_links_unavailable_both")
        : url
          ? t("problems.email_links_unavailable_url")
          : t("problems.email_links_unavailable_smtp");
    }
    case "plugins_unavailable":
      return t("problems.plugins_unavailable", { path: v.path ?? "" });
    case "setting_fallback":
      return t("problems.setting_fallback", { setting: v.setting ?? "" });
    case "plugin_needs_approval":
    case "plugin_misconfigured":
    case "plugin_stopped":
      return t(`problems.${p.code}`, { plugin: v.plugin ?? v.pluginId ?? "" });
    case "plugin_file_invalid":
      return t("problems.plugin_file_invalid", { file: v.file ?? "" });
    case "notification_failing":
      return t("problems.notification_failing", { destination: v.destination ?? "" });
    default:
      return t("problems.unknown", { code: p.code });
  }
}

/**
 * Server-wide problems, for users who manage settings (DESIGN.md §2.4): one unobtrusive top-bar control,
 * shown only while there are problems, with the count and a severity icon (not color alone).
 * It opens a list in plain words, each with the technical reason under "Details" and a link to
 * where it's fixed.
 */
export function ProblemsIndicator() {
  const { t } = useTranslation();
  const problems = useProblems().data ?? [];
  const [open, setOpen] = useState(false);
  if (problems.length === 0) return null;
  const severe = problems.some((p) => p.severity === "error");
  const label = t("problems.label", { count: problems.length });
  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      label={t("problems.title")}
      trigger={
        <Trigger className={cx(s.trigger, severe ? s.error : s.warning)} label={label}>
          <Icon icon={severe ? CircleAlert : TriangleAlert} size="sm" />
          <span aria-hidden="true">{problems.length}</span>
        </Trigger>
      }
    >
      <div className={s.panel}>
        <h2 className={s.title}>{t("problems.title")}</h2>
        <ul className={s.list}>
          {problems.map((p, i) => (
            <ProblemItem key={`${p.code}-${i}`} problem={p} onNavigate={() => setOpen(false)} />
          ))}
        </ul>
      </div>
    </Popover>
  );
}

/** The indicator's button, named by `label` with it as the tooltip; the popover's props pass through to it. */
function Trigger({ label, ...props }: ComponentProps<"button"> & { label: string }) {
  return (
    <Tooltip content={label}>
      <button type="button" aria-label={label} {...props} />
    </Tooltip>
  );
}

function ProblemItem({ problem: p, onNavigate }: { problem: Problem; onNavigate: () => void }) {
  const { t } = useTranslation();
  const managesPlugins = useCan("manage_plugins");
  const code = isKnown(p.code) ? p.code : null;
  // A plugin's own problem is fixed on the plugin pages, which need their own permission.
  const known = code && (managesPlugins || !code.startsWith("plugin_")) ? code : null;
  const text = problemText(p, t);
  return (
    <li className={s.item}>
      <Icon
        icon={p.severity === "error" ? CircleAlert : TriangleAlert}
        size="sm"
        className={p.severity === "error" ? s.iconError : s.iconWarning}
      />
      <span className="visually-hidden">{p.severity === "error" ? t("problems.error") : t("problems.warning")}</span>
      <div className={s.body}>
        <p>{text}</p>
        {known && (
          <Link to={fixOf(p, known)} className={s.fix} onClick={onNavigate}>
            {known === "email_links_unavailable" && fixOf(p, known) !== FIX[known] ? t("problems.fix.public_url") : t(`problems.fix.${known}`)}
          </Link>
        )}
        {p.detail && (
          <Disclosure summary={t("common.details")} size="sm">
            <p className={s.detail}>{p.detail}</p>
          </Disclosure>
        )}
      </div>
    </li>
  );
}
