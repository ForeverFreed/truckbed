import type { TFunction } from "i18next";
import { Bell, BellRing, Mail, MessageSquare, Plus, Send, Webhook, type LucideIcon } from "lucide-react";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { isApiError } from "@/api/client";
import {
  useCreateDestination,
  useDeleteDestination,
  useDestinations,
  useNotificationOptions,
  useTestDestination,
  useUpdateDestination,
  type Destination,
  type DestinationKind,
  type NotificationEvent,
  type NotificationGroup,
  type NotificationOptions,
  type UpdateDestination,
} from "@/api/notifications";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Checkbox, RadioGroup, Switch } from "@/components/Toggle";
import { cx } from "@/lib/cx";
import { errorText, refusalText } from "@/lib/errors";
import { joinMeta } from "@/lib/format";
import { useHolds } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import n from "./Notifications.module.css";
import "@/i18n/admin";

/**
 * Server → Notifications (DESIGN.md §11), for the `notifications` area: where the server tells its
 * owner what happens. Each destination has a kind, its own events and an on/off switch, with
 * Send test, Edit and Delete. A destination's secret (webhook URL, bot token, access token) is
 * never shown again: leaving it empty in an edit keeps it.
 */

const MAX_NAME = 64;
const NTFY_DEFAULT = "https://ntfy.sh";
/** The generic webhook's body, documented. */
const WEBHOOK_DOCS = "https://github.com/ForeverFreed/truckbed/blob/main/docs/settings.md#notification-webhooks";
/** Where the server's email is set up. */
const EMAIL_SETTINGS = "/admin/users?field=email.smtp_host";

const ICONS = {
  discord: MessageSquare,
  ntfy: Bell,
  telegram: Send,
  email: Mail,
  webhook: Webhook,
} as const satisfies Record<DestinationKind, LucideIcon>;

const KIND = {
  discord: "admin.notifications.kind.discord",
  ntfy: "admin.notifications.kind.ntfy",
  telegram: "admin.notifications.kind.telegram",
  email: "admin.notifications.kind.email",
  webhook: "admin.notifications.kind.webhook",
} as const satisfies Record<DestinationKind, string>;

const KIND_HELP = {
  discord: "admin.notifications.kindHelp.discord",
  ntfy: "admin.notifications.kindHelp.ntfy",
  telegram: "admin.notifications.kindHelp.telegram",
  email: "admin.notifications.kindHelp.email",
  webhook: "admin.notifications.kindHelp.webhook",
} as const satisfies Record<DestinationKind, string>;

const EVENT = {
  playback_started: "admin.notifications.event.playback_started",
  playback_stopped: "admin.notifications.event.playback_stopped",
  titles_added: "admin.notifications.event.titles_added",
  sign_up: "admin.notifications.event.sign_up",
  invite_used: "admin.notifications.event.invite_used",
  sign_in_lockout: "admin.notifications.event.sign_in_lockout",
  scan_failed: "admin.notifications.event.scan_failed",
  transcode_failed: "admin.notifications.event.transcode_failed",
  plugin_stopped: "admin.notifications.event.plugin_stopped",
} as const satisfies Record<NotificationEvent, string>;

const EVENT_HELP = {
  playback_started: "admin.notifications.eventHelp.playback_started",
  playback_stopped: "admin.notifications.eventHelp.playback_stopped",
  titles_added: "admin.notifications.eventHelp.titles_added",
  sign_up: "admin.notifications.eventHelp.sign_up",
  invite_used: "admin.notifications.eventHelp.invite_used",
  sign_in_lockout: "admin.notifications.eventHelp.sign_in_lockout",
  scan_failed: "admin.notifications.eventHelp.scan_failed",
  transcode_failed: "admin.notifications.eventHelp.transcode_failed",
  plugin_stopped: "admin.notifications.eventHelp.plugin_stopped",
} as const satisfies Record<NotificationEvent, string>;

