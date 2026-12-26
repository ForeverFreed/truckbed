import { ArrowLeftRight, Captions, History, ImageUp, Keyboard, KeyRound, LogOut, Monitor, MonitorSmartphone, Play, Server, ShieldCheck, Trash2, User as UserIcon } from "lucide-react";
import { lazy, Suspense, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { NavLink } from "react-router";
import { hasCode, isApiError } from "@/api/client";
import {
  useApproveDevice,
  useDeviceMutations,
  useAuthOptions,
  useDevices,
  useLogout,
  usePreferences,
  useSetAvatar,
  useUpdateMe,
  useUpdatePreferences,
} from "@/api/queries";
import { Avatar } from "@/components/AccountButton";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { Field, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { LanguageDefaultsFields, NO_LANGUAGES } from "@/components/LanguageDefaultsFields";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { RadioGroup, Switch } from "@/components/Toggle";
import { errorText, tooManyText } from "@/lib/errors";
import { formatDate, joinMeta } from "@/lib/format";
import { openOverlay } from "@/lib/globalShortcuts";
import { useCanAny, useFileDetails, useUser } from "@/lib/session";
import { cx } from "@/lib/cx";
import { myEntries, myPages } from "@/lib/settingsEntries";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import { setTvLayout, useTvLayout } from "@/lib/tv";
import { platform } from "@/platform";
import shared from "@/styles/shared.module.css";
import { SettingsArea, type AreaPage } from "./SettingsArea";
import { ThemeSetting } from "./ThemeSetting";
import s from "./Settings.module.css";

/**
 * Says why something wasn't saved: with `show`, in the form it came from, or in a toast once the
 * viewer has left that page.
 */
function useSayFailure() {
  const here = useStillMounted();
  return (text: string, show: (text: string) => void) => (here() ? show(text) : toast({ title: text, tone: "error" }));
}

const ChangePasswordDialog = lazy(() => import("@/components/ChangePasswordDialog"));
// Two-step sign-in and passkeys: opened once in a while, so its own chunk (with the WebAuthn helper).
const SecurityPage = lazy(() => import("./Security"));
// Watch history and statistics: their own chunk, with the account strings they use.
const HistoryPage = lazy(() => import("./History"));

/**
 * My settings (DESIGN.md §11): anyone's own account and preferences. Preferences save as you
 * change them, with a visible "Saved" (§6.5), and follow you to every device.
 */
export default function MySettings() {
  const { t } = useTranslation();
  const server = useCanAny();
  const fileDetails = useFileDetails();
  const icons: Record<string, AreaPage["icon"]> = {
    profile: UserIcon,
    security: ShieldCheck,
    playback: Play,
    subtitles: Captions,
    display: Monitor,
    devices: MonitorSmartphone,
    history: History,
  };
  const content: Record<string, ReactNode> = {
    profile: <ProfilePage />,
    security: <SecurityPage />,
    playback: <PlaybackPage />,
    subtitles: <SubtitlesPage />,
    display: <DisplayPage />,
    devices: <DevicesPage />,
    history: <HistoryPage />,
  };
  const pages: AreaPage[] = myPages(t).map((p) => ({ ...p, icon: icons[p.id]!, content: content[p.id] }));
  const entries = myEntries(t, fileDetails);
  return (
    <SettingsArea
      title={t("nav.mySettings")}
      base="/settings"
      pages={pages}
      entries={entries}
      phoneFooter={
        (server || platform.changeServer) && (
          <div className={s.footerGroup}>
            <p className={s.areaTitle}>{t("nav.server")}</p>
            <ul className={s.phoneList}>
              {server && (
                <li>
                  <NavLink to="/admin" className={s.phoneLink}>
                    <Icon icon={Server} size="md" />
                    <span className={s.navLabel}>{t("nav.serverSettings")}</span>
                  </NavLink>
                </li>
              )}
              {/* The account menu's "Switch server" (DESIGN.md §5.1), inside a shell that can. */}
              {platform.changeServer && (
                <li>
                  <button type="button" className={cx(s.phoneLink, s.phoneButton)} onClick={platform.changeServer}>
                    <Icon icon={ArrowLeftRight} size="md" />
                    <span className={s.navLabel}>{t("profile.switchServer")}</span>
                  </button>
                </li>
              )}
            </ul>
          </div>
        )
      }
    />
  );
}

/**
 * Your preferences, with the "Saved" confirmation for auto-saving them (§6.5) and what a page
 * shows until they're there (`pending`: a skeleton, or the error with Retry, §9).
 */
function usePrefs() {
  const query = usePreferences();
  const prefs = query.data;
  const { update, isSuccess, error } = useUpdatePreferences();
  const { t } = useTranslation();
  const status = (
    <p className={s.saved} role="status">
      {error ? errorText(error) : isSuccess ? t("profile.saved") : ""}
    </p>
  );
  const pending = query.error ? (
    <ErrorState error={query.error} onRetry={() => void query.refetch()} />
  ) : (
    <Delayed>
      <SkeletonText lines={4} />
    </Delayed>
  );
  return { prefs, update, status, pending };
}

/** Longest side of a picture before upload: the server keeps 256 px, this leaves it room to crop. */
const PICTURE_MAX_PX = 1024;

/**
 * Shrinks a chosen picture in the browser before upload, so phone photos (often 5-10 MB) fit
 * the upload limit and slow connections. Drawing an <img> applies its EXIF rotation.
 */
async function shrinkPicture(file: File): Promise<Blob> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("unreadable"));
      el.src = url;
    });
    const scale = Math.min(1, PICTURE_MAX_PX / Math.max(img.naturalWidth, img.naturalHeight));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("unreadable");
    // Transparent areas become white rather than black in the JPEG.
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    return await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("unreadable"))), "image/jpeg", 0.9),
    );
  } finally {
    URL.revokeObjectURL(url);
  }
}

