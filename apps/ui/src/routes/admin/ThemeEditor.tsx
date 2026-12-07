import type { Theme, ThemeColors } from "@truckbed/api-client";
import { ChevronLeft, CircleAlert, CircleCheck, Home, Info, Search, TriangleAlert } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { hasCode, isApiError } from "@/api/client";
import { useCreateTheme, useThemes, useUpdateTheme } from "@/api/themes";
import { Button } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState, NotFound } from "@/components/States";
import { themeName } from "@/components/ThemePicker";
import { toast } from "@/components/Toast";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { settle } from "@/lib/settle";
import { COLOR_NAMES, themeProps } from "@/lib/theme";
import { colorsOf, contrastIssues, isHex, schemeOf, unreadable, type ColorName } from "@/lib/themeColors";
import { useLeaveGuard } from "@/lib/useBackToClose";
import { useMediaQuery } from "@/lib/useMediaQuery";
import st from "@/routes/settings/Settings.module.css";
import shared from "@/styles/shared.module.css";
import s from "./Appearance.module.css";
import "@/i18n/admin";
import "@/i18n/themes";

/**
 * The theme configurator (Server → Appearance → a custom theme, DESIGN.md §4.2): a name and
 * the sixteen colours, a picture of the app in those colours that follows every change, and a
 * list of the text that is hard to read in them. Colours only: type, shapes and motion are the
 * app's.
 */

const MAX_NAME = 64;
const LIST = "/admin/appearance";
/** What the picture carries as `data-theme`: no built-in theme has this name, so only the draft colours it. */
const PREVIEW = "preview";

const LABEL = {
  bg: "admin.appearance.color.bg",
  surface1: "admin.appearance.color.surface1",
  surface2: "admin.appearance.color.surface2",
  surface3: "admin.appearance.color.surface3",
  border: "admin.appearance.color.border",
  text1: "admin.appearance.color.text1",
  text2: "admin.appearance.color.text2",
  text3: "admin.appearance.color.text3",
  accent: "admin.appearance.color.accent",
  accentHover: "admin.appearance.color.accentHover",
  onAccent: "admin.appearance.color.onAccent",
  success: "admin.appearance.color.success",
  warning: "admin.appearance.color.warning",
  danger: "admin.appearance.color.danger",
  dangerText: "admin.appearance.color.dangerText",
  info: "admin.appearance.color.info",
} as const satisfies Record<ColorName, string>;

/** The colours in the groups the form shows them in. */
const GROUPS = [
  { title: "admin.appearance.group.surfaces", colors: ["bg", "surface1", "surface2", "surface3", "border"] },
  { title: "admin.appearance.group.text", colors: ["text1", "text2", "text3"] },
  { title: "admin.appearance.group.accent", colors: ["accent", "accentHover", "onAccent"] },
  { title: "admin.appearance.group.status", colors: ["success", "warning", "danger", "dangerText", "info"] },
] as const satisfies readonly { title: string; colors: readonly ColorName[] }[];

/** `id`: the custom theme to change, or `null` for a new one. */
export default function ThemeEditor({ id }: { id: string | null }) {
  const { t } = useTranslation();
  const catalog = useThemes();
  // Phones have the same link in the top bar (the settings area sets it).
  const phone = !useMediaQuery("(min-width: 900px)");
  const back = phone ? null : (
    <Link to={LIST} className={cx(st.backLink, st.subpageBack)}>
      <Icon icon={ChevronLeft} size="sm" className={st.backIcon} />
      {t("admin.appearance.backToList")}
    </Link>
  );
  if (catalog.error && !catalog.data)
    return (
      <>
        {back}
        <ErrorState error={catalog.error} onRetry={() => void catalog.refetch()} page />
      </>
    );
  if (!catalog.data)
    return (
      <>
        {back}
        <Delayed>
          <div className={st.subpageLoading}>
            <SkeletonText lines={6} />
          </div>
        </Delayed>
      </>
    );
  const theme = id === null ? null : catalog.data.themes.find((x) => x.id === id && !x.builtin);
  if (theme === undefined)
    return (
      <>
        {back}
        <NotFound title={t("admin.appearance.notFoundTitle")} body={t("admin.appearance.notFoundBody")} />
      </>
    );
  return (
    <>
      {back}
      <EditorForm theme={theme} themes={catalog.data.themes} />
    </>
  );
}

