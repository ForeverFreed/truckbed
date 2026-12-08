import type { Theme } from "@truckbed/api-client";
import { ImageUp, Plus, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { ApiError } from "@/api/client";
import { useAppearance } from "@/api/queries";
import { useDeleteTheme, useSetLogo, useSetServerTheme, useThemes, useWearNow } from "@/api/themes";
import { Button } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { ServerMark } from "@/components/ServerMark";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { fitChoice, ThemeChooser, ThemeSwatch } from "@/components/ThemePicker";
import { toast } from "@/components/Toast";
import { useBrand } from "@/lib/branding";
import { errorText } from "@/lib/errors";
import { settle } from "@/lib/settle";
import { themeProps } from "@/lib/theme";
import st from "@/routes/settings/Settings.module.css";
import shared from "@/styles/shared.module.css";
import s from "./Appearance.module.css";
import ThemeEditor from "./ThemeEditor";
import "@/i18n/admin";
import "@/i18n/themes";

/**
 * Server → Appearance (DESIGN.md §4.2, §11): the server's theme, which signed-out pages and
 * everyone without a theme of their own wear, the server's logo, and the custom themes. `/admin/appearance/new`
 * and `/admin/appearance/<theme id>` are the theme configurator.
 */
export default function AppearancePage() {
  const { sub } = useParams();
  return sub ? <ThemeEditor key={sub} id={sub === "new" ? null : sub} /> : <AppearanceOverview />;
}

function AppearanceOverview() {
  const { t } = useTranslation();
  const catalog = useThemes();
  const worn = useAppearance().data;
  const save = useSetServerTheme();
  const wear = useWearNow();
  const remove = useDeleteTheme();
  const [deleting, setDeleting] = useState<Theme | null>(null);
  const custom = catalog.data?.themes.filter((theme) => !theme.builtin) ?? [];
  // Someone with a theme of their own keeps it: the page then says why nothing changes.
  const ownTheme = worn?.source === "user";

  return (
    <Page title={t("server.appearance")}>
      {catalog.error && !catalog.data ? (
        <ErrorState error={catalog.error} onRetry={() => void catalog.refetch()} />
      ) : !catalog.data ? (
        <Delayed>
          <SkeletonText lines={6} />
        </Delayed>
      ) : (
        <>
          <Section title={t("server.serverTheme")} id="setting-server-theme">
            <div className={s.block}>
              <p className={shared.mutedSmall}>{t("server.serverThemeHelp")}</p>
              {ownTheme && <p className={shared.mutedSmall}>{t("admin.appearance.wearingOwn")}</p>}
              <ThemeChooser
                themes={catalog.data.themes}
                value={fitChoice(catalog.data.server, catalog.data.themes)}
                onChange={(choice) => {
                  if (!ownTheme) wear(choice, "server", catalog.data.themes);
                  save.mutate(choice);
                }}
              />
              <p className={st.saved} role="status">
                {save.error ? errorText(save.error) : save.isSuccess ? t("profile.saved") : ""}
              </p>
            </div>
          </Section>
          <LogoSection themes={catalog.data.themes} />
          <Section
            title={t("server.customThemes")}
            id="setting-custom-themes"
            actions={
              <Button asChild>
                <Link to="/admin/appearance/new">
                  <Icon icon={Plus} />
                  {t("server.newTheme")}
                </Link>
              </Button>
            }
          >
            <div className={s.block}>
              <p className={shared.mutedSmall}>{t("admin.appearance.customHelp")}</p>
              {custom.length === 0 ? (
                <p className={shared.muted}>{t("admin.appearance.noCustom")}</p>
              ) : (
                <ul className={s.themes}>
                  {custom.map((theme) => (
                    <li key={theme.id} className={s.theme} data-custom-theme={theme.name}>
                      <span className={s.themeSwatch}>
                        <ThemeSwatch theme={theme} />
                      </span>
                      <div className={s.themeMain}>
                        <h3 className={s.themeName}>{theme.name}</h3>
                        <p className={shared.mutedSmall}>{theme.scheme === "light" ? t("theme.schemeLight") : t("theme.schemeDark")}</p>
                      </div>
                      <div className={s.themeActions}>
                        <Button asChild size="sm">
                          <Link to={`/admin/appearance/${theme.id}`}>
                            <SpokenLabel spoken={t("admin.appearance.editNamed", { name: theme.name })}>{t("admin.appearance.edit")}</SpokenLabel>
                          </Link>
                        </Button>
                        <Button size="sm" variant="danger" onClick={() => setDeleting(theme)}>
                          <SpokenLabel spoken={t("admin.appearance.deleteNamed", { name: theme.name })}>{t("admin.appearance.delete")}</SpokenLabel>
                        </Button>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </Section>
        </>
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => {
          if (!o) {
            setDeleting(null);
            remove.reset();
          }
        }}
        title={t("admin.appearance.deleteTitle", { name: deleting?.name ?? "" })}
        consequence={t("admin.appearance.deleteConsequence")}
        confirmLabel={t("admin.appearance.delete")}
        busy={remove.isPending}
        error={remove.error ? <FormError>{errorText(remove.error)}</FormError> : null}
        onConfirm={() =>
          deleting &&
          settle(remove.mutateAsync(deleting.id), () => {
            toast({ title: t("admin.appearance.deleted", { name: deleting.name }) });
            setDeleting(null);
          })
        }
      />
    </Page>
  );
}

/** The largest logo the server takes (`MAX_LOGO_BYTES`). */
const MAX_LOGO_BYTES = 1 << 20;

/**
 * The server's logo: upload, a preview on a dark and a light built-in theme (where it shows
 * beside the server's name in the app), and Remove behind a confirmation.
 */
function LogoSection({ themes }: { themes: Theme[] }) {
  const { t } = useTranslation();
  const brand = useBrand();
  const setLogo = useSetLogo();
  const input = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  const logo = brand?.logoUrl ?? null;
  const previews = [themes.find((th) => th.builtin && th.scheme === "dark"), themes.find((th) => th.builtin && th.scheme === "light")].filter((th) => th !== undefined);
  const failed = (e: unknown) =>
    setError(
      e instanceof ApiError && e.status === 413 ? t("admin.appearance.logoTooLarge") : e instanceof ApiError && e.status === 400 ? t("admin.appearance.logoUnreadable") : errorText(e),
    );
  const choose = (file: File | undefined) => {
    if (!file) return;
    setError(null);
    if (file.size > MAX_LOGO_BYTES) {
      setError(t("admin.appearance.logoTooLarge"));
      return;
    }
    settle(setLogo.mutateAsync(file), () => toast({ title: t("admin.appearance.logoSaved") }), failed);
  };
  return (
    <Section
      title={t("admin.appearance.logo")}
      id="setting-server-logo"
      actions={
        <Button icon={ImageUp} onClick={() => input.current?.click()} loading={setLogo.isPending && setLogo.variables !== null}>
          {logo ? t("admin.appearance.changeLogo") : t("admin.appearance.uploadLogo")}
        </Button>
      }
    >
      <div className={s.block}>
        <p className={shared.mutedSmall}>{t("admin.appearance.logoHelp")}</p>
        <ul className={s.logoPreviews} aria-label={t("admin.appearance.logoPreview")}>
          {previews.map((theme) => (
            <li key={theme.id} className={s.logoPreview} {...themeProps(theme)}>
              <ServerMark brand={brand} className={s.logoPreviewMark} />
              <span className={s.logoPreviewName}>{brand?.name}</span>
            </li>
          ))}
        </ul>
        {logo && (
          <div>
            <Button variant="ghost" icon={Trash2} onClick={() => setRemoving(true)}>
              {t("admin.appearance.removeLogo")}
            </Button>
          </div>
        )}
        <input
          ref={input}
          type="file"
          accept="image/png,image/jpeg,image/webp"
          hidden
          aria-label={t("admin.appearance.chooseLogo")}
          onChange={(e) => {
            choose(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
        {error && <FormError>{error}</FormError>}
      </div>
      <ConfirmDialog
        open={removing}
        onOpenChange={(o) => {
          if (!o) {
            setRemoving(false);
            setLogo.reset();
          }
        }}
        title={t("admin.appearance.removeLogoTitle")}
        consequence={t("admin.appearance.removeLogoBody")}
        confirmLabel={t("admin.appearance.removeLogo")}
        busy={setLogo.isPending}
        error={setLogo.error && removing ? <FormError>{errorText(setLogo.error)}</FormError> : null}
        onConfirm={() =>
          settle(setLogo.mutateAsync(null), () => {
            toast({ title: t("admin.appearance.logoRemoved") });
            setRemoving(false);
          })
        }
      />
    </Section>
  );
}
