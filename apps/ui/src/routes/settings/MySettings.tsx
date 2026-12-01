import { Captions, KeyRound, LogOut, Monitor, MonitorSmartphone, Play, Server, User as UserIcon } from "lucide-react";
import { lazy, Suspense, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { NavLink } from "react-router";
import { useDeviceMutations, useDevices, useLogout, usePreferences, useUpdatePreferences } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { Avatar } from "@/components/ProfileMenu";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { RadioGroup, Switch } from "@/components/Toggle";
import { errorText } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import { useIsAdmin, useUser } from "@/lib/session";
import { cx } from "@/lib/cx";
import { SettingsArea, type AreaPage, type SearchEntry } from "./SettingsArea";
import s from "./Settings.module.css";

const ChangePasswordDialog = lazy(() => import("@/components/ChangePasswordDialog"));

/**
 * My settings (DESIGN.md §11): anyone's own account and preferences. Preferences save as you
 * change them, with a visible "Saved" (§6.5), and follow you to every device.
 */
export default function MySettings() {
  const { t } = useTranslation();
  const admin = useIsAdmin();
  const pages: AreaPage[] = [
    { id: "profile", label: t("me.profile"), icon: UserIcon, content: <ProfilePage /> },
    { id: "playback", label: t("me.playback"), icon: Play, content: <PlaybackPage /> },
    { id: "subtitles", label: t("me.subtitles"), icon: Captions, content: <SubtitlesPage /> },
    { id: "display", label: t("me.display"), icon: Monitor, content: <DisplayPage /> },
    { id: "devices", label: t("me.devices"), icon: MonitorSmartphone, content: <DevicesPage /> },
  ];
  const entries: SearchEntry[] = [
    { page: "profile", id: "password", title: t("profile.changePassword"), terms: [t("auth.password")] },
    { page: "profile", id: "signout", title: t("profile.signOut") },
    { page: "playback", id: "autoplay", title: t("profile.autoplayNext"), description: t("profile.autoplayNextHelp") },
    { page: "subtitles", id: "subtitle-size", title: t("me.subtitleSize"), terms: [t("me.subtitles")] },
    { page: "subtitles", id: "subtitle-background", title: t("me.subtitleBackground"), description: t("me.subtitleBackgroundHelp") },
    { page: "display", id: "badges", title: t("profile.techBadges"), description: t("profile.techBadgesHelp") },
    { page: "display", id: "shortcuts", title: t("profile.shortcuts"), description: t("profile.shortcutsHelp") },
    { page: "devices", id: "devices", title: t("me.devicesTitle"), description: t("me.devicesHelp") },
    { page: "devices", id: "signout-others", title: t("me.signOutOthers") },
  ];
  return (
    <SettingsArea
      title={t("nav.mySettings")}
      base="/settings"
      pages={pages}
      entries={entries}
      phoneFooter={
        admin && (
          <div className={s.footerGroup}>
            <p className={s.areaTitle}>{t("nav.server")}</p>
            <ul className={s.phoneList}>
              <li>
                <NavLink to="/admin" className={s.phoneLink}>
                  <Icon icon={Server} size="md" />
                  <span className={s.navLabel}>{t("nav.serverSettings")}</span>
                </NavLink>
              </li>
            </ul>
          </div>
        )
      }
    />
  );
}

function MyPage({ title, children }: { title: string; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <Page title={title} crumbs={[{ label: t("nav.mySettings"), to: "/settings" }]}>
      {children}
    </Page>
  );
}

/** The "Saved" confirmation for auto-saving preferences (§6.5). */
function usePrefs() {
  const prefs = usePreferences().data;
  const { update, isSuccess, error } = useUpdatePreferences();
  const { t } = useTranslation();
  const status = (
    <p className={s.saved} role="status">
      {error ? errorText(error) : isSuccess ? t("profile.saved") : ""}
    </p>
  );
  return { prefs, update, status };
}

function ProfilePage() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const [changing, setChanging] = useState(false);
  const logout = useLogout();
  return (
    <MyPage title={t("me.profile")}>
      <div className={s.who}>
        <Avatar name={name} />
        <div>
          <p className={s.name}>{name}</p>
          <p className={s.muted}>
            {t("profile.handle", { username: user.username })} · {user.role === "admin" ? t("admin.users.roleAdmin") : t("admin.users.roleUser")}
          </p>
        </div>
      </div>
      <div className={s.actions}>
        <span id="setting-password">
          <Button icon={KeyRound} onClick={() => setChanging(true)}>
            {t("profile.changePassword")}
          </Button>
        </span>
        <span id="setting-signout">
          <Button icon={LogOut} variant="ghost" onClick={() => logout.mutate()} loading={logout.isPending}>
            {t("profile.signOut")}
          </Button>
        </span>
      </div>
      {changing && (
        <Suspense fallback={null}>
          <ChangePasswordDialog open onOpenChange={setChanging} />
        </Suspense>
      )}
    </MyPage>
  );
}

function PlaybackPage() {
  const { t } = useTranslation();
  const { prefs, update, status } = usePrefs();
  return (
    <MyPage title={t("me.playback")}>
      {prefs && (
        <div className={s.prefs}>
          <div id="setting-autoplay">
            <Switch
              label={t("profile.autoplayNext")}
              description={t("profile.autoplayNextHelp")}
              checked={prefs.autoplayNext}
              onCheckedChange={(v) => update((p) => ({ ...p, autoplayNext: v }))}
            />
          </div>
          {status}
        </div>
      )}
    </MyPage>
  );
}

