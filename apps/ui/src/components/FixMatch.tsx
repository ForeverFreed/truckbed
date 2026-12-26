import type { ItemDetail } from "@truckbed/api-client";
import { ChevronRight, LoaderCircle, NotebookText } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { hasCode, isApiError } from "@/api/client";
import { useMatchCandidates, usePickMatch, useTakeBackMatch, type MatchCandidate } from "@/api/queries";
import { useAfterPress } from "@/lib/afterPress";
import { announce } from "@/lib/announce";
import { cx } from "@/lib/cx";
import { errorText, refusalText } from "@/lib/errors";
import { useHolds } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import { UrlArtwork } from "./Artwork";
import { Badge } from "./Badge";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, FieldRow, Form, FormError, TextInput } from "./Field";
import s from "./FixMatch.module.css";
import { Icon } from "./Icon";
import { Notice } from "./Notice";
import { Delayed, Skeleton, SkeletonText } from "./Skeleton";
import { EmptyState, ErrorState } from "./States";
import { toast } from "./Toast";
import "@/i18n/match";

/** The most the server searches for (`GET /items/{id}/match/candidates`). */
const MAX_QUERY = 200;

/** What is in the search's fields. */
type Typed = { query: string; year: string };

/** A failure in words, and what can be done about it from here. */
type Failure = { title: string; help?: string; again?: boolean; setting?: string };

/** Words for what the match's routes answer beside the usual (DESIGN.md §9, §14). */
function useExplain(): (e: unknown) => Failure {
  const { t } = useTranslation();
  // The TMDB settings are linked for who may change them (§2.4).
  const settings = useHolds("metadata");
  return (e) => {
    if (hasCode(e, "metadata_off"))
      return settings ? { title: t("match.off"), help: t("match.offFix"), setting: "metadata.tmdb_enabled" } : { title: t("match.off"), help: t("match.offAsk") };
    if (hasCode(e, "provider_key_refused"))
      return settings
        ? { title: t("match.keyRefused"), help: t("match.keyFix"), setting: "metadata.tmdb_api_key", again: true }
        : { title: t("match.keyRefused"), help: t("match.keyAsk"), again: true };
    if (hasCode(e, "provider_unavailable")) return { title: t("match.unreachable"), help: t("match.unreachableHelp"), again: true };
    if (hasCode(e, "unavailable")) return { title: t("match.refreshing"), help: t("match.refreshingHelp"), again: true };
    if (hasCode(e, "entry_not_found")) return { title: t("match.entryGone"), help: t("match.entryGoneHelp") };
    return { title: errorText(e), again: true };
  };
}

/**
 * Fix a wrong match (docs/decisions.md, Fixing a wrong match; DESIGN.md §7.4): search the metadata
 * provider for the entry a movie or a series really is and pick it, or give the title back to
 * automatic matching. The first search goes by the name on disk; later ones run when they are
 * submitted, because each is a request to the provider. A lazy chunk: the title's page loads it
 * when it opens.
 */
