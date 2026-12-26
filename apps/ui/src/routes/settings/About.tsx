import type { SettingsAuditEntry, SettingsView } from "@truckbed/api-client";
import { Download, Upload } from "lucide-react";
import type { TFunction } from "i18next";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useImportSettings, useSettings, useSettingsAudit, useSystemInfo } from "@/api/queries";
import { Button } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { ConfirmDialog } from "@/components/Dialog";
import { Facts } from "@/components/Facts";
import { FormError } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { ApiError } from "@/api/client";
import { refusalText } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import { SETTINGS_AREAS, useAccess } from "@/lib/session";
import { MASK, settingFields } from "@/lib/settingsSchema";
import { settle } from "@/lib/settle";
import "@/i18n/admin";
// `?no-inline`: a file of its own, not a data URL inside the admin chunk.
import tmdbLogo from "@/assets/tmdb.svg?no-inline";
import shared from "@/styles/shared.module.css";
import { RestartButton } from "./Restart";
import s from "./Ops.module.css";

/**
 * Server → About, for any settings area: what's running, Restart (the `server` area), settings
 * Export/Import, credits and licenses, and who changed which setting when (the settings audit
 * log).
 */

const EXPORT_URL = "/api/v1/settings/export";
const TMDB_URL = "https://www.themoviedb.org/";
const SOURCE_URL = "https://github.com/ForeverFreed/truckbed";
/** Written into the UI build: by Vite (`scripts/third-party-notices.ts`), by `dev/scripts/notices.sh`, and from `public/licenses/`. */
const LICENSE_FILES = [
  { key: "licensesUi", href: "/licenses/third-party-ui.html" },
  { key: "licensesServer", href: "/licenses/third-party-server.html" },
  { key: "licenseAtkinson", href: "/licenses/OFL-atkinson-hyperlegible-next.txt" },
  { key: "licenseJetBrainsMono", href: "/licenses/OFL-jetbrains-mono.txt" },
] as const;

type Row = { key: string; entry: SettingsAuditEntry; section: string; field: string; from: unknown; to: unknown };

export default function About() {
  const { t } = useTranslation();
  const can = useAccess();
  const info = useSystemInfo();
  const settings = useSettings();
  return (
    <Page title={t("server.about")}>
      <section className={s.panel} aria-labelledby="about-server">
        <h2 id="about-server" className={s.panelTitle}>
          {info.data?.name ?? t("app.name")}
        </h2>
        {info.error && !info.data ? (
          <ErrorState error={info.error} onRetry={() => void info.refetch()} />
        ) : (
          info.data && (
            <Facts mono>
              <dt>{t("about.version")}</dt>
              <dd>{info.data.version}</dd>
              <dt>{t("about.platform")}</dt>
              <dd>{`${info.data.os} · ${info.data.arch}`}</dd>
              <dt>{t("about.api")}</dt>
              <dd>{`v${info.data.apiVersion}`}</dd>
            </Facts>
          )
        )}
        {can("server") && settings.data && (
          <div className={s.panelActions} id="setting-restart">
            {settings.data.canRestart ? <RestartButton /> : <p className={shared.mutedSmall}>{t("restart.manual")}</p>}
          </div>
        )}
      </section>
      <Section title={t("about.backupTitle")} id="about-backup">
        <p className={shared.mutedSmall}>{t("about.backupHelp")}</p>
        {/* As the server decides it: everything takes every area, and the plugins' own settings. */}
        {!(SETTINGS_AREAS.every(can) && can("manage_plugins")) && <p className={shared.mutedSmall}>{t("admin.about.exportPart")}</p>}
        <div className={s.panelActions}>
          <span id="setting-export">
            <Button asChild>
              <a href={EXPORT_URL} download="truckbed-settings.toml">
                <Icon icon={Download} size="md" />
                {t("about.export")}
              </a>
            </Button>
          </span>
          <ImportButton />
        </div>
      </Section>
      <Credits />
      <History view={settings.data} />
    </Page>
  );
}

/** TMDB's attribution (its API terms ask for the logo and this notice), and the licenses. */
function Credits() {
  const { t } = useTranslation();
  return (
    <Section title={t("admin.about.creditsTitle")} id="about-credits">
      <div className={s.credit}>
        <a href={TMDB_URL} target="_blank" rel="noreferrer" className={s.creditLogo}>
          <img src={tmdbLogo} alt={t("admin.about.tmdbLogo")} />
        </a>
        <p className={shared.mutedSmall}>{t("admin.about.tmdbNotice")}</p>
      </div>
      <p className={shared.mutedSmall}>{t("admin.about.license")}</p>
      <ul className={s.creditLinks}>
        <li>
          <a href={SOURCE_URL} target="_blank" rel="noreferrer">
            {t("admin.about.source")}
          </a>
        </li>
        {LICENSE_FILES.map((f) => (
          <li key={f.key}>
            <a href={f.href} target="_blank" rel="noreferrer">
              {t(`admin.about.${f.key}`)}
            </a>
          </li>
        ))}
      </ul>
    </Section>
  );
}