function EditorForm({ theme, themes }: { theme: Theme | null; themes: Theme[] }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const create = useCreateTheme();
  const update = useUpdateTheme();
  // A new theme starts as a copy of the default theme.
  const [initial] = useState<ThemeColors>(() => theme?.colors ?? colorsOf(themes[0] ?? { id: "dark", scheme: "dark" }));
  const [name, setName] = useState(theme?.name ?? "");
  const [from, setFrom] = useState(themes[0]?.id ?? "");
  const [draft, setDraft] = useState(initial);
  // What the picture shows: the draft, with a colour still being typed left as it was.
  const [shown, setShown] = useState(initial);
  const [errors, setErrors] = useState<{ name?: string; colors?: boolean; form?: string }>({});
  const [done, setDone] = useState(false);
  const dirty = name.trim() !== (theme?.name ?? "") || COLOR_NAMES.some((color) => draft[color].toLowerCase() !== initial[color]);
  const guard = useLeaveGuard(dirty && !done);
  const pending = create.isPending || update.isPending;

  // Saved: the leave guard takes its history entry away with a Back; the list opens after it.
  useEffect(() => {
    if (!done) return;
    const toList = () => void navigate(LIST, { replace: true });
    window.addEventListener("popstate", toList, { once: true });
    return () => window.removeEventListener("popstate", toList);
  }, [done, navigate]);

  const setColor = (color: ColorName, value: string) => {
    setDraft((d) => ({ ...d, [color]: value }));
    if (isHex(value)) setShown((d) => ({ ...d, [color]: value.toLowerCase() }));
  };
  const startFrom = (id: string) => {
    const source = themes.find((x) => x.id === id);
    if (!source) return;
    setFrom(id);
    const colors = colorsOf(source);
    setDraft(colors);
    setShown(colors);
  };

  const issues = contrastIssues(shown);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    const errs: typeof errors = {};
    if (!trimmed) errs.name = t("admin.appearance.nameRequired");
    else if (trimmed.length > MAX_NAME) errs.name = t("admin.appearance.nameTooLong", { max: MAX_NAME });
    if (COLOR_NAMES.some((color) => !isHex(draft[color]))) errs.colors = true;
    else if (unreadable(draft).length > 0) errs.form = t("admin.appearance.unreadable");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    const colors = Object.fromEntries(COLOR_NAMES.map((color) => [color, draft[color].toLowerCase()])) as ThemeColors;
    settle(
      theme ? update.mutateAsync({ id: theme.id, name: trimmed, colors }) : create.mutateAsync({ name: trimmed, colors }),
      () => {
        toast({ title: t(theme ? "admin.appearance.saved" : "admin.appearance.created", { name: trimmed }) });
        setDone(true);
      },
      (err) =>
        setErrors(
          hasCode(err, "theme_limit")
            ? { form: t("admin.appearance.tooMany") }
            : isApiError(err, 409)
              ? { name: t("admin.appearance.nameTaken") }
              : isApiError(err, 400)
                ? { form: t("admin.appearance.rejected", { reason: err.message }) }
                : { form: errorText(err) },
        ),
    );
  };

  return (
    <Page title={theme ? t("admin.appearance.editTitle", { name: theme.name }) : t("server.newTheme")}>
      <Form onSubmit={submit} className={s.editor}>
        <div className={s.fields}>
          <Field label={t("admin.appearance.name")} error={errors.name}>
            {(p) => <TextInput {...p} value={name} onChange={(e) => setName(e.target.value)} maxLength={MAX_NAME} autoComplete="off" />}
          </Field>
          {!theme && (
            <Field label={t("admin.appearance.startFrom")} helper={t("admin.appearance.startFromHelp")}>
              {(p) => <Select {...p} value={from} onValueChange={startFrom} options={themes.map((x) => ({ value: x.id, label: themeName(t, x) }))} />}
            </Field>
          )}
          {GROUPS.map((group) => (
            <fieldset key={group.title} className={s.colorGroup}>
              <legend className={s.colorGroupTitle}>{t(group.title)}</legend>
              <div className={s.colors}>
                {group.colors.map((color) => (
                  <Field key={color} label={t(LABEL[color])} error={errors.colors && !isHex(draft[color]) ? t("admin.appearance.notAColor") : undefined}>
                    {(p) => (
                      <div className={s.colorRow}>
                        <input
                          type="color"
                          className={s.well}
                          value={shown[color]}
                          onChange={(e) => setColor(color, e.target.value)}
                          aria-label={t("admin.appearance.pickColor", { name: t(LABEL[color]) })}
                        />
                        <TextInput
                          {...p}
                          mono
                          className={s.hex}
                          value={draft[color]}
                          onChange={(e) => setColor(color, e.target.value.trim())}
                          maxLength={7}
                          spellCheck={false}
                          autoComplete="off"
                          data-color={color}
                        />
                      </div>
                    )}
                  </Field>
                ))}
              </div>
            </fieldset>
          ))}
          <FormError>{errors.form}</FormError>
          <div className={s.editorActions}>
            <Button type="submit" variant="primary" loading={pending} disabled={!dirty}>
              {theme ? t("common.save") : t("admin.appearance.create")}
            </Button>
            <Button asChild variant="ghost">
              <Link to={LIST}>{t("common.cancel")}</Link>
            </Button>
          </div>
        </div>
        <div className={s.previewColumn}>
          <h2 className={s.previewTitle}>{t("admin.appearance.preview")}</h2>
          <Preview colors={shown} />
          <ul className={s.issues} data-contrast-issues={issues.length}>
            {issues.length === 0 ? (
              <li className={s.issue}>
                <Icon icon={CircleCheck} size="sm" />
                {t("admin.appearance.noIssues")}
              </li>
            ) : (
              issues.map((issue) => (
                <li key={`${issue.text}-${issue.on}`} className={s.issue}>
                  <Icon icon={TriangleAlert} size="sm" className={s.issueIcon} />
                  {t("admin.appearance.issue", { text: t(LABEL[issue.text]), on: t(LABEL[issue.on]), ratio: issue.ratio.toFixed(1), least: issue.least })}
                </li>
              ))
            )}
          </ul>
          {issues.length > 0 && <p className={shared.mutedSmall}>{t("admin.appearance.issuesHelp")}</p>}
        </div>
      </Form>
      <ConfirmDialog
        open={guard.pending}
        onOpenChange={(o) => !o && guard.stay()}
        history={false}
        title={t("settings.leaveTitle")}
        consequence={t("admin.appearance.leaveBody")}
        cancelLabel={t("settings.keepEditing")}
        confirmLabel={t("settings.leave")}
        onConfirm={guard.proceed}
      />
    </Page>
  );
}

