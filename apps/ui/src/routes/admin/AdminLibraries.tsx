import type { Library, LibraryKind } from "@truckbed/api-client";
import { Ellipsis, Film, Plus, Tv, X } from "lucide-react";
import { useEffect, useEffectEvent, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { hasCode } from "@/api/client";
import { useActivity, useLibraries, useLibraryMutations } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { Notice } from "@/components/Notice";
import { Page } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { RadioGroup } from "@/components/Toggle";
import { errorText, refusalText } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import { FolderPicker } from "./FolderPicker";
import { ScanProgress } from "./ScanProgress";
import "@/i18n/admin";

/** A path, not prose: the same in every language. */
const EXAMPLE_PATH = "/media/movies";

/** Server → Libraries: the libraries, their scans, and (as `children`) the library settings. */
export default function AdminLibraries({ children }: { children?: ReactNode }) {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const libs = useLibraries();
  const activity = useActivity();
  const m = useLibraryMutations();
  // A link here can open the Add library dialog: `?add=1`, or first-run setup's `?welcome=1`. Each
  // does it once: the page takes note and drops the parameter before the dialog opens, so its Back
  // entry (`useBackToClose`) is the only one, and going back or reloading doesn't open it again.
  const asked = params.get("add") === "1" ? "add" : params.get("welcome") === "1" ? "welcome" : null;
  const [opened, setOpened] = useState(asked);
  if (asked && asked !== opened) setOpened(asked);
  const dropAsked = useEffectEvent(() =>
    setParams(
      (p) => {
        const n = new URLSearchParams(p);
        n.delete("add");
        n.delete("welcome");
        return n;
      },
      { replace: true },
    ),
  );
  useEffect(() => {
    if (asked) dropAsked();
  }, [asked]);
  const welcome = opened === "welcome" && libs.data?.length === 0;
  const adding = !asked && (opened === "add" || welcome);
  const [editing, setEditing] = useState<Library | null>(null);
  const [deleting, setDeleting] = useState<Library | null>(null);

  const list = libs.data ?? [];
  const nameOf = (id: number) => list.find((l) => l.id === id)?.name ?? "";
  // Said wherever the admin is by then: these outlive the page.
  const start = (run: Promise<unknown>) => settle(run, () => {}, (e) => toast({ title: errorText(e), tone: "error" }));

  return (
    <Page
      title={t("nav.adminLibraries")}
      actions={
        <>
          {list.length > 0 && (
            <Button variant="secondary" onClick={() => start(m.scanAll.mutateAsync())} loading={m.scanAll.isPending}>
              {t("admin.libraries.scanAll")}
            </Button>
          )}
          {/* Primary only on an empty server; otherwise the settings' Save is the page's one primary action. */}
          <span id="setting-add-library">
            <Button variant={libs.data?.length === 0 ? "primary" : "secondary"} icon={Plus} onClick={() => setOpened("add")}>
              {t("admin.libraries.add")}
            </Button>
          </span>
        </>
      }
    >
      {welcome && <Notice className={s.welcome}>{t("admin.libraries.welcome")}</Notice>}
      <ScanProgress activity={activity.data} nameOf={nameOf} />

      {libs.error && !libs.data ? (
        <ErrorState error={libs.error} onRetry={() => void libs.refetch()} />
      ) : !libs.data ? (
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      ) : list.length === 0 ? (
        <EmptyState title={t("home.noLibrariesTitle")}>{t("home.noLibrariesAdmin")}</EmptyState>
      ) : (
        <ul className={s.list}>
          {list.map((lib) => {
            const running = activity.data?.running?.libraryId === lib.id;
            const queued = activity.data?.queued.includes(lib.id) ?? false;
            return (
              <li key={lib.id} className={s.listItem}>
                <Icon icon={lib.kind === "movies" ? Film : Tv} size="lg" className={s.listIcon} />
                <div className={s.listMain}>
                  <div className={s.listTitle}>
                    <h2 className={s.listName}>{lib.name}</h2>
                    {running && <Badge tone="accent">{t("admin.libraries.scanning")}</Badge>}
                    {queued && <Badge>{t("admin.libraries.queued")}</Badge>}
                  </div>
                  <ul className={s.paths}>
                    {(lib.paths ?? []).map((p) => (
                      <li key={p}>
                        <CopyValue value={p} />
                      </li>
                    ))}
                  </ul>
                  <p className={shared.mutedSmall}>
                    {lib.lastScanAt ? t("admin.libraries.lastScan", { when: formatDate(lib.lastScanAt) }) : t("admin.libraries.neverScanned")}
                  </p>
                </div>
                <div className={s.listActions}>
                  <Button
                    size="sm"
                    disabled={running || queued}
                    onClick={() => start(m.scan.mutateAsync({ id: lib.id, refreshMetadata: false }))}
                  >
                    {t("admin.libraries.scan")}
                  </Button>
                  <Menu trigger={<IconButton icon={Ellipsis} label={t("admin.libraries.moreFor", { name: lib.name })} size="sm" />}>
                    <MenuItem onSelect={() => setEditing(lib)}>{t("admin.libraries.edit")}</MenuItem>
                    <MenuItem
                      disabled={running || queued}
                      onSelect={() => start(m.scan.mutateAsync({ id: lib.id, refreshMetadata: true }))}
                    >
                      {t("admin.libraries.refreshMetadata")}
                    </MenuItem>
                    <MenuSeparator />
                    <MenuItem danger onSelect={() => setDeleting(lib)}>
                      {t("admin.libraries.delete")}
                    </MenuItem>
                  </Menu>
                </div>
              </li>
            );
          })}
        </ul>
      )}

      {children}
      {/* Mounted only while open: each one starts from its own library, or from nothing. */}
      {adding && <LibraryDialog onClose={() => setOpened(null)} />}
      {editing && <LibraryDialog key={editing.id} onClose={() => setEditing(null)} library={editing} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => {
          if (!o) {
            setDeleting(null);
            m.remove.reset();
          }
        }}
        title={t("admin.libraries.deleteTitle", { name: deleting?.name ?? "" })}
        consequence={t("admin.libraries.deleteConsequence")}
        confirmLabel={t("admin.libraries.delete")}
        busy={m.remove.isPending}
        error={m.remove.error ? <FormError>{errorText(m.remove.error)}</FormError> : null}
        onConfirm={() =>
          deleting &&
          settle(m.remove.mutateAsync(deleting.id), () => {
            toast({ title: t("admin.libraries.deleted", { name: deleting.name }) });
            setDeleting(null);
          })
        }
      />
    </Page>
  );
}

/** Whether an error at the folders is about this one: the server quotes its path in backticks. */
const namesFolder = (error: string, path: string) => error.includes(`\`${path}\``);

/** Add (no `library`) or edit a library. */
function LibraryDialog({ onClose, library }: { onClose: () => void; library?: Library }) {
  const { t } = useTranslation();
  const m = useLibraryMutations();
  const stillOpen = useStillMounted();
  const [name, setName] = useState(library?.name ?? "");
  const [kind, setKind] = useState<LibraryKind>(library?.kind ?? "movies");
  const [paths, setPaths] = useState<string[]>(library?.paths?.length ? library.paths : [""]);
  const [errors, setErrors] = useState<{ name?: string; paths?: string; form?: string }>({});
  const [picking, setPicking] = useState<number | null>(null);
  const mutation = library ? m.update : m.create;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const clean = paths.map((p) => p.trim()).filter(Boolean);
    const errs: typeof errors = {};
    if (!name.trim()) errs.name = t("admin.libraries.nameRequired");
    if (clean.length === 0) errs.paths = t("admin.libraries.folderRequired");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    const done = () => {
      if (stillOpen()) onClose();
      toast({ title: library ? t("admin.libraries.saved", { name: name.trim() }) : t("admin.libraries.added", { name: name.trim() }) });
    };
    const failed = (err: unknown) => {
      if (stillOpen()) setErrors({ [hasCode(err, "invalid_folder") ? "paths" : "form"]: refusalText(err) });
      else toast({ title: refusalText(err), tone: "error" });
    };
    if (library) settle(m.update.mutateAsync({ id: library.id, name: name.trim(), paths: clean }), done, failed);
    else settle(m.create.mutateAsync({ name: name.trim(), kind, paths: clean }), done, failed);
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={library ? t("admin.libraries.editTitle", { name: library.name }) : t("admin.libraries.add")} wide>
      <Form onSubmit={submit}>
        <Field label={t("admin.libraries.name")} error={errors.name}>
          {(p) => <TextInput {...p} value={name} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
        {library ? (
          <p className={shared.mutedSmall}>{library.kind === "movies" ? t("admin.libraries.kindMoviesFixed") : t("admin.libraries.kindShowsFixed")}</p>
        ) : (
          <RadioGroup<LibraryKind>
            label={t("admin.libraries.contains")}
            value={kind}
            onValueChange={setKind}
            options={[
              { value: "movies", label: t("admin.libraries.kindMovies") },
              { value: "shows", label: t("admin.libraries.kindShows") },
            ]}
          />
        )}
        <fieldset className={s.paths}>
          <legend className={s.legend}>{t("admin.libraries.folders")}</legend>
          <p className={shared.mutedSmall}>{t("admin.libraries.foldersHelp")}</p>
          {paths.map((p, i) => (
            <div key={i} className={s.pathRow}>
              <TextInput
                mono
                value={p}
                placeholder={EXAMPLE_PATH}
                aria-label={t("admin.libraries.folderN", { n: i + 1 })}
                aria-invalid={errors.paths && namesFolder(errors.paths, p.trim()) ? true : undefined}
                spellCheck={false}
                autoCapitalize="none"
                onChange={(e) => setPaths(paths.map((x, j) => (j === i ? e.target.value : x)))}
              />
              <Button onClick={() => setPicking(i)}>{t("admin.libraries.browse")}</Button>
              {paths.length > 1 && (
                <IconButton icon={X} label={t("admin.libraries.removeFolder", { n: i + 1 })} onClick={() => setPaths(paths.filter((_, j) => j !== i))} />
              )}
            </div>
          ))}
          {errors.paths && <FormError>{errors.paths}</FormError>}
          <div>
            <Button variant="ghost" size="sm" icon={Plus} onClick={() => setPaths([...paths, ""])}>
              {t("admin.libraries.addFolder")}
            </Button>
          </div>
        </fieldset>
        <FormError>{errors.form}</FormError>
        <div className={s.formActions}>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={mutation.isPending}>
            {library ? t("common.save") : t("admin.libraries.addAndScan")}
          </Button>
        </div>
      </Form>
      {picking !== null && (
        <FolderPicker
          open
          onOpenChange={(o) => !o && setPicking(null)}
          initialPath={paths[picking] || undefined}
          onPick={(path) => {
            setPaths(paths.map((x, j) => (j === picking ? path : x)));
            setPicking(null);
          }}
        />
      )}
    </Dialog>
  );
}