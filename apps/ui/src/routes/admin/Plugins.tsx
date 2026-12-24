import { FolderSync, Puzzle, Upload } from "lucide-react";
import { lazy, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { isApiError } from "@/api/client";
import { MAX_PLUGIN_BYTES, usePluginMutations, usePlugins, type BrokenPlugin, type Plugin } from "@/api/plugins";
import { useSettings } from "@/api/queries";
import { Button } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { useHolds } from "@/lib/session";
import { settle } from "@/lib/settle";
import { SettingsForm } from "@/routes/settings/SettingsForm";
import shared from "@/styles/shared.module.css";
import { PluginControls, PluginProblem, providesList, StateBadge } from "./PluginParts";
import s from "./Plugins.module.css";
import "@/i18n/admin";

const PluginDetail = lazy(() => import("./PluginDetail"));

/** Where `docs/plugins.md` is published, when the settings schema doesn't say (it links it from "Run plugins"). */
const PLUGINS_DOCS = "https://github.com/ForeverFreed/truckbed/blob/main/docs/plugins.md";

/**
 * Server → Plugins (DESIGN.md §11.2): install (upload a `.wasm` or rescan the folder), the
 * installed plugins with their state and controls, files that couldn't be loaded, and the
 * server's plugin settings. `/admin/plugins/:id` is a plugin's own page.
 */
export default function PluginsPage() {
  const { sub } = useParams();
  return sub ? <PluginDetail key={sub} id={sub} /> : <PluginList />;
}

function PluginList() {
  const { t } = useTranslation();
  const plugins = usePlugins();
  const m = usePluginMutations();
  // The server's own plugin settings sit below the plugins, for a role with the `plugins` area too.
  const managesSettings = useHolds("plugins");
  const settings = useSettings();
  const input = useRef<HTMLInputElement>(null);
  const [installError, setInstallError] = useState<string | null>(null);
  const [highlight, setHighlight] = useState<string | null>(null);
  const view = plugins.data;
  const off = view?.enabled === false;
  const list = view?.plugins ?? [];
  const docs = docsUrl(settings.data?.schema) ?? PLUGINS_DOCS;

  const install = (file: File) => {
    setInstallError(null);
    setHighlight(null);
    if (file.size > MAX_PLUGIN_BYTES) {
      setInstallError(t("admin.plugins.tooBig", { file: file.name }));
      return;
    }
    const before = new Set(list.map((p) => p.id));
    settle(
      m.install.mutateAsync(file),
      (p) => {
        const update = before.has(p.id);
        toast({ title: update ? t("admin.plugins.updated", { name: p.name, version: p.version }) : t("admin.plugins.installed", { name: p.name, version: p.version }) });
        setHighlight(p.id);
      },
      (e) =>
        setInstallError(
          isApiError(e, 400) || isApiError(e, 503) || isApiError(e, 413)
            ? t("admin.plugins.notAPlugin", { file: file.name, reason: e.message })
            : `${t("admin.plugins.installFailed", { file: file.name })} ${errorText(e)}`,
        ),
    );
  };

  const actions = !off && view && (
    <>
      <Button
        variant="secondary"
        icon={FolderSync}
        loading={m.rescan.isPending}
        onClick={() =>
          settle(
            m.rescan.mutateAsync(),
            (v) => toast({ title: t("admin.plugins.rescanned", { count: v.plugins.length }) }),
            (e) => toast({ title: errorText(e), tone: "error" }),
          )
        }
      >
        {t("admin.plugins.rescan")}
      </Button>
      {/* Primary only while there's nothing installed; otherwise the settings' Save is the page's one primary action. */}
      <span id="setting-install-plugin">
        <Button variant={list.length === 0 ? "primary" : "secondary"} icon={Upload} loading={m.install.isPending} onClick={() => input.current?.click()}>
          {t("admin.plugins.install")}
        </Button>
      </span>
      {/* The browser's own file control stays hidden: the button above opens it (no native chrome). */}
      <input
        ref={input}
        type="file"
        accept=".wasm,application/wasm"
        className="visually-hidden"
        tabIndex={-1}
        aria-label={t("admin.plugins.chooseFile")}
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (f) install(f);
        }}
      />
    </>
  );

  return (
    <Page title={t("server.plugins")} actions={actions || undefined}>
      {installError && (
        <p className={s.installError} role="alert">
          {installError}
        </p>
      )}
      {plugins.error && !view ? (
        <ErrorState error={plugins.error} onRetry={() => void plugins.refetch()} />
      ) : !view ? (
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      ) : off ? (
        <EmptyState title={t("admin.plugins.offTitle")} action={<DocsLink href={docs} />}>
          {managesSettings ? t("admin.plugins.offBody") : t("admin.plugins.offBodyAsk")}
        </EmptyState>
      ) : (
        <>
          {view.directory && (
            <div className={s.folder}>
              <span className={s.folderLabel}>{t("admin.plugins.folder")}</span>
              <CopyValue value={view.directory} />
            </div>
          )}
          {list.length === 0 ? (
            <EmptyState title={t("admin.plugins.emptyTitle")} action={<DocsLink href={docs} />}>
              {t("admin.plugins.emptyBody")}
            </EmptyState>
          ) : (
            <ul className={s.list} aria-label={t("admin.plugins.listLabel")}>
              {list.map((p) => (
                <PluginRow key={p.id} plugin={p} highlight={highlight === p.id} />
              ))}
            </ul>
          )}
          {view.broken.length > 0 && <Broken files={view.broken} />}
        </>
      )}
      <SettingsForm category="plugins" page="plugins" title={t("admin.plugins.settingsTitle")} />
    </Page>
  );
}