/** A picture of the app in a set of colours: nothing in it can be used. */
function Preview({ colors }: { colors: ThemeColors }) {
  const { t } = useTranslation();
  return (
    <div className={s.preview} {...themeProps({ id: PREVIEW, scheme: schemeOf(colors), colors })} aria-hidden="true" data-theme-preview="">
      <div className={s.pvSide}>
        <span className={cx(s.pvNav, s.pvNavOn)}>
          <Icon icon={Home} size="sm" className={s.pvNavIcon} />
          {t("nav.home")}
        </span>
        <span className={s.pvNav}>
          <Icon icon={Search} size="sm" className={s.pvNavIcon} />
          {t("nav.search")}
        </span>
      </div>
      <div className={s.pvMain}>
        <span className={s.pvHeading}>{t("admin.appearance.sample.heading")}</span>
        <span className={s.pvMeta}>{t("admin.appearance.sample.meta")}</span>
        <span className={s.pvHint}>{t("admin.appearance.sample.hint")}</span>
        <div className={s.pvRow}>
          <span className={cx(s.pvButton, s.pvPrimary)}>{t("admin.appearance.sample.primary")}</span>
          <span className={cx(s.pvButton, s.pvPrimaryHover)}>{t("admin.appearance.sample.hover")}</span>
          <span className={cx(s.pvButton, s.pvSecondary)}>{t("admin.appearance.sample.secondary")}</span>
          <span className={cx(s.pvButton, s.pvPressed)}>{t("admin.appearance.sample.pressed")}</span>
        </div>
        <div className={s.pvPanel}>
          <span>{t("admin.appearance.sample.panel")}</span>
          <span className={s.pvMeta}>{t("admin.appearance.sample.meta")}</span>
          <span className={s.pvLink}>{t("admin.appearance.sample.link")}</span>
          <div className={s.pvRow}>
            <span className={cx(s.pvStatus, s.pvSuccess)}>
              <Icon icon={CircleCheck} size="sm" />
              {t("admin.appearance.color.success")}
            </span>
            <span className={cx(s.pvStatus, s.pvWarning)}>
              <Icon icon={TriangleAlert} size="sm" />
              {t("admin.appearance.color.warning")}
            </span>
            <span className={cx(s.pvStatus, s.pvDanger)}>
              <Icon icon={CircleAlert} size="sm" />
              {t("admin.appearance.color.danger")}
            </span>
            <span className={cx(s.pvStatus, s.pvInfo)}>
              <Icon icon={Info} size="sm" />
              {t("admin.appearance.color.info")}
            </span>
          </div>
          <span className={s.pvError}>{t("admin.appearance.sample.error")}</span>
        </div>
      </div>
    </div>
  );
}