const GROUP = {
  playback: "admin.notifications.group.playback",
  library: "admin.notifications.group.library",
  accounts: "admin.notifications.group.accounts",
  problems: "admin.notifications.group.problems",
} as const satisfies Record<NotificationGroup, string>;

/** "Discord · 3 events", what each row says under its name. */
function summary(t: TFunction, d: Destination): string {
  const where = d.kind === "ntfy" ? d.topic : d.kind === "telegram" ? d.chatId : d.kind === "email" ? d.email : null;
  return joinMeta([
    t(KIND[d.kind]),
    where,
    d.events.length === 0 ? t("admin.notifications.noEvents") : t("admin.notifications.eventCount", { count: d.events.length }),
  ]);
}

export default function NotificationsPage() {
  const { t } = useTranslation();
  const destinations = useDestinations();
  const options = useNotificationOptions();
  const remove = useDeleteDestination();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Destination | null>(null);
  const [deleting, setDeleting] = useState<Destination | null>(null);
  const list = destinations.data ?? [];
  const add = (
    <span id="setting-add-destination">
      <Button icon={Plus} variant={list.length === 0 ? "primary" : "secondary"} onClick={() => setCreating(true)}>
        {t("server.addDestination")}
      </Button>
    </span>
  );

  return (
    <Page title={t("server.notifications")} actions={destinations.data && list.length > 0 ? add : undefined}>
      <p className={shared.mutedSmall}>{t("admin.notifications.intro")}</p>
      {(destinations.error && !destinations.data) || (options.error && !options.data) ? (
        <ErrorState
          error={destinations.error ?? options.error}
          onRetry={() => {
            void destinations.refetch();
            void options.refetch();
          }}
        />
      ) : !destinations.data || !options.data ? (
        <Delayed>
          <SkeletonText lines={4} />
        </Delayed>
      ) : list.length === 0 ? (
        <EmptyState title={t("admin.notifications.emptyTitle")} action={add}>
          {t("admin.notifications.emptyBody")}
        </EmptyState>
      ) : (
        <ul className={s.list}>
          {list.map((d) => (
            <DestinationRow key={d.id} destination={d} onEdit={() => setEditing(d)} onDelete={() => setDeleting(d)} />
          ))}
        </ul>
      )}
      {creating && options.data && <DestinationDialog options={options.data} onClose={() => setCreating(false)} />}
      {editing && options.data && <DestinationDialog key={editing.id} destination={editing} options={options.data} onClose={() => setEditing(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => {
          if (!o) {
            setDeleting(null);
            remove.reset();
          }
        }}
        title={t("admin.notifications.deleteTitle", { name: deleting?.name ?? "" })}
        consequence={t("admin.notifications.deleteConsequence")}
        confirmLabel={t("admin.notifications.delete")}
        busy={remove.isPending}
        error={remove.error ? <FormError>{errorText(remove.error)}</FormError> : null}
        onConfirm={() =>
          deleting &&
          settle(remove.mutateAsync(deleting.id), () => {
            toast({ title: t("admin.notifications.deleted", { name: deleting.name }) });
            setDeleting(null);
          })
        }
      />
    </Page>
  );
}

/** One destination: what it is, whether it works, and Send test, Edit and Delete. */
function DestinationRow({ destination: d, onEdit, onDelete }: { destination: Destination; onEdit: () => void; onDelete: () => void }) {
  const { t } = useTranslation();
  const test = useTestDestination();
  // The test's outcome, in a line that stays mounted so screen readers hear it change.
  const result = test.isPending
    ? t("admin.notifications.testSending")
    : test.error
      ? t("admin.notifications.testFailed", { error: errorText(test.error) })
      : test.data
        ? test.data.ok
          ? t("admin.notifications.testSent", { name: d.name })
          : t("admin.notifications.testFailed", { error: test.data.error ?? "" })
        : "";
  const failed = test.error !== null || test.data?.ok === false;
  return (
    <li className={cx(s.listItem, n.row)} data-destination={d.name}>
      <Icon icon={ICONS[d.kind]} size="lg" className={s.listIcon} />
      <div className={cx(s.listMain, n.main)}>
        <div className={s.listTitle}>
          <h2 className={s.listName}>{d.name}</h2>
          {!d.enabled && <Badge>{t("admin.notifications.off")}</Badge>}
          {d.lastError && <Badge tone="warning">{t("admin.notifications.failing")}</Badge>}
        </div>
        <p className={shared.mutedSmall}>{summary(t, d)}</p>
        {d.lastError && <p className={shared.mutedSmall}>{t("admin.notifications.lastError", { error: d.lastError })}</p>}
        <p className={failed ? n.testFailed : shared.mutedSmall} role="status" data-test-result>
          {result}
        </p>
      </div>
      <div className={cx(s.listActions, n.actions)}>
        <Button size="sm" icon={BellRing} loading={test.isPending} onClick={() => test.mutate(d.id)}>
          <SpokenLabel spoken={t("admin.notifications.sendTestNamed", { name: d.name })}>{t("admin.notifications.sendTest")}</SpokenLabel>
        </Button>
        <Button size="sm" onClick={onEdit}>
          <SpokenLabel spoken={t("admin.notifications.editNamed", { name: d.name })}>{t("admin.notifications.edit")}</SpokenLabel>
        </Button>
        <Button size="sm" variant="danger" onClick={onDelete}>
          <SpokenLabel spoken={t("admin.notifications.deleteNamed", { name: d.name })}>{t("admin.notifications.delete")}</SpokenLabel>
        </Button>
      </div>
    </li>
  );
}

type Errors = { name?: string; secret?: string; serverUrl?: string; topic?: string; chatId?: string; email?: string; form?: string };

/** Add a destination, or change one. Its kind is picked when it's added and stays. */
function DestinationDialog({ destination, options, onClose }: { destination?: Destination; options: NotificationOptions; onClose: () => void }) {
  const { t } = useTranslation();
  const create = useCreateDestination();
  const update = useUpdateDestination();
  const stillOpen = useStillMounted();
  const managesEmail = useHolds("email");
  const [name, setName] = useState(destination?.name ?? "");
  const [kind, setKind] = useState<DestinationKind>(destination?.kind ?? "discord");
  const [enabled, setEnabled] = useState(destination?.enabled ?? true);
  const [events, setEvents] = useState<NotificationEvent[]>(destination?.events ?? ["playback_started", "titles_added", "scan_failed", "transcode_failed", "plugin_stopped"]);
  const [serverUrl, setServerUrl] = useState(destination?.serverUrl ?? NTFY_DEFAULT);
  const [topic, setTopic] = useState(destination?.topic ?? "");
  const [chatId, setChatId] = useState(destination?.chatId ?? "");
  const [email, setEmail] = useState(destination?.email ?? "");
  // One draft per kind: what was typed for one service must never be sent to another.
  const [secrets, setSecrets] = useState<Partial<Record<DestinationKind, string>>>({});
  const secret = secrets[kind] ?? "";
  const setSecret = (value: string) => setSecrets({ ...secrets, [kind]: value });
  const [clearSecret, setClearSecret] = useState(false);
  const [errors, setErrors] = useState<Errors>({});
  const pending = create.isPending || update.isPending;
  // An edit without a new secret keeps the saved one.
  const secretKept = destination?.secretSet === true && !clearSecret;
  const groups: NotificationGroup[] = [];
  for (const e of options.events) if (!groups.includes(e.group)) groups.push(e.group);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    const errs: Errors = {};
    if (!trimmed) errs.name = t("admin.notifications.nameRequired");
    else if (trimmed.length > MAX_NAME) errs.name = t("admin.notifications.nameTooLong", { max: MAX_NAME });
    const needsSecret = kind === "discord" || kind === "webhook" || kind === "telegram";
    if (needsSecret && !secret.trim() && !secretKept)
      errs.secret = kind === "telegram" ? t("admin.notifications.botTokenRequired") : t("admin.notifications.urlRequired");
    if (kind === "ntfy" && !serverUrl.trim()) errs.serverUrl = t("admin.notifications.serverRequired");
    if (kind === "ntfy" && !topic.trim()) errs.topic = t("admin.notifications.topicRequired");
    if (kind === "telegram" && !chatId.trim()) errs.chatId = t("admin.notifications.chatRequired");
    if (kind === "email" && !email.trim()) errs.email = t("admin.notifications.emailRequired");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    const fields = {
      name: trimmed,
      enabled,
      events,
      serverUrl: kind === "ntfy" ? serverUrl.trim() : undefined,
      topic: kind === "ntfy" ? topic.trim() : undefined,
      chatId: kind === "telegram" ? chatId.trim() : undefined,
      email: kind === "email" ? email.trim() : undefined,
      secret: secret.trim() || undefined,
    };
    const saved = (title: string) => {
      toast({ title });
      if (stillOpen()) onClose();
    };
    const failed = (err: unknown) => {
      const problem: Errors =
        isApiError(err, 409) && err.code !== "destination_limit"
          ? { name: t("admin.notifications.nameTaken") }
          : isApiError(err, 400) && err.code === "secret_required"
            ? { secret: t("admin.notifications.tokenAgain") }
            : { form: refusalText(err) };
      if (stillOpen()) setErrors(problem);
      else toast({ title: Object.values(problem)[0] ?? refusalText(err), tone: "error" });
    };
    if (destination) {
      const body: { id: number } & UpdateDestination = { id: destination.id, ...fields, clearSecret: clearSecret && !fields.secret };
      settle(
        update.mutateAsync(body),
        () => saved(t("admin.notifications.saved", { name: trimmed })),
        failed,
      );
    } else
      settle(
        create.mutateAsync({ ...fields, kind }),
        () => saved(t("admin.notifications.created", { name: trimmed })),
        failed,
      );
  };

  const secretHelp = (help: string) => (secretKept ? t("admin.notifications.secretKept") : help);

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={destination ? t("admin.notifications.editTitle", { name: destination.name }) : t("server.addDestination")}
      description={destination ? undefined : t("admin.notifications.addBody")}
      wide
    >
      <Form onSubmit={submit}>
        <Field label={t("admin.notifications.name")} helper={t("admin.notifications.nameHelp")} error={errors.name}>
          {(p) => <TextInput {...p} value={name} onChange={(e) => setName(e.target.value)} maxLength={MAX_NAME} autoComplete="off" autoFocus />}
        </Field>
        {destination ? (
          <p className={shared.mutedSmall}>{t("admin.notifications.kindFixed", { kind: t(KIND[destination.kind]) })}</p>
        ) : (
          <RadioGroup<DestinationKind>
            label={t("admin.notifications.kindLabel")}
            value={kind}
            onValueChange={(k) => {
              setKind(k);
              setErrors({ ...errors, secret: undefined });
            }}
            options={options.kinds.map((k) => {
              const unavailable = k === "email" && !options.emailAvailable;
              return {
                value: k,
                label: t(KIND[k]),
                disabled: unavailable,
                description: unavailable ? (
                  <>
                    {t("admin.notifications.emailUnavailable")} {managesEmail && <Link to={EMAIL_SETTINGS}>{t("admin.notifications.setUpEmail")}</Link>}
                  </>
                ) : (
                  t(KIND_HELP[k])
                ),
              };
            })}
          />
        )}
        {(kind === "discord" || kind === "webhook") && (
          <Field
            label={kind === "discord" ? t("admin.notifications.discordUrl") : t("admin.notifications.webhookUrl")}
            helper={
              secretKept ? (
                t("admin.notifications.secretKept")
              ) : kind === "discord" ? (
                t("admin.notifications.discordHelp")
              ) : (
                <>
                  {t("admin.notifications.webhookHelp")}{" "}
                  <a href={WEBHOOK_DOCS} target="_blank" rel="noreferrer">
                    {t("admin.notifications.webhookDocs")}
                  </a>
                </>
              )
            }
            error={errors.secret}
          >
            {(p) => <TextInput {...p} type="password" mono autoComplete="off" spellCheck={false} value={secret} onChange={(e) => setSecret(e.target.value)} />}
          </Field>
        )}
        {kind === "ntfy" && (
          <>
            <FieldRow>
              <Field label={t("admin.notifications.serverUrl")} helper={t("admin.notifications.serverUrlHelp")} error={errors.serverUrl}>
                {(p) => <TextInput {...p} type="url" mono autoComplete="off" spellCheck={false} value={serverUrl} onChange={(e) => setServerUrl(e.target.value)} />}
              </Field>
              <Field label={t("admin.notifications.topic")} helper={t("admin.notifications.topicHelp")} error={errors.topic}>
                {(p) => <TextInput {...p} mono autoComplete="off" spellCheck={false} maxLength={64} value={topic} onChange={(e) => setTopic(e.target.value)} />}
              </Field>
            </FieldRow>
            <Field label={t("admin.notifications.token")} optional={t("common.optional")} helper={secretHelp(t("admin.notifications.tokenHelp"))} error={errors.secret}>
              {(p) => (
                <TextInput {...p} type="password" mono autoComplete="off" spellCheck={false} value={secret} disabled={clearSecret} onChange={(e) => setSecret(e.target.value)} />
              )}
            </Field>
            {destination?.secretSet && <Checkbox label={t("admin.notifications.removeToken")} checked={clearSecret} onCheckedChange={setClearSecret} />}
          </>
        )}
        {kind === "telegram" && (
          <FieldRow>
            <Field label={t("admin.notifications.botToken")} helper={secretHelp(t("admin.notifications.botTokenHelp"))} error={errors.secret}>
              {(p) => <TextInput {...p} type="password" mono autoComplete="off" spellCheck={false} value={secret} onChange={(e) => setSecret(e.target.value)} />}
            </Field>
            <Field label={t("admin.notifications.chatId")} helper={t("admin.notifications.chatIdHelp")} error={errors.chatId}>
              {(p) => <TextInput {...p} mono autoComplete="off" spellCheck={false} maxLength={64} value={chatId} onChange={(e) => setChatId(e.target.value)} />}
            </Field>
          </FieldRow>
        )}
        {kind === "email" && (
          <Field label={t("admin.notifications.emailTo")} helper={t("admin.notifications.emailHelp")} error={errors.email}>
            {(p) => (
              <TextInput {...p} type="email" autoComplete="off" autoCapitalize="none" spellCheck={false} value={email} onChange={(e) => setEmail(e.target.value)} />
            )}
          </Field>
        )}
        <Switch label={t("admin.notifications.enabled")} description={t("admin.notifications.enabledHelp")} checked={enabled} onCheckedChange={setEnabled} />
        <fieldset className={s.paths}>
          <legend className={s.legend}>{t("admin.notifications.events")}</legend>
          <p className={shared.mutedSmall}>{t("admin.notifications.eventsHelp")}</p>
          {groups.map((group) => (
            <fieldset key={group} className={s.paths} data-event-group={group}>
              <legend className={s.legend}>{t(GROUP[group])}</legend>
              <div className={n.events}>
                {options.events
                  .filter((e) => e.group === group)
                  .map(({ event }) => (
                    <Checkbox
                      key={event}
                      label={t(EVENT[event])}
                      description={t(EVENT_HELP[event])}
                      checked={events.includes(event)}
                      onCheckedChange={(on) => setEvents((held) => (on ? [...held.filter((x) => x !== event), event] : held.filter((x) => x !== event)))}
                    />
                  ))}
              </div>
            </fieldset>
          ))}
        </fieldset>
        <FormError>{errors.form}</FormError>
        <div className={s.formActions}>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={pending}>
            {destination ? t("common.save") : t("admin.notifications.create")}
          </Button>
        </div>
      </Form>
    </Dialog>
  );
}
