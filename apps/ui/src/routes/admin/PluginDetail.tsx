import type { TFunction } from "i18next";
import { ChevronLeft, CircleAlert, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { hasCode, isApiError } from "@/api/client";
import { usePlugin, usePluginMutations, usePluginSettings, useSavePluginSettings, type Plugin, type PluginSettingsView, type PluginTask } from "@/api/plugins";
import { Button } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { Facts } from "@/components/Facts";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState, NotFound } from "@/components/States";
import { toast } from "@/components/Toast";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { formatBytes, formatDate } from "@/lib/format";
import { humanize, isNullable, isNumeric, typesOf, choicesOf, type FieldSchema, type SettingField } from "@/lib/settingsSchema";
import { settle } from "@/lib/settle";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { SchemaForm } from "@/routes/settings/SettingsForm";
import st from "@/routes/settings/Settings.module.css";
import shared from "@/styles/shared.module.css";
import { CapabilityList, PluginControls, PluginProblem, providesList, ScriptsWarning, StateBadge } from "./PluginParts";
import s from "./Plugins.module.css";
import "@/i18n/admin";

/**
 * A plugin's page (Server → Plugins → a plugin, DESIGN.md §11.2): its state and last error,
 * what it may do, its tasks with Run now, its settings (the same form as the server's, from the
 * plugin's schema), and the facts about its file.
 */
export default function PluginDetail({ id }: { id: string }) {
  const { t } = useTranslation();
  const plugin = usePlugin(id);
  // Phones have the same link in the top bar (the settings area sets it).
  const phone = !useMediaQuery("(min-width: 900px)");
  const back = phone ? null : (
    <Link to="/admin/plugins" className={cx(st.backLink, st.subpageBack)}>
      <Icon icon={ChevronLeft} size="sm" className={st.backIcon} />
      {t("admin.plugins.backToList")}
    </Link>
  );
  if (plugin.error && !plugin.data)
    return (
      <>
        {back}
        {isApiError(plugin.error, 404) ? (
          <NotFound title={t("admin.plugins.notFoundTitle")} body={t("admin.plugins.notFoundBody")} />
        ) : (
          <ErrorState error={plugin.error} onRetry={() => void plugin.refetch()} page />
        )}
      </>
    );
  if (!plugin.data)
    return (
      <>
        {back}
        <Delayed>
          <div className={st.subpageLoading}>
            <SkeletonText lines={6} />
          </div>
        </Delayed>
      </>
    );
  return (
    <>
      {back}
      <Detail plugin={plugin.data} />
    </>
  );
}

function Detail({ plugin: p }: { plugin: Plugin }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const provides = providesList(p, t);
  return (
    <Page title={p.name} actions={<PluginControls plugin={p} onRemoved={() => void navigate("/admin/plugins", { replace: true })} />}>
      <div className={s.summary}>
        <StateBadge plugin={p} />
        <span className={shared.mutedSmall}>{t("admin.plugins.version", { version: p.version })}</span>
        {p.author && <span className={shared.mutedSmall}>{t("admin.plugins.by", { author: p.author })}</span>}
      </div>
      {(p.description || provides) && (
        <div className={s.leadBlock}>
          {p.description && <p className={s.lead}>{p.description}</p>}
          {provides && <p className={shared.mutedSmall}>{t("admin.plugins.provides", { list: provides })}</p>}
        </div>
      )}
      <PluginProblem plugin={p} here />

      <Section title={t("admin.plugins.canDo")} id="plugin-caps">
        <p className={shared.mutedSmall}>{t("admin.plugins.canDoHelp")}</p>
        <CapabilityList caps={p.capabilities} granted={p.state === "needs_approval" ? p.granted : undefined} routes={p.routes} ui={p.ui} />
        <ScriptsWarning plugin={p} />
      </Section>

      {p.tasks.length > 0 && <Tasks plugin={p} />}
      {p.hasSettings && <PluginSettings plugin={p} />}

      <Section title={t("admin.plugins.about")} id="plugin-about">
        <Facts className={s.aboutFacts}>
          {p.author && (
            <>
              <dt>{t("admin.plugins.author")}</dt>
              <dd>{p.author}</dd>
            </>
          )}
          {p.homepage && (
            <>
              <dt>{t("admin.plugins.homepage")}</dt>
              <dd>
                <a href={p.homepage} target="_blank" rel="noreferrer" className={s.link}>
                  {p.homepage}
                </a>
              </dd>
            </>
          )}
          <dt>{t("admin.plugins.file")}</dt>
          <dd>
            <CopyValue value={p.file} />
          </dd>
          <dt>{t("admin.plugins.size")}</dt>
          <dd>{formatBytes(p.size)}</dd>
          <dt>{t("admin.plugins.installedAt")}</dt>
          <dd>{formatDate(p.installedAt)}</dd>
          <dt>{t("admin.plugins.updatedAt")}</dt>
          <dd>{formatDate(p.updatedAt)}</dd>
        </Facts>
      </Section>
    </Page>
  );
}