function ProfilePage() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const [changing, setChanging] = useState(false);
  const logout = useLogout();
  return (
    <Page title={t("me.profile")}>
      <Section title={t("me.picture")}>
        <PictureEditor name={name} src={user.avatarUrl} />
      </Section>
      <div id="setting-display-name">
        <NameEditor current={name} username={user.username} />
      </div>
      <div id="setting-email">
        <EmailEditor current={user.email ?? ""} verified={user.emailVerified} />
      </div>
      <Section title={t("me.account")}>
        <p className={shared.mutedSmall}>
          {joinMeta([t("profile.handle", { username: user.username }), user.roleName])}
        </p>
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
      </Section>
      {changing && (
        <Suspense fallback={null}>
          <ChangePasswordDialog open onOpenChange={setChanging} />
        </Suspense>
      )}
    </Page>
  );
}

function PictureEditor({ name, src }: { name: string; src?: string | null }) {
  const { t } = useTranslation();
  const setAvatar = useSetAvatar();
  const input = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const say = useSayFailure();
  const save = (picture: Blob | null, saved: string) =>
    settle(
      setAvatar.mutateAsync(picture),
      () => setDone(saved),
      (e) => say(errorText(e), setError),
    );
  const choose = async (file: File | undefined) => {
    if (!file) return;
    setError(null);
    setDone(null);
    let picture: Blob;
    try {
      picture = await shrinkPicture(file);
    } catch {
      setError(t("me.pictureUnreadable"));
      return;
    }
    save(picture, t("me.pictureSaved"));
  };
  const remove = () => {
    setError(null);
    setDone(null);
    save(null, t("me.pictureRemoved"));
  };
  return (
    <div className={s.picture} id="setting-picture">
      <Avatar name={name} src={src} size="lg" />
      <div>
        <div className={s.pictureActions}>
          <Button icon={ImageUp} onClick={() => input.current?.click()} loading={setAvatar.isPending && setAvatar.variables !== null}>
            {src ? t("me.changePicture") : t("me.addPicture")}
          </Button>
          {src && (
            <Button variant="ghost" icon={Trash2} onClick={remove} loading={setAvatar.isPending && setAvatar.variables === null}>
              {t("me.removePicture")}
            </Button>
          )}
        </div>
        <p className={shared.mutedSmall}>{t("me.pictureHelp")}</p>
        <input
          ref={input}
          type="file"
          accept="image/png,image/jpeg,image/webp"
          hidden
          aria-label={t("me.choosePicture")}
          onChange={(e) => {
            void choose(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
        {error && <FormError>{error}</FormError>}
        <p className={s.saved} role="status">
          {done ?? ""}
        </p>
      </div>
    </div>
  );
}

function NameEditor({ current, username }: { current: string; username: string }) {
  const { t } = useTranslation();
  const update = useUpdateMe();
  const [value, setValue] = useState(current);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const say = useSayFailure();
  // Changed elsewhere (another device): follow it unless you're editing.
  const [seen, setSeen] = useState(current);
  if (seen !== current) {
    setSeen(current);
    if (value === seen) setValue(current);
  }
  const trimmed = value.trim();
  const invalid = trimmed.length === 0 ? t("me.displayNameEmpty") : [...trimmed].length > 64 ? t("me.displayNameLong") : null;
  return (
    <form
      className={s.profileForm}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        setSaved(false);
        if (invalid) return setError(invalid);
        setError(null);
        settle(
          update.mutateAsync({ displayName: trimmed }),
          (user) => {
            setValue(user.displayName);
            setSaved(true);
          },
          (err) => say(errorText(err), setError),
        );
      }}
    >
      <Field label={t("me.displayName")} helper={t("me.displayNameHelp", { username })} error={error}>
        {(props) => (
          <div className={s.inlineControl}>
            <TextInput
              {...props}
              value={value}
              maxLength={64}
              autoComplete="nickname"
              onChange={(e) => {
                setValue(e.target.value);
                setSaved(false);
              }}
            />
            <Button type="submit" disabled={trimmed === current} loading={update.isPending}>
              {t("me.saveName")}
            </Button>
          </div>
        )}
      </Field>
      <p className={s.saved} role="status">
        {saved ? t("profile.saved") : ""}
      </p>
    </form>
  );
}

function EmailEditor({ current, verified }: { current: string; verified: boolean }) {
  const { t } = useTranslation();
  const update = useUpdateMe();
  const [value, setValue] = useState(current);
  const [saved, setSaved] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [errors, setErrors] = useState<{ email?: string; password?: string }>({});
  const say = useSayFailure();
  // Changed elsewhere (another device, an admin): follow it unless you're editing.
  const [seen, setSeen] = useState(current);
  if (seen !== current) {
    setSeen(current);
    if (value === seen) setValue(current);
  }
  const trimmed = value.trim();
  const changed = trimmed !== current;
  const pending = Boolean(current) && !verified && !changed;
  // Only say a link was sent when the server can send one; otherwise an admin confirms it.
  const emailLinks = useAuthOptions().data?.emailLinks ?? false;
  // At the end of the form: beside the password once the address changes, which asks for it.
  const save = (
    <Button type="submit" disabled={!changed} loading={update.isPending}>
      {t("me.saveEmail")}
    </Button>
  );
  return (
    <form
      className={s.profileForm}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        setSaved(null);
        if (!changed) return;
        const errs: typeof errors = {};
        if (trimmed && !/^[^\s@]+@[^\s@]+$/.test(trimmed)) errs.email = t("me.emailInvalid");
        if (!password) errs.password = t("profile.currentRequired");
        setErrors(errs);
        if (Object.keys(errs).length) return;
        settle(
          update.mutateAsync({ email: trimmed, currentPassword: password }),
          (user) => {
            setValue(user.email ?? "");
            setPassword("");
            setSaved(user.email ? t("profile.saved") : t("me.emailRemoved"));
          },
          (err) =>
            hasCode(err, "wrong_password")
              ? say(t("profile.currentWrong"), (text) => setErrors({ password: text }))
              : say(hasCode(err, "email_taken") ? t("me.emailTaken") : isApiError(err, 400) ? t("me.emailInvalid") : (tooManyText(err) ?? errorText(err)), (text) =>
                  setErrors({ email: text }),
                ),
        );
      }}
    >
      <div className={s.profileFields}>
        <Field
          label={
            <>
              {t("me.email")} {pending && <Badge tone="warning">{t("me.notConfirmed")}</Badge>}
            </>
          }
          helper={pending ? t(emailLinks ? "me.notConfirmedHelp" : "me.notConfirmedNoEmail") : t("me.emailHelp")}
          error={errors.email}
        >
          {(props) => (
            <div className={s.inlineControl}>
              <TextInput
                {...props}
                type="email"
                value={value}
                maxLength={254}
                autoComplete="email"
                autoCapitalize="none"
                spellCheck={false}
                onChange={(e) => {
                  setValue(e.target.value);
                  setSaved(null);
                }}
              />
              {!changed && save}
            </div>
          )}
        </Field>
        {changed && (
          <Field label={t("profile.currentPassword")} error={errors.password}>
            {(props) => (
              <div className={s.inlineControl}>
                <TextInput {...props} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
                {save}
              </div>
            )}
          </Field>
        )}
      </div>
      <p className={s.saved} role="status">
        {saved ?? ""}
      </p>
    </form>
  );
}

