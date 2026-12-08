import { useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useParams } from "react-router";
import type { PluginUiExtensions } from "@/api/extensions";
import { useUiExtensions } from "@/api/extensions";
import { isApiError } from "@/api/client";
import { usePluginDocument } from "@/api/pluginPages";
import { Page } from "@/components/Page";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { ErrorState, NotFound } from "@/components/States";
import { toast } from "@/components/Toast";
import { goBack } from "@/lib/spatialNav";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { createBridgeHost } from "@/plugins/bridgeHost";
import { pageSrcdoc } from "@/plugins/srcdoc";
import { onPageThemeChange } from "@/plugins/themeTokens";
import s from "./PluginPage.module.css";

/**
 * A page a plugin adds (`/plugin/:pluginId/:pageId`, `docs/plugins.md` Pages, DESIGN.md §5.1):
 * the document its route answers, in a sandboxed frame without the app's origin, under the
 * app's policy, talking to the app only through the bridge (`@/plugins/bridgeHost`).
 */
export default function PluginPage() {
  const { t } = useTranslation();
  const { pluginId = "", pageId = "" } = useParams();
  const extensions = useUiExtensions(true);
  if (extensions.error && !extensions.data) return <ErrorState error={extensions.error} onRetry={() => void extensions.refetch()} page />;
  if (!extensions.data)
    return (
      <Delayed>
        <Skeleton className={s.loading} />
      </Delayed>
    );
  const plugin = extensions.data.plugins.find((p) => p.id === pluginId);
  const page = plugin?.pages.find((p) => p.id === pageId);
  // Unknown, turned off or not for this account: as any other address that leads nowhere.
  if (!plugin || !page) return <NotFound title={t("states.pageNotFoundTitle")} body={t("states.pageNotFoundBody")} />;
  return <PluginFrame key={`${plugin.id}/${page.id}`} plugin={plugin} page={page} />;
}

type PageDto = PluginUiExtensions["pages"][number];

function PluginFrame({ plugin, page }: { plugin: PluginUiExtensions; page: PageDto }) {
  const { t } = useTranslation();
  const phone = !useMediaQuery("(min-width: 900px)");
  const doc = usePluginDocument(plugin.id, page.route);
  // The hosts as one value, so a refetched list with the same hosts keeps the frame.
  const hosts = JSON.stringify(plugin.imageHosts);
  const srcdoc = useMemo(() => (doc.data === undefined ? null : pageSrcdoc(doc.data, JSON.parse(hosts) as string[])), [doc.data, hosts]);
  // A page that navigated its frame away from the document the app gave it has left the bridge
  // and the policy behind: it's replaced by an error (`docs/plugins.md`, Pages).
  const [left, setLeft] = useState(false);
  // Phones reach plugin pages through the Libraries tab, which is the page above (§5.1).
  const crumbs = phone ? [{ to: "/libraries", label: t("nav.libraries") }] : [];

  let body;
  if (doc.error) {
    const e = doc.error;
    const message = isApiError(e) && (e.status === 502 || e.status === 503) && e.code !== "http" ? e.message : null;
    body = (
      <ErrorState error={e} title={t("pluginPages.failed", { page: page.title })} onRetry={() => void doc.refetch()} page>
        {message && <p className={s.message}>{message}</p>}
      </ErrorState>
    );
  } else if (left) {
    body = <ErrorState error={new Error("navigated away")} title={t("pluginPages.left", { page: page.title })} onRetry={() => setLeft(false)} page />;
  } else if (srcdoc === null) {
    body = (
      <Delayed>
        <Skeleton className={s.frame} />
      </Delayed>
    );
  } else {
    body = <Frame key={doc.dataUpdatedAt} plugin={plugin} page={page} srcdoc={srcdoc} onLeft={() => setLeft(true)} />;
  }
  return (
    <Page title={page.title} crumbs={crumbs} fill>
      {body}
    </Page>
  );
}

function Frame({ plugin, page, srcdoc, onLeft }: { plugin: PluginUiExtensions; page: PageDto; srcdoc: string; onLeft: () => void }) {
  const navigate = useNavigate();
  const goTo = useEffectEvent((to: string) => void navigate(to));
  const ref = useRef<HTMLIFrameElement>(null);
  const loads = useRef(0);
  // A layout effect: the frame's first message can arrive before a passive effect would run.
  useLayoutEffect(() => {
    const host = createBridgeHost({
      frame: () => ref.current,
      pluginId: plugin.id,
      pageId: page.id,
      navigate: goTo,
      back: goBack,
      toast: (title, kind) => toast({ title, tone: kind === "error" ? "error" : "default" }),
    });
    window.addEventListener("message", host.onMessage);
    const off = onPageThemeChange(host.sendTheme);
    return () => {
      window.removeEventListener("message", host.onMessage);
      off();
      host.dispose();
    };
  }, [plugin.id, page.id]);
  return (
    <iframe
      ref={ref}
      className={s.frame}
      title={page.title}
      srcDoc={srcdoc}
      sandbox="allow-scripts allow-forms"
      referrerPolicy="no-referrer"
      // The D-pad's way into the page (spatial navigation counts a frame as one stop).
      data-nav-entry=""
      onLoad={() => {
        loads.current += 1;
        if (loads.current > 1) onLeft();
      }}
    />
  );
}
