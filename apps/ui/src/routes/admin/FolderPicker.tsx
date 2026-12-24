import { CornerLeftUp, Folder, HardDrive } from "lucide-react";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDirectories } from "@/api/queries";
import { Button } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { Dialog } from "@/components/Dialog";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import "@/i18n/admin";

/** Browse the server's folders (GET /system/directories) and pick one. */
export function FolderPicker({
  open,
  onOpenChange,
  initialPath,
  onPick,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialPath?: string;
  onPick: (path: string) => void;
}) {
  const { t } = useTranslation();
  const hintId = useId();
  const [path, setPath] = useState(initialPath ?? "");
  const [typed, setTyped] = useState(initialPath ?? "");
  const listing = useDirectories(path);
  const go = (p: string) => {
    setPath(p);
    setTyped(p);
  };
  const current = listing.data?.path ?? path;
  // A failed refetch keeps the listing, and the listing stays in use.
  const failed = listing.error && !listing.data;
  // The button takes the folder in the path box, never the one listed before it: not while the
  // last listing stands in for the one being opened, nor for a typed path that wasn't opened.
  const opening = listing.isPlaceholderData;
  const unopened = typed.trim() !== path;

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("admin.libraries.chooseFolder")}
      wide
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="primary"
            disabled={!current || Boolean(failed) || opening || unopened}
            aria-describedby={unopened ? hintId : undefined}
            onClick={() => onPick(current)}
          >
            {t("admin.libraries.useFolder")}
          </Button>
        </>
      }
    >
      {/* Not a <form>: it's shown from inside the library form, and forms can't nest. */}
      <div className={s.pickerPath}>
        <TextInput
          mono
          aria-label={t("admin.libraries.folderPath")}
          value={typed}
          placeholder="/"
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              go(typed.trim());
            }
          }}
          spellCheck={false}
          autoCapitalize="none"
        />
        <Button onClick={() => go(typed.trim())}>{t("admin.libraries.open")}</Button>
      </div>
      <div className={s.pickerList} aria-live="polite">
        {failed ? (
          <ErrorState error={listing.error} title={t("admin.libraries.cantOpenFolder")} />
        ) : !listing.data ? (
          <Delayed>
            <SkeletonText lines={6} />
          </Delayed>
        ) : (
          <ul>
            {listing.data.parent !== undefined && listing.data.parent !== null && (
              <li>
                <button type="button" className={s.pickerEntry} onClick={() => go(listing.data?.parent ?? "")}>
                  <Icon icon={CornerLeftUp} size="sm" />
                  {t("admin.libraries.upOneLevel")}
                </button>
              </li>
            )}
            {path !== "" && (listing.data.parent === undefined || listing.data.parent === null) && (
              <li>
                <button type="button" className={s.pickerEntry} onClick={() => go("")}>
                  <Icon icon={HardDrive} size="sm" />
                  {t("admin.libraries.allRoots")}
                </button>
              </li>
            )}
            {listing.data.directories.map((d) => (
              <li key={d.path}>
                <button type="button" className={s.pickerEntry} onClick={() => go(d.path)}>
                  <Icon icon={Folder} size="sm" />
                  <span className={s.mono}>{d.name}</span>
                </button>
              </li>
            ))}
            {listing.data.directories.length === 0 && <li className={shared.mutedSmall}>{t("admin.libraries.noSubfolders")}</li>}
          </ul>
        )}
      </div>
      {unopened ? (
        <p id={hintId} className={shared.mutedSmall}>
          {t("admin.libraries.openFirst")}
        </p>
      ) : (
        current &&
        !opening && (
          <p className={shared.mutedSmall}>
            {t("admin.libraries.selected")} <CopyValue value={current} />
          </p>
        )
      )}
    </Dialog>
  );
}