function PlaybackPage() {
  const { t } = useTranslation();
  const { prefs, update, status, pending } = usePrefs();
  const user = useUser();
  return (
    <Page title={t("me.playback")}>
      {prefs ? (
        <div className={s.prefs}>
          <div id="setting-autoplay">
            <Switch
              label={t("profile.autoplayNext")}
              description={t("profile.autoplayNextHelp")}
              checked={prefs.autoplayNext}
              onCheckedChange={(v) => update((p) => ({ ...p, autoplayNext: v }))}
            />
          </div>
          <LanguageDefaultsFields
            value={{ audioLanguage: prefs.audioLanguage, subtitleLanguage: prefs.subtitleLanguage, subtitleMode: prefs.subtitleMode }}
            onChange={(languages) => update((p) => ({ ...p, ...languages }))}
            role={user.roleLanguageDefaults ?? NO_LANGUAGES}
          />
          {status}
        </div>
      ) : (
        pending
      )}
    </Page>
  );
}

function SubtitlesPage() {
  const { t } = useTranslation();
  const { prefs, update, status, pending } = usePrefs();
  return (
    <Page title={t("me.subtitles")}>
      {prefs ? (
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
          <div id="setting-subtitle-color">
            <RadioGroup
              label={t("me.subtitleColor")}
              value={prefs.subtitleColor}
              onValueChange={(v) => update((p) => ({ ...p, subtitleColor: v }))}
              options={[
                { value: "white", label: t("me.colorWhite") },
                { value: "yellow", label: t("me.colorYellow") },
                { value: "cyan", label: t("me.colorCyan") },
                { value: "green", label: t("me.colorGreen") },
              ]}
            />
          </div>
          <div id="setting-subtitle-edge">
            <RadioGroup
              label={t("me.subtitleEdge")}
              value={prefs.subtitleEdge}
              onValueChange={(v) => update((p) => ({ ...p, subtitleEdge: v }))}
              options={[
                { value: "outline", label: t("me.edgeOutline") },
                { value: "shadow", label: t("me.edgeShadow") },
                { value: "raised", label: t("me.edgeRaised") },
                { value: "depressed", label: t("me.edgeDepressed") },
                { value: "none", label: t("me.edgeNone") },
              ]}
            />
          </div>
          <div className={s.cuePreview} aria-hidden="true">
            <span
              className={cx(s.cue, prefs.subtitleSize === "small" ? s.cueSmall : prefs.subtitleSize === "large" ? s.cueLarge : s.cueMedium)}
              data-box={prefs.subtitleBackground ? "on" : "off"}
              data-color={prefs.subtitleColor}
              data-edge={prefs.subtitleEdge}
            >
              {t("me.subtitlePreview")}
            </span>
          </div>
          {status}
        </div>
      ) : (
        pending
      )}
    </Page>
  );
}

