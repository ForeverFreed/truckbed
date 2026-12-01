import type { Library, LibraryActivity, LibraryKind } from "@nitrate/api-client";
import { Ellipsis, Film, Plus, Tv, X } from "lucide-react";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { isBusy, useActivity, useLibraries, useLibraryMutations } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { RadioGroup } from "@/components/Toggle";
import { errorText } from "@/lib/errors";
import { formatDate, formatNumber } from "@/lib/format";
import s from "./Admin.module.css";
import { FolderPicker } from "./FolderPicker";

/** A path, not prose: the same in every language. */
const EXAMPLE_PATH = "/media/movies";

export default function AdminLibraries() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const welcome = params.get("welcome") === "1";
  const libs = useLibraries();
  const activity = useActivity();
  const m = useLibraryMutations();
  const adding = params.get("add") === "1" || (welcome && libs.data?.length === 0);
  const [editing, setEditing] = useState<Library | null>(null);
  const [deleting, setDeleting] = useState<Library | null>(null);
  const setAdding = (open: boolean) =>
    setParams((p) => {
      const n = new URLSearchParams(p);
      if (open) n.set("add", "1");
      else {
        n.delete("add");
        n.delete("welcome");
      }
      return n;
    });

  const list = libs.data ?? [];
  const nameOf = (id: number) => list.find((l) => l.id === id)?.name ?? "";
  const failed = (e: unknown) => toast({ title: errorText(e), tone: "error" });

  return (
    <Page
      title={t("nav.adminLibraries")}
      actions={
        <>
          {list.length > 0 && (
            <Button variant="secondary" onClick={() => m.scanAll.mutate(undefined, { onError: failed })} loading={m.scanAll.isPending}>
              {t("admin.libraries.scanAll")}
            </Button>
          )}
          <Button variant="primary" icon={Plus} onClick={() => setAdding(true)}>
            {t("admin.libraries.add")}
          </Button>
        </>
      }
    >
      {welcome && list.length === 0 && <p className={s.notice}>{t("admin.libraries.welcome")}</p>}
      <ActivityPanel activity={activity.data} nameOf={nameOf} />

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
                  <p className={s.muted}>
                    {lib.lastScanAt ? t("admin.libraries.lastScan", { when: formatDate(lib.lastScanAt) }) : t("admin.libraries.neverScanned")}
                  </p>
                </div>
                <div className={s.listActions}>
                  <Button
                    size="sm"
                    disabled={running || queued}
                    onClick={() => m.scan.mutate({ id: lib.id, refreshMetadata: false }, { onError: failed })}
                  >
                    {t("admin.libraries.scan")}
                  </Button>
                  <Menu trigger={<IconButton icon={Ellipsis} label={t("admin.libraries.moreFor", { name: lib.name })} size="sm" />}>
                    <MenuItem onSelect={() => setEditing(lib)}>{t("admin.libraries.edit")}</MenuItem>
                    <MenuItem
                      disabled={running || queued}
                      onSelect={() => m.scan.mutate({ id: lib.id, refreshMetadata: true }, { onError: failed })}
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

      <LibraryDialog open={adding} onOpenChange={setAdding} />
      <LibraryDialog key={editing?.id ?? "none"} open={editing !== null} onOpenChange={(o) => !o && setEditing(null)} library={editing ?? undefined} />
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
          m.remove.mutate(deleting.id, {
            onSuccess: () => {
              toast({ title: t("admin.libraries.deleted", { name: deleting.name }) });
              setDeleting(null);
            },
          })
        }
      />
    </Page>
  );
}

/** Scan progress: determinate whenever the total is known (DESIGN.md §6.10). */
function ActivityPanel({ activity, nameOf }: { activity: LibraryActivity | undefined; nameOf: (id: number) => string }) {
  const { t } = useTranslation();
  if (!isBusy(activity)) return null;
  const running = activity?.running;
  const phases: Record<string, string> = {
    scanning: t("admin.libraries.phaseScanning"),
    probing: t("admin.libraries.phaseProbing"),
    metadata: t("admin.libraries.phaseMetadata"),
    keyframes: t("admin.libraries.phaseKeyframes"),
  };
  const pct = running && running.total > 0 ? running.done / running.total : null;
  return (
    <div className={s.activity} role="status" aria-live="polite">
      <p>
        {running ? (
          <>
            <strong>{nameOf(running.libraryId)}</strong> · {phases[running.phase] ?? running.phase}
            {running.total > 0 && (
              <span className={s.muted}> · {t("admin.libraries.progress", { done: formatNumber(running.done), total: formatNumber(running.total) })}</span>
            )}
          </>
        ) : (
          t("admin.libraries.waiting")
        )}
        {activity && activity.queued.length > 0 && <span className={s.muted}> · {t("admin.libraries.queuedCount", { count: activity.queued.length })}</span>}
      </p>
      {pct !== null && (
        <span className={s.bar} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct * 100)} aria-label={t("admin.libraries.scanProgress")}>
          <span className={s.barFill} style={{ transform: `scaleX(${pct})` }} />
        </span>
      )}
    </div>
  );
}

/** Add (no `library`) or edit a library. */
function LibraryDialog({ open, onOpenChange, library }: { open: boolean; onOpenChange: (open: boolean) => void; library?: Library }) {
  const { t } = useTranslation();
  const m = useLibraryMutations();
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
    const done = {
      onSuccess: () => {
        onOpenChange(false);
        toast({ title: library ? t("admin.libraries.saved", { name: name.trim() }) : t("admin.libraries.added", { name: name.trim() }) });
        if (!library) {
          setName("");
          setPaths([""]);
        }
      },
      onError: (err: unknown) => setErrors({ form: errorText(err) }),
    };
    if (library) m.update.mutate({ id: library.id, name: name.trim(), paths: clean }, done);
    else m.create.mutate({ name: name.trim(), kind, paths: clean }, done);
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={library ? t("admin.libraries.editTitle", { name: library.name }) : t("admin.libraries.add")} wide>
      <Form onSubmit={submit}>
        <Field label={t("admin.libraries.name")} error={errors.name}>
          {(p) => <TextInput {...p} value={name} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
        {library ? (
          <p className={s.muted}>{library.kind === "movies" ? t("admin.libraries.kindMoviesFixed") : t("admin.libraries.kindShowsFixed")}</p>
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
          <p className={s.muted}>{t("admin.libraries.foldersHelp")}</p>
          {paths.map((p, i) => (
            <div key={i} className={s.pathRow}>
              <TextInput
                mono
                value={p}
                placeholder={EXAMPLE_PATH}
                aria-label={t("admin.libraries.folderN", { n: i + 1 })}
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
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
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