import type { ActiveSession } from "@truckbed/api-client";
import { Ellipsis, MessageSquare } from "lucide-react";
import { useId, useState, type FormEvent, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { isApiError } from "@/api/client";
import { useActivity, useLibraries, useLibraryMutations, useMessageEveryone, usePlaybackSessions, useSendMessage, useStopSession } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { Dialog } from "@/components/Dialog";
import { Field, Form, FormError, TextArea } from "@/components/Field";
import { Menu, MenuItem } from "@/components/Menu";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import "@/i18n/admin";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatClock, formatDate, joinMeta } from "@/lib/format";
import { useCan } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { IndexProgress } from "@/routes/admin/IndexProgress";
import { ScanProgress } from "@/routes/admin/ScanProgress";
import shared from "@/styles/shared.module.css";
import s from "./Ops.module.css";

/**
 * Server → Activity (DESIGN.md §9 "long-running work", §10): library scans with determinate
 * progress and the full library index with Pause / Resume (for `manage_libraries`), and what's
 * playing right now, direct play included (for `manage_users`): who, on which device, from
 * where, since when and how, with a way to message a viewer, message everyone watching, or
 * stop a stream with an optional message. A remote stream (from outside the local networks) is
 * marked, since it counts toward its account's remote stream limit. Updates live (events),
 * polling as a fallback.
 */

/** The longest message to a player, as the server allows it. */
const MESSAGE_MAX = 500;

const GPU = /vaapi|nvenc|qsv|amf|videotoolbox|v4l2|cuda/i;

/** What the player last said it was doing: the word and its badge tone. */
const STATES = {
  playing: { label: "admin.activity.playing", tone: "success" },
  paused: { label: "admin.activity.paused", tone: "neutral" },
  buffering: { label: "admin.activity.buffering", tone: "info" },
} as const satisfies Record<ActiveSession["state"], unknown>;

/** The columns shown until the viewer picks others; a phone has room for two. */
const DEFAULT_COLUMNS = ["what", "who", "state", "how"];
const PHONE_COLUMNS = ["what", "who"];

function titleOf(x: ActiveSession): string {
  return x.seriesTitle ? joinMeta([x.seriesTitle, episodeLabel(x.seasonNumber, x.episodeNumber), x.itemTitle]) : (x.itemTitle ?? "");
}

