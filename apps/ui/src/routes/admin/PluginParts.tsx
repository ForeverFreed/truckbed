import type { ServerEvent } from "@truckbed/api-client";
import { AppWindow, Bell, CircleAlert, CircleCheck, CircleOff, Database, Ellipsis, FileCode, Globe, Route, ShieldAlert, SlidersHorizontal, TriangleAlert } from "lucide-react";
import type { TFunction } from "i18next";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { hasCode } from "@/api/client";
import { usePluginMutations, usePlugins, type Capabilities, type Plugin, type PluginRoute, type PluginUi, type UiSlotName } from "@/api/plugins";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { FormError } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Menu, MenuItem, MenuLinkItem, MenuSeparator } from "@/components/Menu";
import { Notice } from "@/components/Notice";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { useHolds, type Permission } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import shared from "@/styles/shared.module.css";
import s from "./Plugins.module.css";
import "@/i18n/admin";

/**
 * Pieces the plugins list and a plugin's page share (DESIGN.md §11.2): the state badge, the
 * error line, what a plugin may do in plain words, and its controls (turn on through the
 * approval dialog, turn off, remove behind a confirmation).
 */

/** A network capability that means "any host". */
const ANY_HOST = "*";

/** Turned off automatically after crashing 3 times in a row (the server keeps the last error). */
const stoppedAfterCrash = (p: Plugin) => p.state === "disabled" && Boolean(p.error);

export function StateBadge({ plugin: p }: { plugin: Plugin }) {
  const { t } = useTranslation();
  if (stoppedAfterCrash(p)) return <Badge tone="danger" icon={CircleAlert}>{t("admin.plugins.stateStopped")}</Badge>;
  switch (p.state) {
    case "enabled":
      return <Badge tone="success" icon={CircleCheck}>{t("admin.plugins.stateOn")}</Badge>;
    case "needs_approval":
      return <Badge tone="warning" icon={TriangleAlert}>{t("admin.plugins.stateApproval")}</Badge>;
    case "misconfigured":
      return <Badge tone="warning" icon={SlidersHorizontal}>{t("admin.plugins.stateSettings")}</Badge>;
    default:
      return <Badge icon={CircleOff}>{t("admin.plugins.stateOff")}</Badge>;
  }
}

/** "reacts to server events, finds metadata, runs tasks" (empty when it says nothing). */
export function providesList(p: Plugin, t: TFunction): string {
  const words: Record<string, string> = {
    events: t("admin.plugins.providesEvents"),
    metadata: t("admin.plugins.providesMetadata"),
    tasks: t("admin.plugins.providesTasks"),
    routes: t("admin.plugins.providesRoutes"),
    ui: t("admin.plugins.providesUi"),
  };
  return p.provides.map((x) => words[x] ?? x).join(", ");
}

/** Why a plugin isn't doing its job, in plain words, with the server's text under Details. */
export function PluginProblem({ plugin: p, here }: { plugin: Plugin; here?: boolean }) {
  const { t } = useTranslation();
  const summary = stoppedAfterCrash(p)
    ? t("admin.plugins.errorStopped")
    : p.state === "misconfigured"
      ? here
        ? t("admin.plugins.errorSettingsHere")
        : t("admin.plugins.errorSettings")
      : p.state === "needs_approval"
        ? t("admin.plugins.errorApproval")
        : p.error
          ? t("admin.plugins.errorLast")
          : null;
  if (!summary) return null;
  const severe = stoppedAfterCrash(p) || (p.state === "enabled" && Boolean(p.error));
  return (
    <div className={s.problem}>
      <p className={s.problemLine}>
        <Icon icon={severe ? CircleAlert : TriangleAlert} size="sm" className={severe ? s.iconDanger : s.iconWarning} />
        <span>{summary}</span>
      </p>
      {p.error && (
        <Disclosure summary={t("admin.plugins.details")} size="sm">
          <p className={s.errorText}>{p.error}</p>
        </Disclosure>
      )}
    </div>
  );
}

/** The permission a route needs, by name (`admin.roles.perm`). */
const PERMISSION_LABEL = {
  manage_users: "admin.roles.perm.manage_users",
  manage_libraries: "admin.roles.perm.manage_libraries",
  manage_plugins: "admin.roles.perm.manage_plugins",
} as const satisfies Record<Permission, string>;

/** Where a slot shows, in words (`manifest::UI_SLOTS`). */
const SLOT_LABEL = {
  search_results: "admin.plugins.uiSlot.search_results",
} as const satisfies Record<UiSlotName, string>;

