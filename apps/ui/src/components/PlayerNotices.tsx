import { useTranslation } from "react-i18next";
import type { PlayerMessage } from "@/api/playback";
import type { ServerStopping } from "@/api/playerEvents";
import { Button } from "./Button";
import s from "./PlayerNotices.module.css";

/**
 * What the player shows over the picture while it keeps playing (DESIGN.md §8): the
 * server's notice that it is stopping or restarting, until it answers again, and messages
 * from someone who manages the server, the oldest first, each until dismissed (Dismiss,
 * or Back/Esc in the player). Nothing takes focus. One live region, always mounted, reads
 * out the notice or the message showing.
 */
export function PlayerNotices({ stopping, messages, onDismiss }: { stopping: ServerStopping | null; messages: readonly PlayerMessage[]; onDismiss: () => void }) {
  const { t } = useTranslation();
  const first = messages[0];
  const more = messages.length - 1;
  const stoppingText = stopping && (stopping.message ?? (stopping.restart ? t("player.serverRestarting") : t("player.serverStopping")));
  const spoken = stoppingText || (first ? t("player.messageAnnounce", { name: first.senderName, text: first.text }) : "");
  return (
    <>
      {(stoppingText || first) && (
        <div className={s.notices}>
          {stoppingText && (
            <div className={s.notice} data-notice="server">
              {stopping?.message && <p className={s.kicker}>{t("player.fromServer")}</p>}
              <p className={s.text}>{stoppingText}</p>
            </div>
          )}
          {first && (
            <aside className={s.notice} aria-label={t("player.messageFrom", { name: first.senderName })}>
              <p className={s.kicker}>{t("player.messageFrom", { name: first.senderName })}</p>
              <p className={s.text}>{first.text}</p>
              <div className={s.foot}>
                {more > 0 && <span className={s.more}>{t("player.moreMessages", { count: more })}</span>}
                <Button size="sm" onClick={onDismiss}>
                  {t("player.dismissMessage")}
                </Button>
              </div>
            </aside>
          )}
        </div>
      )}
      <div className="visually-hidden" role="status" aria-live="polite">
        {spoken}
      </div>
    </>
  );
}