export default function Activity() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  // Scans and the index are library work; what's playing belongs to whoever manages users.
  const seesLibraryWork = useCan("manage_libraries");
  const seesPlayback = useCan("manage_users");
  const activity = useActivity(seesLibraryWork);
  const libraries = useLibraries();
  const lm = useLibraryMutations();
  const sessions = usePlaybackSessions(seesPlayback);
  const [stopping, setStopping] = useState<ActiveSession | null>(null);
  /** Who the message dialog writes to: one playback's viewer, or everyone watching. */
  const [messaging, setMessaging] = useState<ActiveSession | "everyone" | null>(null);
  const hintId = useId();
  const phone = !useMediaQuery("(min-width: 600px)");
  const [picked, setPicked] = useState<string[] | null>(null);
  const visible = picked ?? (phone ? PHONE_COLUMNS : DEFAULT_COLUMNS);
  const list = libraries.data ?? [];
  const nameOf = (id: number) => list.find((l) => l.id === id)?.name ?? "";
  const busy = Boolean(activity.data?.running || activity.data?.queued.length);
  const lastScan = Math.max(0, ...list.map((l) => l.lastScanAt ?? 0));
  const nobodyWatching = sessions.data?.length === 0;

  const columns: Column<ActiveSession>[] = [
    {
      id: "what",
      label: t("activity.colWhat"),
      width: phone ? 180 : 200,
      required: true,
      // Next to the title, so what can be done is on screen whatever columns follow.
      render: (x) => (
        <span className={s.playback}>
          <span className={s.truncate} title={titleOf(x)}>
            {titleOf(x)}
          </span>
          <PlaybackMenu session={x} onMessage={() => setMessaging(x)} onStop={() => setStopping(x)} />
        </span>
      ),
    },
    { id: "who", label: t("activity.colWho"), width: 130, render: (x) => x.username ?? "" },
    { id: "state", label: t("admin.activity.colState"), width: 120, render: (x) => <Badge tone={STATES[x.state].tone}>{t(STATES[x.state].label)}</Badge> },
    {
      id: "network",
      label: t("admin.activity.colNetwork"),
      width: 110,
      render: (x) => (x.remote ? <Badge tone="info">{t("admin.activity.remote")}</Badge> : <span className={shared.muted}>{t("admin.activity.local")}</span>),
    },
    {
      id: "device",
      label: t("admin.activity.colDevice"),
      width: 200,
      render: (x) => {
        const device = joinMeta([x.device || t("admin.activity.unnamedDevice"), x.client]);
        return (
          <span className={s.truncate} title={device}>
            {device}
          </span>
        );
      },
    },
    {
      id: "address",
      label: t("admin.activity.colAddress"),
      width: 160,
      mono: true,
      render: (x) =>
        x.address ? (
          <span className={s.truncate} title={x.address}>
            {x.address}
          </span>
        ) : (
          <span className={shared.muted}>{t("admin.activity.noAddress")}</span>
        ),
    },
    { id: "started", label: t("admin.activity.colStarted"), width: 150, render: (x) => <span title={new Date(x.startedAt).toLocaleString()}>{formatDate(x.startedAt)}</span> },
    {
      id: "how",
      label: t("activity.colHow"),
      width: 170,
      render: (x) =>
        x.mode === "direct"
          ? t("activity.direct")
          : x.mode === "remux"
            ? t("activity.remux")
            : t("activity.transcode", { device: GPU.test(x.encoder) ? t("activity.gpu") : t("activity.cpu") }),
    },
    {
      id: "quality",
      label: t("activity.colQuality"),
      width: 90,
      align: "end",
      render: (x) => {
        // The file as it is: no rendition to name.
        if (x.mode === "direct") return t("admin.activity.original");
        const r = x.renditions.find((r) => r.id === x.rendition);
        return r?.height ? `${r.height}p` : "";
      },
    },
    {
      id: "speed",
      label: t("activity.colSpeed"),
      width: 130,
      align: "end",
      render: (x) => {
        if (x.mode === "direct") return <span className={shared.muted}>{t("admin.activity.notConverting")}</span>;
        if (x.speed === null || x.speed === undefined) return "";
        const slow = x.renditions.find((r) => r.id === x.rendition)?.slow || (x.speed < 1 && !x.throttled);
        return (
          <span className={s.speed}>
            {slow && <Badge tone="warning">{t("activity.slow")}</Badge>}
            {t("activity.speed", { speed: x.speed.toFixed(1) })}
          </span>
        );
      },
    },
    {
      id: "progress",
      label: t("activity.colProgress"),
      width: 160,
      align: "end",
      render: (x) =>
        x.positionMs !== null && x.positionMs !== undefined
          ? x.runtimeMs
            ? t("activity.position", { at: formatClock(x.positionMs), total: formatClock(x.runtimeMs) })
            : formatClock(x.positionMs)
          : "",
    },
  ];

  return (
    <Page
      title={t("server.activity")}
      actions={
        seesLibraryWork &&
        list.length > 0 && (
          <span id="setting-scan-all">
            <Button onClick={() => settle(lm.scanAll.mutateAsync(), () => {}, (e) => toast({ title: errorText(e), tone: "error" }))} loading={lm.scanAll.isPending}>
              {t("admin.libraries.scanAll")}
            </Button>
          </span>
        )
      }
    >
      {seesLibraryWork && (
        <Section title={t("activity.scans")} id="activity-scans">
          {activity.error && !activity.data ? (
            <ErrorState error={activity.error} onRetry={() => void activity.refetch()} />
          ) : busy ? (
            <ScanProgress activity={activity.data} nameOf={nameOf} />
          ) : (
            <p className={shared.mutedSmall}>{lastScan ? t("activity.idleSince", { when: formatDate(lastScan) }) : t("activity.idle")}</p>
          )}
        </Section>
      )}
      {seesLibraryWork && activity.data && (
        <Section title={t("admin.index.title")} id="activity-index">
          <IndexProgress index={activity.data.index} />
        </Section>
      )}
      {seesPlayback && (
        <Section
          title={t("activity.playbackTitle")}
          id="setting-playback"
          actions={
            <>
              {nobodyWatching && (
                <span id={hintId} className={shared.mutedSmall}>
                  {t("admin.activity.nobodyWatching")}
                </span>
              )}
              <Button size="sm" icon={MessageSquare} disabled={!sessions.data?.length} aria-describedby={nobodyWatching ? hintId : undefined} onClick={() => setMessaging("everyone")}>
                {t("admin.activity.messageEveryone")}
              </Button>
            </>
          }
        >
          {sessions.error && !sessions.data ? (
            <ErrorState error={sessions.error} onRetry={() => void sessions.refetch()} />
          ) : !sessions.data ? (
            <Delayed>
              <SkeletonText lines={3} />
            </Delayed>
          ) : sessions.data.length === 0 ? (
            <EmptyState title={t("activity.nothingPlaying")}>{t("activity.nothingPlayingHelp")}</EmptyState>
          ) : (
            <div role="presentation" onKeyDown={onRowKey}>
              <DataTable
                label={t("activity.playbackTitle")}
                columns={columns}
                visible={visible}
                onVisibleChange={setPicked}
                count={sessions.data.length}
                rowAt={(i) => sessions.data[i]}
                rowKey={(x) => x.id}
                onRowOpen={(x) => void navigate(`/item/${x.itemId}`)}
                storageKey="activity-sessions"
              />
            </div>
          )}
        </Section>
      )}
      {stopping && <StopDialog session={stopping} onClose={() => setStopping(null)} />}
      {messaging && <MessageDialog to={messaging} watching={sessions.data?.length ?? 0} onClose={() => setMessaging(null)} />}
    </Page>
  );
}