/** Why the server refused a settings file, by its error code. An import is all or nothing. */
const IMPORT_REFUSED = {
  forbidden: "admin.about.importRefused.forbidden",
  not_found: "admin.about.importRefused.not_found",
  plugins_disabled: "admin.about.importRefused.plugins_disabled",
  bad_request: "admin.about.importRefused.invalid_settings",
  invalid_settings: "admin.about.importRefused.invalid_settings",
  secret_required: "admin.about.importRefused.secret_required",
  config_unreadable: "admin.about.importRefused.config_unreadable",
} as const;
const isImportRefusal = (code: string): code is keyof typeof IMPORT_REFUSED => code in IMPORT_REFUSED;

/** What went wrong with an import: the server's own message names the section. */
const importError = (t: TFunction, e: unknown) =>
  e instanceof ApiError && isImportRefusal(e.code) ? t(IMPORT_REFUSED[e.code], { reason: e.message }) : refusalText(e);

function ImportButton() {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<{ name: string; text: string } | null>(null);
  const imp = useImportSettings();
  return (
    <span id="setting-import">
      <Button icon={Upload} onClick={() => input.current?.click()}>
        {t("about.import")}
      </Button>
      <input
        ref={input}
        type="file"
        accept=".toml,text/plain,application/toml"
        className="visually-hidden"
        tabIndex={-1}
        aria-hidden="true"
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (!f) return;
          void f.text().then((text) => setFile({ name: f.name, text }));
        }}
      />
      <ConfirmDialog
        open={file !== null}
        onOpenChange={(o) => {
          if (!o) {
            setFile(null);
            imp.reset();
          }
        }}
        title={t("about.importTitle", { file: file?.name ?? "" })}
        consequence={t("about.importConsequence")}
        confirmLabel={t("about.importConfirm")}
        confirmVariant="primary"
        busy={imp.isPending}
        error={imp.error ? <FormError>{importError(t, imp.error)}</FormError> : null}
        onConfirm={() =>
          file &&
          settle(imp.mutateAsync(file.text), (view) => {
            setFile(null);
            toast({ title: view.restartRequired ? t("about.importedRestart") : t("about.imported") });
          })
        }
      />
    </span>
  );
}

function History({ view }: { view: SettingsView | undefined }) {
  const { t } = useTranslation();
  const audit = useSettingsAudit();
  const [visible, setVisible] = useState(["what", "change", "who", "when"]);
  const fields = view ? settingFields(view) : [];
  const fieldOf = (section: string, key: string) => fields.find((f) => f.section === section && f.key === key);
  const rows: Row[] = (audit.data?.pages ?? []).flat().flatMap((entry) =>
    entry.changes.map((c, i) => ({ key: `${entry.id}-${i}`, entry, section: c.section, field: c.key, from: c.from, to: c.to })),
  );
  const show = (row: Row, v: unknown) => {
    const f = fieldOf(row.section, row.field);
    if (v === MASK || f?.secret) return t("about.changedSecret");
    if (v === null || v === undefined) return t("about.defaultValue");
    if (typeof v === "boolean") return v ? t("settings.on") : t("settings.off");
    return typeof v === "string" || typeof v === "number" ? String(v) : JSON.stringify(v);
  };
  const what = (row: Row) => {
    const f = fieldOf(row.section, row.field);
    return `${f?.sectionTitle ?? row.section} · ${f?.title ?? row.field}`;
  };
  const columns: Column<Row>[] = [
    { id: "what", label: t("about.colWhat"), width: 240, required: true, render: (r) => <span title={`${r.section}.${r.field}`}>{what(r)}</span> },
    {
      id: "change",
      label: t("about.colChange"),
      width: 260,
      render: (r) => {
        const secret = r.from === MASK || r.to === MASK || fieldOf(r.section, r.field)?.secret;
        const text = secret ? t("about.changedSecret") : t("about.change", { from: show(r, r.from), to: show(r, r.to) });
        return (
          <span className={s.truncate} title={text}>
            {text}
          </span>
        );
      },
    },
    {
      id: "who",
      label: t("about.colWho"),
      width: 150,
      render: (r) => (r.entry.action === "import" ? t("about.whoImported", { name: r.entry.username }) : r.entry.username),
    },
    {
      id: "when",
      label: t("about.colWhen"),
      width: 140,
      align: "end",
      render: (r) => <span title={new Date(r.entry.at).toLocaleString()}>{formatDate(r.entry.at)}</span>,
    },
  ];
  return (
    <Section title={t("about.historyTitle")} id="setting-history">
      {audit.error && !audit.data ? (
        <ErrorState error={audit.error} onRetry={() => void audit.refetch()} />
      ) : !audit.data ? (
        <Delayed>
          <SkeletonText lines={4} />
        </Delayed>
      ) : rows.length === 0 ? (
        <EmptyState title={t("about.historyEmpty")}>{t("about.historyEmptyHelp")}</EmptyState>
      ) : (
        <>
          <DataTable
            label={t("about.historyTitle")}
            columns={columns}
            visible={visible}
            onVisibleChange={setVisible}
            count={rows.length}
            rowAt={(i) => rows[i]}
            rowKey={(r) => r.key}
            storageKey="settings-history"
          />
          {audit.hasNextPage && (
            <div>
              <Button onClick={() => void audit.fetchNextPage()} loading={audit.isFetchingNextPage}>
                {t("about.older")}
              </Button>
            </div>
          )}
        </>
      )}
    </Section>
  );
}
