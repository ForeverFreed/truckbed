import { ChevronRight, ListVideo, Plus } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { hasCode } from "@/api/client";
import { MAX_PLAYLIST_NAME, useCreatePlaylist, usePlaylists } from "@/api/playlists";
import { Button } from "@/components/Button";
import { Icon } from "@/components/Icon";
import { NameDialog } from "@/components/NameDialog";
import { Page } from "@/components/Page";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { VirtualList } from "@/components/VirtualList";
import { errorText } from "@/lib/errors";
import { formatRuntime, joinMeta } from "@/lib/format";
import { useMediaQuery } from "@/lib/useMediaQuery";
// The same rows as the Libraries page's lists.
import s from "./Libraries.module.css";
import own from "./Playlists.module.css";

/**
 * Your playlists (docs/decisions.md#playlists), by name: browsing content, so the sidebar lists
 * the page with the libraries, and phones reach it from the Libraries tab (DESIGN.md §5.1).
 * New playlist names one; adding titles happens from their menus.
 */
export default function Playlists() {
  const { t } = useTranslation();
  const phone = !useMediaQuery("(min-width: 900px)");
  const navigate = useNavigate();
  const playlists = usePlaylists();
  const create = useCreatePlaylist();
  const [creating, setCreating] = useState(false);
  const list = playlists.data;
  return (
    <Page
      title={t("playlists.title")}
      crumbs={phone ? [{ to: "/libraries", label: t("nav.libraries") }] : []}
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
          {t("playlists.new")}
        </Button>
      }
    >
      {playlists.error && !list ? (
        <ErrorState error={playlists.error} onRetry={() => void playlists.refetch()} />
      ) : !list ? (
        <Delayed>
          <Skeleton className={s.skeleton} />
        </Delayed>
      ) : list.length === 0 ? (
        <EmptyState title={t("playlists.emptyListTitle")}>{t("playlists.emptyListBody")}</EmptyState>
      ) : (
        <VirtualList
          items={list}
          keyOf={(p) => p.id}
          estimateSize={64}
          label={t("playlists.title")}
          renderRow={(p) => (
            <div className={own.row}>
              <Link to={`/playlist/${p.id}`} className={s.link}>
                <Icon icon={ListVideo} size="lg" className={s.icon} />
                <span className={s.text}>
                  <span className={s.name}>{p.name}</span>
                  <span className={s.sub}>{joinMeta([t("playlists.titles", { count: p.itemCount }), p.runtimeMs > 0 && formatRuntime(p.runtimeMs)])}</span>
                </span>
                <Icon icon={ChevronRight} size="md" className={s.chevron} />
              </Link>
            </div>
          )}
        />
      )}
      {creating && (
        <NameDialog
          title={t("playlists.newTitle")}
          label={t("playlists.name")}
          confirmLabel={t("playlists.create")}
          requiredText={t("playlists.nameRequired")}
          maxLength={MAX_PLAYLIST_NAME}
          initialName=""
          failureText={(e) => (hasCode(e, "playlist_limit") ? t("playlists.tooMany") : errorText(e))}
          onSubmit={(name) =>
            create.mutateAsync(name).then((p) => {
              setCreating(false);
              void navigate(`/playlist/${p.id}`);
            })
          }
          onClose={() => setCreating(false)}
        />
      )}
    </Page>
  );
}