/**
 * What can be done with a playback. It sits inside a row that opens the title on a click or
 * Enter and moves on with Up and Down: those keys and clicks stay with the button and its menu.
 */
function PlaybackMenu({ session: x, onMessage, onStop }: { session: ActiveSession; onMessage: () => void; onStop: () => void }) {
  const { t } = useTranslation();
  const label = x.username ? t("admin.activity.moreFor", { title: titleOf(x), user: x.username }) : t("admin.activity.moreForTitle", { title: titleOf(x) });
  return (
    <span
      role="presentation"
      className={s.playbackMenu}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === "ArrowDown" || e.key === "ArrowUp") e.stopPropagation();
      }}
    >
      <Menu label={label} trigger={<IconButton icon={Ellipsis} label={label} variant="ghost" size="sm" />}>
        <MenuItem onSelect={onMessage}>{t("activity.message")}</MenuItem>
        <MenuItem danger onSelect={onStop}>
          {t("activity.stop")}
        </MenuItem>
      </Menu>
    </span>
  );
}

/** Towards the row's end goes from a row to its actions, and back again: a remote has no Tab. */
function onRowKey(e: KeyboardEvent<HTMLElement>) {
  if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const rtl = document.documentElement.dir === "rtl";
  const from = e.target as HTMLElement;
  const row = from.closest<HTMLElement>("[role='row'][tabindex]");
  const to =
    e.key === (rtl ? "ArrowLeft" : "ArrowRight") && from === row
      ? row.querySelector<HTMLElement>("button")
      : e.key === (rtl ? "ArrowRight" : "ArrowLeft") && from !== row
        ? row
        : null;
  if (!to) return;
  e.preventDefault();
  to.focus();
}

/** A message's text, or why it can't be sent: empty after trimming, or too long. */
function checkMessage(text: string, required: boolean): "required" | "tooLong" | null {
  const trimmed = text.trim();
  if (!trimmed) return required ? "required" : null;
  return [...trimmed].length > MESSAGE_MAX ? "tooLong" : null;
}