function DisplayPage() {
  const { t } = useTranslation();
  const { prefs, update, status, pending } = usePrefs();
  // The badges say what the files are: nothing to show for a role without file details.
  const fileDetails = useFileDetails();
  return (
    <Page title={t("me.display")}>
      {prefs ? (
        <div className={s.prefs}>
          <ThemeSetting own={prefs.theme ?? null} onChange={(theme) => update((p) => ({ ...p, theme }))} />
          <TvLayoutSetting />
          {fileDetails && (
            <div id="setting-badges">
              <Switch
                label={t("profile.techBadges")}
                description={t("profile.techBadgesHelp")}
                checked={prefs.showTechBadges}
                onCheckedChange={(v) => update((p) => ({ ...p, showTechBadges: v }))}
              />
            </div>
          )}
          <div id="setting-shortcuts">
            <Switch
              label={t("profile.shortcuts")}
              description={t("profile.shortcutsHelp")}
              checked={prefs.keyboardShortcuts}
              onCheckedChange={(v) => update((p) => ({ ...p, keyboardShortcuts: v }))}
            />
          </div>
          <div>
            <Button variant="secondary" size="sm" icon={Keyboard} onClick={() => openOverlay("shortcuts")}>
              {t("shortcuts.show")}
            </Button>
          </div>
          {status}
        </div>
      ) : (
        pending
      )}
    </Page>
  );
}

