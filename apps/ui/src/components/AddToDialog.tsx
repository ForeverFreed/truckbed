import { ChevronRight } from "lucide-react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import shared from "@/styles/shared.module.css";
import s from "./AddToDialog.module.css";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";
import { Icon } from "./Icon";
import { Delayed, SkeletonText } from "./Skeleton";
import { ErrorState } from "./States";

/** A list something can be added to: a playlist, or a collection (planned). */
export type AddTarget = { id: number; name: string; detail?: string };

/**
 * The add-to picker (DESIGN.md §6.6): add the chosen titles to one of the viewer's lists, or
 * to a new one named here. A dialog rather than a submenu, so a remote, a phone's sheet and a
 * keyboard all reach every list. It knows nothing about playlists: `AddToPlaylist` fills it
 * in, and collections (planned) are to do the same with their own words.
 *
 * `onPick` and `onCreate` do the work and settle; the dialog shows `failure` and keeps what
 * was typed (§6.5).
 */
export function AddToDialog({
  title,
  description,
  targets,
  loadError,
  onRetry,
  emptyText,
  newLabel,
  createLabel,
  nameRequired,
  maxName,
  busy,
  failure,
  onPick,
  onCreate,
  onClose,
}: {
  title: string;
  description: ReactNode;
  /** `undefined` while loading. */
  targets: AddTarget[] | undefined;
  loadError: unknown;
  onRetry: () => void;
  /** Said where the list would be when there is nothing in it yet. */
  emptyText: string;
  /** The new list's name field. */
  newLabel: string;
  createLabel: string;
  nameRequired: string;
  maxName: number;
  busy: boolean;
  failure: string | null;
  onPick: (target: AddTarget) => void;
  onCreate: (name: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState<string | null>(null);
  const create = () => {
    const trimmed = name.trim();
    if (!trimmed) return setNameError(nameRequired);
    setNameError(null);
    onCreate(trimmed);
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      description={description}
      footer={
        <Button variant="ghost" onClick={onClose}>
          {t("common.cancel")}
        </Button>
      }
    >
      {loadError && !targets ? (
        <ErrorState error={loadError} onRetry={onRetry} />
      ) : !targets ? (
        <Delayed>
          <SkeletonText lines={3} />
        </Delayed>
      ) : targets.length === 0 ? (
        <p className={shared.mutedSmall}>{emptyText}</p>
      ) : (
        <ul className={s.targets}>
          {targets.map((target) => (
            <li key={target.id}>
              <button type="button" className={s.target} disabled={busy} onClick={() => onPick(target)}>
                <span className={s.text}>
                  <span className={s.name}>{target.name}</span>
                  {target.detail && <span className={s.detail}>{target.detail}</span>}
                </span>
                <Icon icon={ChevronRight} size="md" className={s.chevron} />
              </button>
            </li>
          ))}
        </ul>
      )}
      <Form
        className={s.create}
        onSubmit={(e) => {
          e.preventDefault();
          create();
        }}
      >
        <Field label={newLabel} error={nameError}>
          {(props) => <TextInput {...props} value={name} maxLength={maxName} autoComplete="off" onChange={(e) => setName(e.target.value)} />}
        </Field>
        <div>
          <Button type="submit" variant="primary" loading={busy}>
            {createLabel}
          </Button>
        </div>
      </Form>
      <FormError>{failure}</FormError>
    </Dialog>
  );
}
