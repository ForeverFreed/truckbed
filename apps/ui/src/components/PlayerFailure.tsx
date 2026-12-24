import { useTranslation } from "react-i18next";
import type { PlaybackFailure } from "@/player/decisions";
import { Button } from "./Button";
import { Disclosure } from "./Disclosure";
import s from "./PlayerFailure.module.css";

/**
 * The message in the middle of the player when playback stops (DESIGN.md §8): what happened in
 * words, one action (Retry, "Try a lower quality" for a video this device can't play, or Reload
 * when the engine's code is gone from the server) and Back, and the technical reason under Details.
 */
export function PlayerFailure(props: {
  failure: PlaybackFailure;
  /** The container and codecs of what couldn't play, shown under Details for `unsupported`. */
  media: string;
  /** "Try a lower quality" is offered (it hasn't been tried yet). */
  canTryLower: boolean;
  onRetry: () => void;
  onTryLower: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation();
  const { failure } = props;
  return (
    <div className={s.failure} role="alert">
      <h2 className={s.failureTitle}>
        {failure.kind === "unsupported"
          ? t("player.cantPlay")
          : failure.kind === "server"
            ? t("player.cantStart")
            : failure.kind === "remoteLimit"
              ? t("player.remoteLimit")
              : failure.kind === "stopped"
                ? t("player.stoppedByAdmin")
                : failure.kind === "pausedTimeout"
                  ? t("player.pausedTooLong")
                  : failure.kind === "outdated"
                    ? t("states.outdatedTitle")
                    : t("player.interrupted")}
      </h2>
      {failure.message && (
        <div className={s.failureMessage}>
          <p className={s.failureKicker}>{t("player.messageFrom", { name: failure.message.senderName })}</p>
          <p className={s.failureText}>{failure.message.text}</p>
        </div>
      )}
      {failure.kind === "remoteLimit" && <p className={s.failureHelp}>{t("player.remoteLimitHelp")}</p>}
      {failure.kind === "outdated" && <p className={s.failureHelp}>{t("states.outdatedBody")}</p>}
      <div className={s.failureActions}>
        {failure.kind === "outdated" ? (
          <Button variant="primary" onClick={() => window.location.reload()} autoFocus>
            {t("common.reload")}
          </Button>
        ) : failure.kind !== "unsupported" ? (
          <Button variant="primary" onClick={props.onRetry} autoFocus>
            {t("common.retry")}
          </Button>
        ) : props.canTryLower ? (
          <Button variant="primary" onClick={props.onTryLower} autoFocus>
            {t("player.tryLowerQuality")}
          </Button>
        ) : null}
        <Button variant="secondary" onClick={props.onBack}>
          {t("common.back")}
        </Button>
      </div>
      {(failure.kind === "unsupported" || failure.detail) && (
        <Disclosure summary={t("player.details")} size="sm">
          {failure.kind === "unsupported" && <p className={s.failureDetail}>{props.media}</p>}
          {failure.detail && <p className={s.failureDetail}>{failure.detail}</p>}
        </Disclosure>
      )}
    </div>
  );
}