export default function FixMatch({ item, onClose }: { item: ItemDetail; onClose: () => void }) {
  const { t } = useTranslation();
  const explain = useExplain();
  const searchButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  /** The search that shows: which one it is, and the fields as they were sent (`null`: the name on disk). */
  const [{ nth, asked }, setSearch] = useState<{ nth: number; asked: Typed | null }>({ nth: 0, asked: null });
  /** The fields, once somebody typed in one; until then they show what the first search went by. */
  const [typed, setTyped] = useState<Typed | null>(null);
  const [wrong, setWrong] = useState<Partial<Typed>>({});
  const nameOf = ({ title, year }: MatchCandidate) => (year ? t("match.entry", { title, year }) : title);

  const found = useMatchCandidates(item.id, { nth, ...(asked && { q: asked.query.trim(), year: asked.year ? Number(asked.year) : undefined }) });
  const pick = usePickMatch(item.id, (changed, entry) =>
    toast({
      title: t("match.picked", { entry: nameOf(entry) }),
      // The entry the title has already brings nothing new.
      description: entry.current ? undefined : changed.kind === "series" ? t("match.seriesFollows") : t("match.movieFollows"),
    }),
  );
  const takeBack = useTakeBackMatch(item.id, (changed) => toast({ title: t("match.takenBack", { title: changed.title }) }));

  const fields = typed ?? { query: found.data?.query ?? "", year: found.data?.year?.toString() ?? "" };
  const writing = pick.isPending || takeBack.isPending;
  /** What the fields say is being searched for. A search for something else may take its place. */
  const searching = found.isFetching && typed === asked;
  const refused = isApiError(found.error, 400) && typed === asked;

  const wrongIn = ({ query, year }: Typed): Partial<Typed> => ({
    query: query.trim() ? undefined : t("match.queryRequired"),
    year: !year || /^[1-9]\d{3}$/.test(year) ? undefined : t("match.yearWrong"),
  });
  const edit = (change: Partial<Typed>) => setTyped({ ...fields, ...change });
  // Fields nobody has typed in may still be waiting for the first answer.
  const check = useAfterPress((field: keyof Typed) => typed && setWrong((w) => ({ ...w, [field]: wrongIn(fields)[field] })));
  const submit = () => {
    // Enter in a field submits too, whatever the button shows.
    if (writing || searching) return;
    const errors = wrongIn(fields);
    setWrong(errors);
    if (errors.query || errors.year) return;
    pick.reset();
    takeBack.reset();
    setTyped(fields);
    setSearch({ nth: nth + 1, asked: fields });
  };
  // Pressed in a message that goes away with it: focus goes on to a control that stays.
  const tryAgain = () => {
    searchButton.current?.focus();
    void found.refetch();
  };
  const searchAgain = () => {
    searchButton.current?.focus();
    searchButton.current?.form?.requestSubmit();
  };
  const goBack = () => {
    backButton.current?.focus();
    pick.reset();
    takeBack.mutate(undefined, { onSuccess: onClose });
  };

  const entries = found.data?.candidates ?? [];
  const outcome =
    !found.data || found.isPlaceholderData ? null : entries.length > 0 ? t("match.found", { count: entries.length }) : t("match.none", { query: found.data.query });
  useEffect(() => (outcome === null ? undefined : announce(outcome)), [outcome, nth]);

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={t("match.title")}
      description={
        <>
          <span className={s.title}>{item.title}</span>
          {item.matchSource !== undefined && <span className={s.source}>{t(`item.matchSource.${item.matchSource ?? "none"}`)}</span>}
        </>
      }
      wide
    >
      {item.matchSource === "hand" && (
        <div>
          <Button ref={backButton} loading={takeBack.isPending} disabled={pick.isPending} onClick={goBack}>
            {t("match.takeBack")}
          </Button>
          <Trouble failure={takeBack.error && explain(takeBack.error)} onAgain={goBack} />
        </div>
      )}
      <Form
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <FieldRow>
          <Field className={s.query} label={t("match.query")} helper={t("match.queryHelp")} error={wrong.query ?? (refused && refusalText(found.error))}>
            {(props) => (
              <TextInput
                {...props}
                value={fields.query}
                maxLength={MAX_QUERY}
                autoComplete="off"
                onChange={(e) => edit({ query: e.target.value })}
                onBlur={() => check("query")}
              />
            )}
          </Field>
          <Field className={s.year} label={t("match.year")} optional={t("common.optional")} helper={t("match.yearHelp")} error={wrong.year}>
            {(props) => (
              <TextInput
                {...props}
                value={fields.year}
                maxLength={4}
                inputMode="numeric"
                autoComplete="off"
                onChange={(e) => edit({ year: e.target.value })}
                onBlur={() => check("year")}
              />
            )}
          </Field>
        </FieldRow>
        <div>
          <Button ref={searchButton} type="submit" variant="primary" loading={searching} disabled={writing}>
            {t("match.search")}
          </Button>
        </div>
      </Form>
      {found.data?.nfoTitle && (
        <Notice icon={NotebookText} tone="info" className={s.nfo}>
          {t("match.nfoTitle", { name: found.data.nfoTitle })}
        </Notice>
      )}
      {!found.data ? (
        found.error ? (
          // A refused query is said at its field.
          !isApiError(found.error, 400) && <SearchFailed error={found.error} failure={explain(found.error)} onRetry={tryAgain} />
        ) : (
          <Delayed>
            <EntriesSkeleton />
          </Delayed>
        )
      ) : entries.length === 0 ? (
        <EmptyState title={t("match.none", { query: found.data.query })}>{t("match.noneHelp")}</EmptyState>
      ) : (
        <ul className={s.entries} aria-label={t("match.entries")} data-nav-group="grid">
          {entries.map((entry) => {
            const mine = pick.variables?.id === entry.id;
            return (
              <Entry
                key={entry.id}
                entry={entry}
                name={nameOf(entry)}
                busy={mine && pick.isPending}
                // An entry of the last search isn't an answer to this one.
                blocked={writing || found.isPlaceholderData}
                failure={mine && pick.error ? explain(pick.error) : null}
                onPick={() => {
                  takeBack.reset();
                  pick.mutate(entry, { onSuccess: onClose });
                }}
                onSearchAgain={hasCode(pick.error, "entry_not_found") ? searchAgain : undefined}
              />
            );
          })}
        </ul>
      )}
    </Dialog>
  );
}

