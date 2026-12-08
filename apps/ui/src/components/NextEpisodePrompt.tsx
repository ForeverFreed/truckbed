import type { ItemSummary } from "@truckbed/api-client";
import { Play, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button, IconButton } from "@/components/Button";
import { countdownPlan } from "@/lib/seriesPlayback";
import s from "./NextEpisodePrompt.module.css";

/**
 * Bottom-right next-episode prompt (DESIGN.md §8). Respects `autoplayNext`: counts down
 * and triggers `onPlay` when enabled, or waits for the viewer when off; cancel stops it.
 * A playlist's next entry uses it too (`queue`), with its own button label.
 */
export function NextEpisodePrompt({
  episode,
  label,
  autoplayNext,
  queue = false,
  seconds = 10,
  onPlay,
  onCancel,
}: {
  episode: ItemSummary;
  /** e.g. "S1 · E5 · Title"; defaults to the episode title. */
  label?: string;
  autoplayNext: boolean;
  /** What comes next is a playlist's next entry, not necessarily an episode. */
  queue?: boolean;
  seconds?: number;
  onPlay: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const plan = countdownPlan(autoplayNext, true, seconds);
  const [remaining, setRemaining] = useState<number | null>(plan.remainingSec);
  // The parent re-renders often (controls, stats); a new `onPlay` must not restart the tick.
  const onPlayRef = useRef(onPlay);
  useEffect(() => {
    onPlayRef.current = onPlay;
  });

  useEffect(() => {
    if (!plan.autoplay || remaining === null) return;
    if (remaining <= 0) {
      onPlayRef.current();
      return;
    }
    const timer = window.setTimeout(() => setRemaining((n) => (n === null ? null : n - 1)), 1000);
    return () => window.clearTimeout(timer);
  }, [plan.autoplay, remaining]);

  return (
    <aside className={s.prompt} aria-label={t("player.upNext")}>
      <div className={s.head}>
        <span className={s.kicker}>
          {plan.autoplay && remaining !== null ? t("player.upNextIn", { count: remaining }) : t("player.upNext")}
        </span>
        <IconButton icon={X} label={t("common.cancel")} variant="ghost" size="sm" onClick={onCancel} />
      </div>
      <p className={s.title}>{label ?? episode.title}</p>
      <div className={s.actions}>
        <Button variant="primary" size="md" icon={Play} onClick={onPlay} autoFocus>
          {queue ? t("player.playNextInQueue") : t("player.playNext")}
        </Button>
      </div>
    </aside>
  );
}