/** A route's address in mono, and who may call it under it. */
function RouteLine({ methods, path, permission }: { methods: string[]; path: string; permission: PluginRoute["permission"] | undefined }) {
  const { t } = useTranslation();
  const who = !permission
    ? t("admin.plugins.routeAnyone")
    : permission === "manage_settings"
      ? t("admin.plugins.routeNeedsEveryArea")
      : t("admin.plugins.routeNeeds", { permission: t(PERMISSION_LABEL[permission]) });
  return (
    <>
      <code className={s.host}>{`${methods.join(", ")} ${path}`}</code>
      <span className={s.routeWho}>{who}</span>
    </>
  );
}

/**
 * What a plugin may do, in plain words. With `granted`, what wasn't approved before is marked
 * New. `routes` lists the addresses a plugin that answers requests serves, and who may call each;
 * `ui` what it adds to the app (slots and pages, and scripts) with the route serving each.
 */
export function CapabilityList({ caps, granted, routes = [], ui }: { caps: Capabilities; granted?: Capabilities; routes?: PluginRoute[]; ui?: PluginUi }) {
  const { t } = useTranslation();
  const network = caps.network ?? [];
  const events = caps.events ?? [];
  const any = network.includes(ANY_HOST);
  const isNew = (list: string[] | undefined, value: string) => granted !== undefined && !(list ?? []).includes(value) && !(list ?? []).includes(ANY_HOST);
  const newBadge = (
    <span className={s.newMark}>
      <Badge tone="info">{t("admin.plugins.new")}</Badge>
    </span>
  );
  if (network.length === 0 && !caps.storage && events.length === 0 && !caps.routes && !caps.ui && !caps.scripts) return <p className={shared.mutedSmall}>{t("admin.plugins.approveNothing")}</p>;
  // A `ui` entry's route is one of `routes` by its exact path (the server checks it at load).
  const permissionOf = (path: string) => routes.find((r) => r.path === path)?.permission;
  return (
    <ul className={s.caps}>
      {network.length > 0 && (
        <li className={s.cap}>
          <Icon icon={Globe} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            {any ? (
              <span>
                {t("admin.plugins.capNetworkAny")}
                {isNew(granted?.network, ANY_HOST) && newBadge}
              </span>
            ) : (
              <>
                <span>{t("admin.plugins.capNetworkSome")}</span>
                <ul className={s.capItems}>
                  {network.map((h) => (
                    <li key={h}>
                      <code className={s.host}>{h}</code>
                      {isNew(granted?.network, h) && newBadge}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </div>
        </li>
      )}
      {caps.storage && (
        <li className={s.cap}>
          <Icon icon={Database} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            <span>
              {t("admin.plugins.capStorage")}
              {granted !== undefined && !granted.storage && newBadge}
            </span>
          </div>
        </li>
      )}
      {events.length > 0 && (
        <li className={s.cap}>
          <Icon icon={Bell} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            <span>{t("admin.plugins.capEvents")}</span>
            <ul className={s.capItems}>
              {events.map((e) => (
                <li key={e}>
                  {eventName(e, t)}
                  {isNew(granted?.events, e) && newBadge}
                </li>
              ))}
            </ul>
          </div>
        </li>
      )}
      {caps.routes && (
        <li className={s.cap}>
          <Icon icon={Route} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            <span>
              {t("admin.plugins.capRoutes")}
              {granted !== undefined && !granted.routes && newBadge}
            </span>
            {routes.length > 0 && (
              <ul className={s.capItems}>
                {routes.map((r) => (
                  <li key={r.path}>
                    <RouteLine methods={r.methods} path={r.path} permission={r.permission} />
                  </li>
                ))}
              </ul>
            )}
          </div>
        </li>
      )}
      {caps.ui && (
        <li className={s.cap}>
          <Icon icon={AppWindow} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            <span>
              {t("admin.plugins.capUi")}
              {granted !== undefined && !granted.ui && newBadge}
            </span>
            {ui && (
              <ul className={s.capItems}>
                {ui.slots.map((slot) => (
                  <li key={`slot-${slot.slot}`}>
                    <span className={s.uiEntry}>{t(SLOT_LABEL[slot.slot], { title: slot.title })}</span>
                    <RouteLine methods={["GET", "POST"]} path={slot.route} permission={permissionOf(slot.route)} />
                  </li>
                ))}
                {ui.pages.map((page) => (
                  <li key={`page-${page.id}`}>
                    <span className={s.uiEntry}>{t("admin.plugins.uiPage", { title: page.title })}</span>
                    <RouteLine methods={["GET"]} path={page.route} permission={permissionOf(page.route)} />
                  </li>
                ))}
              </ul>
            )}
          </div>
        </li>
      )}
      {caps.scripts && (
        <li className={s.cap}>
          <Icon icon={FileCode} size="md" className={s.capIcon} />
          <div className={s.capBody}>
            <span>
              {t("admin.plugins.capScripts")}
              {granted !== undefined && !granted.scripts && newBadge}
            </span>
            {ui && (
              <ul className={s.capItems}>
                {ui.scripts.map((script) => (
                  <li key={script.route}>
                    <RouteLine methods={["GET"]} path={script.route} permission={permissionOf(script.route)} />
                  </li>
                ))}
              </ul>
            )}
          </div>
        </li>
      )}
    </ul>
  );
}

/** The setting that lets the app load approved plugin scripts (Server → Plugins, Plugin settings). */
const ALLOW_SCRIPTS_SETTING = "/admin/plugins?field=plugins.allow_scripts";

/**
 * The warning a plugin with scripts carries wherever it can be approved: its scripts run in the
 * app with the full access of whoever is signed in. Says too when `plugins.allow_scripts` is off,
 * with a way to the setting for someone who may change it (the `plugins` area).
 */
export function ScriptsWarning({ plugin: p, onOpenSetting }: { plugin: Plugin; onOpenSetting?: () => void }) {
  const { t } = useTranslation();
  const plugins = usePlugins(p.capabilities.scripts);
  const managesSettings = useHolds("plugins");
  if (!p.capabilities.scripts) return null;
  const off = plugins.data?.allowScripts === false;
  return (
    <Notice
      icon={ShieldAlert}
      action={
        off &&
        managesSettings && (
          <Link to={ALLOW_SCRIPTS_SETTING} className={s.link} onClick={onOpenSetting}>
            {t("admin.plugins.scriptsSetting")}
          </Link>
        )
      }
    >
      <strong className={s.warningLine}>{t("admin.plugins.scriptsWarningTitle")}</strong>
      <span className={s.warningLine}>{t("admin.plugins.scriptsWarningBody", { name: p.name })}</span>
      {off && <span className={s.warningLine}>{managesSettings ? t("admin.plugins.scriptsOff") : t("admin.plugins.scriptsOffAsk")}</span>}
    </Notice>
  );
}

/** The server's events, without the one plugins can't ask for. */
type PluginEvent = Exclude<ServerEvent["type"], "server_stopping">;

/** What each event is in words (`EVENT_KINDS` in `crates/plugin-host/src/manifest.rs`). */
const EVENT = {
  user_created: "admin.plugins.event.user_created",
  user_updated: "admin.plugins.event.user_updated",
  user_deleted: "admin.plugins.event.user_deleted",
  role_created: "admin.plugins.event.role_created",
  role_updated: "admin.plugins.event.role_updated",
  role_deleted: "admin.plugins.event.role_deleted",
  appearance_changed: "admin.plugins.event.appearance_changed",
  library_created: "admin.plugins.event.library_created",
  library_updated: "admin.plugins.event.library_updated",
  library_deleted: "admin.plugins.event.library_deleted",
  library_scan_started: "admin.plugins.event.library_scan_started",
  library_scan_finished: "admin.plugins.event.library_scan_finished",
  item_added: "admin.plugins.event.item_added",
  item_updated: "admin.plugins.event.item_updated",
  item_removed: "admin.plugins.event.item_removed",
  metadata_refreshed: "admin.plugins.event.metadata_refreshed",
  playback_progress: "admin.plugins.event.playback_progress",
  item_played: "admin.plugins.event.item_played",
  playback_started: "admin.plugins.event.playback_started",
  playback_paused: "admin.plugins.event.playback_paused",
  playback_resumed: "admin.plugins.event.playback_resumed",
  playback_stopped: "admin.plugins.event.playback_stopped",
  watch_history_cleared: "admin.plugins.event.watch_history_cleared",
  playback_message: "admin.plugins.event.playback_message",
  user_signed_up: "admin.plugins.event.user_signed_up",
  sign_in_locked_out: "admin.plugins.event.sign_in_locked_out",
  library_scan_failed: "admin.plugins.event.library_scan_failed",
  transcode_failed: "admin.plugins.event.transcode_failed",
  plugin_stopped: "admin.plugins.event.plugin_stopped",
} as const satisfies Record<PluginEvent, string>;

const isPluginEvent = (kind: string): kind is PluginEvent => Object.prototype.hasOwnProperty.call(EVENT, kind);

const eventName = (kind: string, t: TFunction): string => (isPluginEvent(kind) ? t(EVENT[kind]) : t("admin.plugins.eventUnknown", { kind }));

/**
 * Turning a plugin on approves exactly what it asks for (`docs/plugins.md`). The dialog lists
 * that and sends the same list; if the plugin asks for more by then (updated meanwhile), the
 * server says so (409): the dialog shows the new list and asks again.
 */
function ApproveDialog({ plugin: p, onClose }: { plugin: Plugin; onClose: () => void }) {
  const { t } = useTranslation();
  const { enable } = usePluginMutations();
  const [changedMeanwhile, setChangedMeanwhile] = useState(false);
  const stillOpen = useStillMounted();
  const update = p.state === "needs_approval";
  const failure = enable.error && !hasCode(enable.error, "capabilities_changed") ? errorText(enable.error) : null;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={update ? t("admin.plugins.approveUpdateTitle", { name: p.name, version: p.version }) : t("admin.plugins.approveTitle", { name: p.name })}
      description={update ? t("admin.plugins.approveUpdateBody", { name: p.name }) : t("admin.plugins.approveBody", { name: p.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="primary"
            loading={enable.isPending}
            onClick={() => {
              setChangedMeanwhile(false);
              settle(
                enable.mutateAsync({ id: p.id, capabilities: p.capabilities }),
                () => {
                  if (stillOpen()) onClose();
                },
                (e) => {
                  if (!stillOpen()) toast({ title: errorText(e), tone: "error" });
                  else if (hasCode(e, "capabilities_changed")) setChangedMeanwhile(true);
                },
              );
            }}
          >
            {update ? t("admin.plugins.approveUpdate") : t("admin.plugins.approve")}
          </Button>
        </>
      }
    >
      <div className={s.approve}>
        {changedMeanwhile && (
          <p className={s.problemLine} role="alert">
            <Icon icon={TriangleAlert} size="sm" className={s.iconWarning} />
            <span>{t("admin.plugins.changed", { name: p.name })}</span>
          </p>
        )}
        <CapabilityList caps={p.capabilities} granted={update ? p.granted : undefined} routes={p.routes} ui={p.ui} />
        <ScriptsWarning plugin={p} onOpenSetting={onClose} />
        {failure && <FormError>{failure}</FormError>}
      </div>
    </Dialog>
  );
}

/**
 * A plugin's controls: Turn on (approval dialog) / Turn off / Review and approve, and a ⋯ menu
 * with its page (`showOpen`), Turn off for one waiting for approval, and Remove.
 */
export function PluginControls({ plugin: p, size, showOpen, onRemoved }: { plugin: Plugin; size?: "sm"; showOpen?: boolean; onRemoved?: () => void }) {
  const { t } = useTranslation();
  const m = usePluginMutations();
  const [approving, setApproving] = useState(false);
  const [removing, setRemoving] = useState(false);
  const running = p.state === "enabled" || p.state === "misconfigured";
  const turnOff = () => settle(m.disable.mutateAsync(p.id), () => {}, (e) => toast({ title: errorText(e), tone: "error" }));
  return (
    <div className={s.controls}>
      {running ? (
        <Button size={size} loading={m.disable.isPending} onClick={turnOff}>
          {t("admin.plugins.turnOff")}
        </Button>
      ) : (
        <Button size={size} onClick={() => setApproving(true)}>
          {p.state === "needs_approval" ? t("admin.plugins.review") : t("admin.plugins.turnOn")}
        </Button>
      )}
      <Menu trigger={<IconButton icon={Ellipsis} size={size ?? "md"} label={t("admin.plugins.moreFor", { name: p.name })} />}>
        {showOpen && (
          <MenuLinkItem>
            <Link to={`/admin/plugins/${encodeURIComponent(p.id)}`}>{t("admin.plugins.open")}</Link>
          </MenuLinkItem>
        )}
        {p.state === "needs_approval" && <MenuItem onSelect={turnOff}>{t("admin.plugins.turnOff")}</MenuItem>}
        {(showOpen || p.state === "needs_approval") && <MenuSeparator />}
        <MenuItem danger onSelect={() => setRemoving(true)}>
          {t("admin.plugins.remove")}
        </MenuItem>
      </Menu>
      {approving && <ApproveDialog plugin={p} onClose={() => setApproving(false)} />}
      <ConfirmDialog
        open={removing}
        onOpenChange={(o) => {
          setRemoving(o);
          if (!o) m.remove.reset();
        }}
        title={t("admin.plugins.removeTitle", { name: p.name })}
        consequence={t("admin.plugins.removeBody")}
        confirmLabel={t("admin.plugins.remove")}
        busy={m.remove.isPending}
        error={m.remove.error ? <FormError>{errorText(m.remove.error)}</FormError> : null}
        onConfirm={() =>
          settle(m.remove.mutateAsync(p.id), () => {
            setRemoving(false);
            toast({ title: t("admin.plugins.removed", { name: p.name }) });
            onRemoved?.();
          })
        }
      />
    </div>
  );
}