/** An entry: pressing it picks it. It stays focusable while it can't be pressed, so focus isn't lost. */
function Entry({
  entry,
  name,
  busy,
  blocked,
  failure,
  onPick,
  onSearchAgain,
}: {
  entry: MatchCandidate;
  name: string;
  busy: boolean;
  blocked: boolean;
  failure: Failure | null;
  onPick: () => void;
  onSearchAgain?: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const row = useRef<HTMLButtonElement>(null);
  const working = t("common.working");
  useEffect(() => (busy ? announce(working) : undefined), [busy, working]);
  const press = () => {
    row.current?.focus();
    if (!blocked) onPick();
  };
  return (
    <li>
      <button
        ref={row}
        type="button"
        className={s.entry}
        aria-describedby={failure ? `${id}-trouble` : undefined}
        aria-busy={busy || undefined}
        aria-disabled={blocked || undefined}
        onClick={press}
      >
        <UrlArtwork src={entry.posterUrl ?? null} shape="poster" className={s.poster} />
        <span className={s.text}>
          <span className={s.head}>
            <span className={s.name}>{name}</span>
            {entry.current && <Badge>{t("match.current")}</Badge>}
          </span>
          {entry.originalTitle && <span className={s.original}>{entry.originalTitle}</span>}
          {entry.overview && <span className={s.overview}>{entry.overview}</span>}
        </span>
        <span className={cx(s.end, busy && shared.spin)}>
          <Icon icon={busy ? LoaderCircle : ChevronRight} size="md" />
        </span>
      </button>
      <Trouble id={`${id}-trouble`} failure={failure} onAgain={press}>
        {onSearchAgain && (
          <Button size="sm" onClick={onSearchAgain}>
            {t("match.searchAgain")}
          </Button>
        )}
      </Trouble>
    </li>
  );
}

/** Why a pick, or taking one back, didn't work: under what was pressed, with the way on (`children` adds one). */
function Trouble({ id, failure, onAgain, children }: { id?: string; failure: Failure | null; onAgain: () => void; children?: ReactNode }) {
  const { t } = useTranslation();
  return (
    <div className={failure ? s.trouble : undefined}>
      <div id={id} className={s.why}>
        <FormError>{failure?.title}</FormError>
        {failure?.help && <p className={shared.mutedSmall}>{failure.help}</p>}
      </div>
      {failure && (
        <div className={s.actions}>
          {failure.again && (
            <Button size="sm" onClick={onAgain}>
              {t("common.retry")}
            </Button>
          )}
          {children}
          <SettingLink setting={failure.setting} />
        </div>
      )}
    </div>
  );
}

function SearchFailed({ error, failure, onRetry }: { error: unknown; failure: Failure; onRetry: () => void }) {
  return (
    <ErrorState
      error={error}
      // Without words of its own the error's usual ones are the heading.
      title={failure.help && failure.title}
      body={failure.help}
      onRetry={failure.again ? onRetry : undefined}
      action={<SettingLink setting={failure.setting} />}
    />
  );
}

/** To the setting (`section.key`) a failure is about. It takes the dialog's place in the history, so Back leads to the title. */
function SettingLink({ setting }: { setting: string | undefined }) {
  const { t } = useTranslation();
  if (!setting) return null;
  return (
    <Button asChild size="sm">
      <Link to={`/admin/libraries?field=${setting}`} replace>
        {t("match.openSetting")}
      </Link>
    </Button>
  );
}

function EntriesSkeleton() {
  return (
    <ul className={s.entries} aria-hidden="true">
      {Array.from({ length: 3 }, (_, i) => (
        <li key={i} className={s.entry}>
          <Skeleton className={s.skeletonPoster} />
          <span className={s.text}>
            <SkeletonText lines={3} />
          </span>
        </li>
      ))}
    </ul>
  );
}
