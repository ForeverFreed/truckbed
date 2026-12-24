import { Fragment } from "react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { isMac, paletteKey } from "@/lib/globalShortcuts";
import { useShortcutsEnabled } from "@/lib/shortcuts";
import { Dialog } from "./Dialog";
import s from "./ShortcutSheet.module.css";

type Row = { keys: string[][]; label: string; single?: boolean };

/**
 * The `?` cheat sheet (DESIGN.md §10): every keyboard shortcut, grouped by where it works.
 * When single-key shortcuts are off it says so and lists only the ones that still work. A lazy
 * chunk; also reachable from My settings → Display, so it's never only behind a key.
 */
export default function ShortcutSheet({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const singleKeys = useShortcutsEnabled();
  const then = t("shortcuts.then");
  const groups: { title: string; rows: Row[] }[] = [
    {
      title: t("shortcuts.global"),
      rows: [
        { keys: [[paletteKey]], label: t("shortcuts.palette") },
        { keys: [["/"]], label: t("shortcuts.search"), single: true },
        { keys: [["G", then, "H"]], label: t("shortcuts.goHome"), single: true },
        { keys: [["G", then, "L"]], label: t("shortcuts.goLibraries"), single: true },
        { keys: [["G", then, "S"]], label: t("shortcuts.goSettings"), single: true },
        { keys: [["?"]], label: t("shortcuts.help"), single: true },
      ],
    },
    {
      title: t("shortcuts.items"),
      rows: [
        { keys: [[t("shortcuts.arrows")]], label: t("shortcuts.move") },
        { keys: [[t("shortcuts.keyEnter")]], label: t("shortcuts.open") },
        { keys: [["W"]], label: t("shortcuts.watched"), single: true },
        // `.` follows the preference; Shift+F10 always works.
        { keys: singleKeys ? [["."], [t("shortcuts.keyShift"), "F10"]] : [[t("shortcuts.keyShift"), "F10"]], label: t("shortcuts.menu") },
      ],
    },
    {
      title: t("shortcuts.selection"),
      rows: [
        { keys: [["X"]], label: t("shortcuts.select"), single: true },
        { keys: [[t("shortcuts.keySpace")]], label: t("shortcuts.selectRow") },
        { keys: [[isMac ? "\u2318A" : t("shortcuts.keyCtrl", { key: "A" })]], label: t("shortcuts.selectAll") },
        { keys: [[t("shortcuts.keyEsc")]], label: t("shortcuts.clearSelection") },
      ],
    },
    {
      title: t("shortcuts.player"),
      rows: [
        { keys: singleKeys ? [[t("shortcuts.keySpace")], ["K"]] : [[t("shortcuts.keySpace")]], label: t("shortcuts.playPause") },
        { keys: [["←/→"]], label: t("shortcuts.skip") },
        { keys: [[t("shortcuts.keyShift"), "←/→"]], label: t("shortcuts.chapter") },
        { keys: [["↑/↓"]], label: t("shortcuts.volume") },
        { keys: [["M"]], label: t("shortcuts.mute"), single: true },
        { keys: [["F"]], label: t("shortcuts.fullscreen"), single: true },
        { keys: [["C"]], label: t("shortcuts.subtitles"), single: true },
        { keys: [["A"]], label: t("shortcuts.audio"), single: true },
        { keys: [["N"]], label: t("shortcuts.next"), single: true },
        { keys: [["I"]], label: t("shortcuts.info"), single: true },
        { keys: [["0–9"]], label: t("shortcuts.jump"), single: true },
        { keys: [[t("shortcuts.keyEsc")]], label: t("shortcuts.exit") },
      ],
    },
  ];
  const shown = (r: Row) => singleKeys || !r.single;

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={t("shortcuts.title")} wide>
      {!singleKeys && (
        <p className={s.off}>
          {t("shortcuts.off")}{" "}
          <Link to="/settings/display?field=shortcuts" replace onClick={onClose}>
            {t("shortcuts.turnOn")}
          </Link>
        </p>
      )}
      <div className={s.groups}>
        {groups.map((g) => (
          <section key={g.title} className={s.group} aria-label={g.title}>
            <h3 className={s.groupTitle}>{g.title}</h3>
            <dl className={s.rows}>
              {g.rows.filter(shown).map((r) => (
                <div key={r.label} className={s.row}>
                  <dt className={s.keys}>
                    {r.keys.map((combo, i) => (
                      <span key={i} className={s.combo}>
                        {i > 0 && <span className={s.then}>{t("shortcuts.or")}</span>}
                        {combo.map((k, j) =>
                          k === then ? (
                            <span key={j} className={s.then}>
                              {k}
                            </span>
                          ) : (
                            <Fragment key={j}>
                              {j > 0 && combo[j - 1] !== then && <span className={s.then}>+</span>}
                              <kbd className={s.key}>{k}</kbd>
                            </Fragment>
                          ),
                        )}
                      </span>
                    ))}
                  </dt>
                  <dd className={s.label}>{r.label}</dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
