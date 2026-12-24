import { ArrowLeft } from "lucide-react";
import { useEffect, useEffectEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useServerReachable } from "@/api/connection";
import { IconButton } from "@/components/Button";
import { Delayed } from "@/components/Skeleton";
import { cx } from "@/lib/cx";
import { usePageTitle } from "@/lib/pageTitle";
import { platform } from "@/platform";
import controls from "@/components/PlayerControls.module.css";
import shared from "@/styles/shared.module.css";
import s from "./Player.module.css";

/**
 * The player's screen while there is nothing to play yet (DESIGN.md §8): its top bar with Back,
 * and what stands in for the picture. Esc and a remote's Back leave, as in the player.
 */
export function PlayerScreen({ heading, onBack, children }: { heading?: string; onBack: () => void; children: ReactNode }) {
  const { t } = useTranslation();
  const onKey = useEffectEvent((e: KeyboardEvent) => {
    if (e.defaultPrevented || !(e.key === "Escape" || platform.isBackKey(e))) return;
    e.preventDefault();
    onBack();
  });
  useEffect(() => {
    const listener = (e: KeyboardEvent) => onKey(e);
    // Before the app's own handling of a remote's Back, which stays put at the app's first page:
    // from a player opened by a link, Back leads to the title.
    window.addEventListener("keydown", listener, true);
    return () => window.removeEventListener("keydown", listener, true);
  }, []);
  return (
    // Dark whatever the theme, like the player it turns into (styles/themes.css).
    <div className={s.message} data-on-media="">
      <div className={s.top}>
        <IconButton icon={ArrowLeft} label={t("common.back")} onClick={onBack} variant="overlay" size="lg" />
        {heading && (
          <div className={s.titles}>
            <h1 className={s.title}>{heading}</h1>
          </div>
        )}
      </div>
      {children}
    </div>
  );
}

/** Something the player needs is still on its way: the same ring and words as a stream that loads. */
export function PlayerWaiting({ heading, onBack }: { heading?: string; onBack: () => void }) {
  const { t } = useTranslation();
  const reachable = useServerReachable();
  usePageTitle(heading ?? t("player.loading"));
  return (
    <PlayerScreen heading={heading} onBack={onBack}>
      {/* The live region is always there; its text appears with the ring. */}
      <div className={controls.loadingStatus} role="status">
        <Delayed>
          <div className={controls.spinner}>
            <span className={cx(controls.ring, !reachable && controls.ringRetry, shared.spin)} aria-hidden="true" />
            <span className={controls.loadingText}>{reachable ? t("player.loading") : t("states.offline")}</span>
          </div>
        </Delayed>
      </div>
    </PlayerScreen>
  );
}