function SubtitlesPage() {
  const { t } = useTranslation();
  const { prefs, update, status } = usePrefs();
  return (
    <MyPage title={t("me.subtitles")}>
      {prefs && (
        <div className={s.prefs}>
          <div id="setting-subtitle-size">
            <RadioGroup
              label={t("me.subtitleSize")}
              value={prefs.subtitleSize}
              onValueChange={(v) => update((p) => ({ ...p, subtitleSize: v }))}
              options={[
                { value: "small", label: t("me.sizeSmall") },
                { value: "medium", label: t("me.sizeMedium") },
                { value: "large", label: t("me.sizeLarge") },
              ]}
            />
          </div>
          <div id="setting-subtitle-background">
            <Switch
              label={t("me.subtitleBackground")}
              description={t("me.subtitleBackgroundHelp")}
              checked={prefs.subtitleBackground}
              onCheckedChange={(v) => update((p) => ({ ...p, subtitleBackground: v }))}
            />
          </div>
          <div className={s.cuePreview} aria-hidden="true">
            <span
              className={cx(
                s.cue,
                prefs.subtitleBackground ? s.cueBox : s.cueOutline,
                prefs.subtitleSize === "small" ? s.cueSmall : prefs.subtitleSize === "large" ? s.cueLarge : s.cueMedium,
              )}
            >
              {t("me.subtitlePreview")}
            </span>
          </div>
          {status}
        </div>
      )}
    </MyPage>
  );
}

function DisplayPage() {
  const { t } = useTranslation();
  const { prefs, update, status } = usePrefs();
  return (
    <MyPage title={t("me.display")}>
      {prefs && (
        <div className={s.prefs}>
          <div id="setting-badges">
            <Switch
              label={t("profile.techBadges")}
              description={t("profile.techBadgesHelp")}
              checked={prefs.showTechBadges}
              onCheckedChange={(v) => update((p) => ({ ...p, showTechBadges: v }))}
            />
          </div>
          <div id="setting-shortcuts">
            <Switch
              label={t("profile.shortcuts")}
              description={t("profile.shortcutsHelp")}
              checked={prefs.keyboardShortcuts}
              onCheckedChange={(v) => update((p) => ({ ...p, keyboardShortcuts: v }))}
            />
          </div>
          {status}
        </div>
      )}
    </MyPage>
  );
}

function DevicesPage() {
  const { t } = useTranslation();
  const devices = useDevices();
  const m = useDeviceMutations();
  const [confirming, setConfirming] = useState(false);
  const list = devices.data ?? [];
  const others = list.filter((d) => !d.current).length;
  return (
    <MyPage title={t("me.devices")}>
      <p className={s.muted} id="setting-devices">
        {t("me.devicesHelp")}
      </p>
      {devices.error && !devices.data ? (
        <ErrorState error={devices.error} onRetry={() => void devices.refetch()} />
      ) : !devices.data ? (
        <Delayed>
          <SkeletonText lines={4} />
        </Delayed>
      ) : (
        <div className={s.devicesWrap}>
          <Section
            title={t("me.devicesTitle")}
            id="devices-title"
            actions={
              others > 0 && (
                <span id="setting-signout-others">
                  <Button onClick={() => setConfirming(true)}>
                    {t("me.signOutOthers")}
                  </Button>
                </span>
              )
            }
          >
            <ul className={s.devices}>
              {list.map((d) => (
                <li key={d.id} className={s.device}>
                  <Icon icon={MonitorSmartphone} size="lg" className={s.deviceIcon} />
                  <div className={s.deviceMain}>
                    <span className={s.deviceName}>
                      {d.deviceName || t("me.unnamedDevice")}
                      {d.current && <Badge tone="accent">{t("me.thisDevice")}</Badge>}
                    </span>
                    <span className={s.muted}>
                      {d.current ? t("me.signedInSince", { when: formatDate(d.createdAt) }) : t("me.lastUsed", { when: formatDate(d.lastSeenAt) })}
                    </span>
                  </div>
                  {!d.current && (
                    <Button
                      size="sm"
                      loading={m.signOut.isPending && m.signOut.variables === d.id}
                      onClick={() =>
                        m.signOut.mutate(d.id, {
                          onSuccess: () => toast({ title: t("me.signedOutDevice", { device: d.deviceName || t("me.unnamedDevice") }) }),
                          onError: (e) => toast({ title: errorText(e), tone: "error" }),
                        })
                      }
                    >
                      {t("me.signOutDevice")}
                      <span className="visually-hidden">{t("me.signOutDeviceName", { device: d.deviceName })}</span>
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          </Section>
        </div>
      )}
      <ConfirmDialog
        open={confirming}
        onOpenChange={(o) => {
          setConfirming(o);
          if (!o) m.signOutOthers.reset();
        }}
        title={t("me.signOutOthersTitle", { count: others })}
        consequence={t("me.signOutOthersBody")}
        confirmLabel={t("me.signOutOthers")}
        busy={m.signOutOthers.isPending}
        error={m.signOutOthers.error ? <FormError>{errorText(m.signOutOthers.error)}</FormError> : null}
        onConfirm={() =>
          m.signOutOthers.mutate(undefined, {
            onSuccess: () => {
              setConfirming(false);
              toast({ title: t("me.signedOutOthers") });
            },
          })
        }
      />
    </MyPage>
  );
}