/** The text field both dialogs share, with what's wrong with it under it. */
function MessageField({
  label,
  helper,
  value,
  onChange,
  problem,
  optional,
}: {
  label: string;
  helper: string;
  value: string;
  onChange: (value: string) => void;
  problem: "required" | "tooLong" | null;
  optional?: boolean;
}) {
  const { t } = useTranslation();
  const error = problem === "required" ? t("admin.activity.messageRequired") : problem === "tooLong" ? t("admin.activity.messageTooLong", { max: MESSAGE_MAX }) : undefined;
  return (
    <Field label={label} helper={helper} error={error} optional={optional ? t("common.optional") : undefined}>
      {(p) => <TextArea {...p} rows={4} value={value} onChange={(e) => onChange(e.target.value)} autoFocus />}
    </Field>
  );
}

/** Stop a playback, optionally with a message its viewer sees with the "stopped" notice. */
function StopDialog({ session, onClose }: { session: ActiveSession; onClose: () => void }) {
  const { t } = useTranslation();
  const formId = useId();
  const stop = useStopSession();
  const [text, setText] = useState("");
  const [checked, setChecked] = useState(false);
  const problem = checked ? checkMessage(text, false) : null;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setChecked(true);
    if (checkMessage(text, false)) return;
    settle(stop.mutateAsync({ session: session.id, message: text.trim() || null }), () => {
      toast({ title: t("activity.stopped", { title: titleOf(session) }) });
      onClose();
    });
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("activity.stopTitle", { title: titleOf(session), user: session.username ?? "" })}
      description={t("activity.stopConsequence")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form={formId} variant="dangerSolid" loading={stop.isPending}>
            {t("activity.stop")}
          </Button>
        </>
      }
    >
      <Form id={formId} onSubmit={submit}>
        <MessageField label={t("admin.activity.stopMessage")} helper={t("admin.activity.stopMessageHelp", { max: MESSAGE_MAX })} value={text} onChange={setText} problem={problem} optional />
        <FormError>{stop.error ? (isApiError(stop.error, 404) ? t("admin.activity.playbackEnded") : errorText(stop.error)) : null}</FormError>
      </Form>
    </Dialog>
  );
}

/** A message to one playback's viewer, or to everyone watching; it shows over their picture. */
function MessageDialog({ to, watching, onClose }: { to: ActiveSession | "everyone"; watching: number; onClose: () => void }) {
  const { t } = useTranslation();
  const formId = useId();
  const one = useSendMessage();
  const all = useMessageEveryone();
  const [text, setText] = useState("");
  const [checked, setChecked] = useState(false);
  const problem = checked ? checkMessage(text, true) : null;
  const busy = one.isPending || all.isPending;
  const error = to === "everyone" ? all.error : one.error;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setChecked(true);
    if (checkMessage(text, true)) return;
    if (to === "everyone") {
      settle(all.mutateAsync(text.trim()), ({ sent }) => {
        toast({ title: sent ? t("admin.activity.sentEveryone", { count: sent }) : t("admin.activity.sentNobody") });
        onClose();
      });
    } else {
      settle(one.mutateAsync({ session: to.id, text: text.trim() }), () => {
        toast({ title: to.username ? t("admin.activity.sentTo", { user: to.username }) : t("admin.activity.sent") });
        onClose();
      });
    }
  };
  const title =
    to === "everyone" ? t("admin.activity.messageEveryone") : to.username ? t("admin.activity.messageTitle", { user: to.username }) : t("admin.activity.messageTitleNoUser");
  const description = to === "everyone" ? t("admin.activity.messageEveryoneBody", { count: watching }) : t("admin.activity.messageBody", { title: titleOf(to) });
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={title}
      description={description}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form={formId} variant="primary" loading={busy}>
            {t("admin.activity.send")}
          </Button>
        </>
      }
    >
      <Form id={formId} onSubmit={submit}>
        <MessageField label={t("activity.message")} helper={t("admin.activity.messageHelp", { max: MESSAGE_MAX })} value={text} onChange={setText} problem={problem} />
        <FormError>{error ? (isApiError(error, 404) ? t("admin.activity.playbackEnded") : errorText(error)) : null}</FormError>
      </Form>
    </Dialog>
  );
}