/** "Every hour", "Every 30 minutes", "Every 2 days". */
function every(minutes: number, t: TFunction): string {
  const span =
    minutes % 1440 === 0
      ? t("admin.plugins.days", { count: minutes / 1440 })
      : minutes % 60 === 0
        ? t("admin.plugins.hours", { count: minutes / 60 })
        : t("admin.plugins.minutes", { count: minutes });
  return t("admin.plugins.taskEvery", { every: span });
}

function Tasks({ plugin: p }: { plugin: Plugin }) {
  const { t } = useTranslation();
  const { runTask } = usePluginMutations();
  const run = (task: PluginTask) =>
    settle(
      runTask.mutateAsync({ id: p.id, task: task.name }),
      () => toast({ title: t("admin.plugins.taskStarted", { task: task.title }) }),
      (e) => toast({ title: hasCode(e, "plugin_not_running") ? t("admin.plugins.notRunning") : errorText(e), tone: "error" }),
    );
  return (
    <Section title={t("admin.plugins.tasks")} id="plugin-tasks">
      <ul className={s.tasks}>
        {p.tasks.map((task) => (
          <li key={task.name} className={s.task}>
            <div className={s.taskMain}>
              <span className={s.taskTitle}>{task.title}</span>
              <span className={shared.mutedSmall}>
                {task.intervalMinutes ? every(task.intervalMinutes, t) : t("admin.plugins.taskManual")}
                {" · "}
                {task.lastRunAt ? t("admin.plugins.taskLastRun", { when: formatDate(task.lastRunAt) }) : t("admin.plugins.taskNeverRun")}
              </span>
            </div>
            <Button
              size="sm"
              icon={Play}
              aria-label={t("admin.plugins.runNowTask", { task: task.title })}
              loading={runTask.isPending && runTask.variables?.task === task.name}
              onClick={() => run(task)}
            >
              {t("admin.plugins.runNow")}
            </Button>
          </li>
        ))}
      </ul>
    </Section>
  );
}

/** The value a field without a saved value has (`docs/plugins.md`: its default, or the type's empty value). */
function fallback(f: FieldSchema): unknown {
  if (f.default !== undefined) return f.default;
  const types = typesOf(f);
  if (types.includes("boolean")) return false;
  if (types.includes("array")) return [];
  const choices = choicesOf(f);
  if (choices) return choices[0]?.value ?? null;
  if (types.includes("string")) return "";
  return null;
}

/** A plugin's schema as settings fields, one section; numbers without a default may be empty. */
function pluginFields(p: Plugin, view: PluginSettingsView): SettingField[] {
  const schema = view.schema as { properties?: Record<string, FieldSchema>; "x-order"?: string[] };
  const props = schema.properties ?? {};
  // `x-order` is the manifest's order (the object's own keys come back sorted).
  const order = schema["x-order"] ?? [];
  const keys = [...order.filter((k) => k in props), ...Object.keys(props).filter((k) => !order.includes(k))];
  return keys.map((key) => {
    const f = props[key]!;
    const def = fallback(f);
    const schema: FieldSchema = { ...f, default: def ?? undefined };
    if (isNumeric(f) && def === null && !isNullable(f)) schema.type = [...typesOf(f), "null"];
    return {
      id: `plugin.${key}`,
      section: "plugin",
      sectionTitle: p.name,
      key,
      schema,
      title: f.title ?? humanize(key),
      category: "plugin",
      advanced: f["x-advanced"] === true,
      restart: false,
      rescan: false,
      secret: f["x-secret"] === true,
      fromEnv: view.envOverrides.includes(key),
    };
  });
}

function PluginSettings({ plugin: p }: { plugin: Plugin }) {
  const { t } = useTranslation();
  const settings = usePluginSettings(p.id);
  const save = useSavePluginSettings(p.id);
  const view = settings.data;
  let body;
  if (settings.error && !view) body = <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />;
  else if (!view)
    body = (
      <Delayed>
        <SkeletonText lines={4} />
      </Delayed>
    );
  else {
    const fields = pluginFields(p, view);
    const saved = view.values as Record<string, unknown>;
    // Fields without a saved value show their default (secrets stay empty: nothing is saved).
    const values = Object.fromEntries(fields.map((f) => [f.key, saved[f.key] ?? (f.secret ? null : (f.schema.default ?? null))]));
    body = (
      <>
        {view.error && (
          <div className={s.settingsError} role="alert">
            <Icon icon={CircleAlert} size="sm" className={s.iconDanger} />
            <div>
              <p>{t("admin.plugins.settingsInvalid")}</p>
              <p className={s.errorText}>{view.error}</p>
            </div>
          </div>
        )}
        {fields.length === 0 ? (
          <p className={shared.mutedSmall}>{t("admin.plugins.noSettings")}</p>
        ) : (
          <SchemaForm
            values={{ plugin: values }}
            versions={{ plugin: view.version }}
            save={async (_, body, version) => ({ versions: { plugin: (await save.mutateAsync({ values: body, version })).version } })}
            savedText={t("admin.plugins.settingsSaved")}
            fields={fields}
            page={`plugin-${p.id}`}
            onReload={() => void settings.refetch()}
          />
        )}
      </>
    );
  }
  return (
    <Section title={t("admin.plugins.settingsTitle")} id="plugin-settings">
      {body}
    </Section>
  );
}