function DocsLink({ href }: { href: string }) {
  const { t } = useTranslation();
  return (
    <a className={s.docsLink} href={href} target="_blank" rel="noreferrer">
      {t("admin.plugins.learnMore")}
    </a>
  );
}

/** The `x-docs` link of the "Run plugins" setting, if the schema has it. */
function docsUrl(schema: unknown): string | undefined {
  const sections = (schema as { properties?: Record<string, { properties?: Record<string, { "x-docs"?: string }> }> } | undefined)?.properties;
  return sections?.plugins?.properties?.enabled?.["x-docs"];
}

function PluginRow({ plugin: p, highlight }: { plugin: Plugin; highlight: boolean }) {
  const { t } = useTranslation();
  const row = useRef<HTMLLIElement>(null);
  const [marked, setMarked] = useState(false);
  // Just installed: bring it into view, focus its name and mark it for a few seconds.
  useEffect(() => {
    if (!highlight) return;
    const el = row.current;
    el?.scrollIntoView({ block: "center" });
    el?.querySelector<HTMLElement>("a")?.focus({ preventScroll: true });
    const start = window.setTimeout(() => setMarked(true), 0);
    const clear = window.setTimeout(() => setMarked(false), 4000);
    return () => {
      window.clearTimeout(start);
      window.clearTimeout(clear);
    };
  }, [highlight]);
  const provides = providesList(p, t);
  return (
    <li ref={row} className={cx(s.row, shared.highlight)} data-highlight={marked ? "" : undefined}>
      <Icon icon={Puzzle} size="lg" className={s.rowIcon} />
      <div className={s.rowMain}>
        <div className={s.rowTitle}>
          <h2 className={s.rowName}>
            <Link to={`/admin/plugins/${encodeURIComponent(p.id)}`} className={s.nameLink}>
              {p.name}
            </Link>
          </h2>
          <span className={s.version}>{p.version}</span>
          <StateBadge plugin={p} />
        </div>
        {p.description && <p className={s.description}>{p.description}</p>}
        {provides && <p className={shared.mutedSmall}>{t("admin.plugins.provides", { list: provides })}</p>}
        <PluginProblem plugin={p} />
      </div>
      <PluginControls plugin={p} size="sm" showOpen />
    </li>
  );
}

function Broken({ files }: { files: BrokenPlugin[] }) {
  const { t } = useTranslation();
  return (
    <Section title={t("admin.plugins.brokenTitle")} id="plugins-broken">
      <p className={shared.mutedSmall}>{t("admin.plugins.brokenHelp")}</p>
      <ul className={s.list}>
        {files.map((b) => (
          <li key={b.file} className={s.brokenRow}>
            <CopyValue value={b.file} />
            <p className={s.errorText}>{b.error}</p>
          </li>
        ))}
      </ul>
    </Section>
  );
}