/** 10-foot mode (DESIGN.md §12.4): per device, so it's kept in this browser, not the account. */
function TvLayoutSetting() {
  const { t } = useTranslation();
  const layout = useTvLayout();
  return (
    <div id="setting-tv-layout" className={s.prefs}>
      <RadioGroup
        label={t("me.tvLayout")}
        value={layout}
        onValueChange={setTvLayout}
        options={[
          { value: "auto", label: t("me.tvAuto"), description: platform.isTvDevice() ? t("me.tvAutoHelpOn") : t("me.tvAutoHelpOff") },
          { value: "on", label: t("me.tvOn") },
          { value: "off", label: t("me.tvOff") },
        ]}
      />
      <p className={shared.mutedSmall}>{t("me.tvLayoutHelp")}</p>
    </div>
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
    <Page title={t("me.devices")}>
      <ApproveDevice />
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
                  <Button variant="danger" onClick={() => setConfirming(true)}>
                    {t("me.signOutOthers")}
                  </Button>
                </span>
              )
            }
          >
            <p className={shared.mutedSmall} id="setting-devices">
              {t("me.devicesHelp")}
            </p>
            <ul className={s.devices}>
              {list.map((d) => (
                <li key={d.id} className={s.device}>
                  <Icon icon={MonitorSmartphone} size="lg" className={s.deviceIcon} />
                  <div className={s.deviceMain}>
                    <span className={s.deviceName}>
                      {d.deviceName || t("me.unnamedDevice")}
                      {d.current && <Badge tone="accent">{t("me.thisDevice")}</Badge>}
                    </span>
                    <span className={shared.mutedSmall}>
                      {d.current ? t("me.signedInSince", { when: formatDate(d.createdAt) }) : t("me.lastUsed", { when: formatDate(d.lastSeenAt) })}
                    </span>
                  </div>
                  {!d.current && (
                    <Button
                      size="sm"
                      variant="danger"
                      loading={m.signOut.isPending && m.signOut.variables === d.id}
                      onClick={() =>
                        settle(
                          m.signOut.mutateAsync(d.id),
                          () => toast({ title: t("me.signedOutDevice", { device: d.deviceName || t("me.unnamedDevice") }) }),
                          (e) => toast({ title: errorText(e), tone: "error" }),
                        )
                      }
                    >
                      <SpokenLabel spoken={t("me.signOutDeviceName", { device: d.deviceName || t("me.unnamedDevice") })}>{t("me.signOutDevice")}</SpokenLabel>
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
          settle(m.signOutOthers.mutateAsync(), () => {
            setConfirming(false);
            toast({ title: t("me.signedOutOthers") });
          })
        }
      />
    </Page>
  );
}

/**
 * Quick connect, on the signed-in side (DESIGN.md §11): enter the code another device (a TV)
 * shows, and it signs in as you on its next check.
 */
function ApproveDevice() {
  const { t } = useTranslation();
  const approve = useApproveDevice();
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const say = useSayFailure();
  return (
    <Section title={t("me.approveTitle")} id="approve-title">
      <form
        id="setting-approve-device"
        className={s.profileForm}
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          setDone(null);
          // Case, spaces and dashes don't matter ("abc-def", "ABC DEF").
          const value = code.replace(/[\s-]/g, "").toUpperCase();
          if (!/^[A-Z0-9]{6}$/.test(value)) return setError(t("me.approveFormat"));
          setError(null);
          settle(
            approve.mutateAsync(value),
            (r) => {
              setCode("");
              setDone(t("me.approved", { device: r.deviceName || t("me.unnamedDevice") }));
            },
            (err) =>
              say(
                hasCode(err, "code_not_found")
                  ? t("me.codeNotFound")
                  : hasCode(err, "quick_connect_disabled")
                    ? t("me.quickConnectOff")
                    : (tooManyText(err) ?? errorText(err)),
                setError,
              ),
          );
        }}
      >
        <Field label={t("me.approveCode")} helper={t("me.approveHelp")} error={error}>
          {(props) => (
            <div className={s.inlineControl}>
              <TextInput
                {...props}
                mono
                value={code}
                maxLength={9}
                autoComplete="off"
                autoCapitalize="characters"
                spellCheck={false}
                onChange={(e) => {
                  setCode(e.target.value);
                  setDone(null);
                }}
              />
              <Button type="submit" variant="primary" loading={approve.isPending}>
                {t("me.approve")}
              </Button>
            </div>
          )}
        </Field>
        <p className={s.saved} role="status">
          {done ?? ""}
        </p>
      </form>
    </Section>
  );
}
