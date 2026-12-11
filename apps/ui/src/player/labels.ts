// How the player's menus and overlays name tracks and the way a stream plays.
import type { MediaStream, PlaybackInfo, SubtitleTrack } from "@truckbed/api-client";
import { i18n } from "@/i18n";
import { channelsLabel, codecName, joinMeta, languageName } from "@/lib/format";

/** A track title that only repeats a tag we print anyway ("Commentary") adds nothing. */
function sameText(a: string | null | undefined, b: string): boolean {
  return Boolean(a) && a!.trim().toLowerCase() === b.trim().toLowerCase();
}

/** A subtitle track as the subtitles menu and a shell's engine name it: language, title and tags. */
export function subtitleLabel(track: SubtitleTrack): string {
  const name = languageName(track.language);
  const commentary = i18n.t("tech.commentary");
  const base = track.title && !sameText(track.title, name) && !(track.isCommentary && sameText(track.title, commentary)) ? i18n.t("player.trackTitled", { language: name, title: track.title }) : name;
  const tags = joinMeta([
    track.isForced && i18n.t("player.forced"),
    track.isHearingImpaired && i18n.t("tech.sdh"),
    track.isCommentary && i18n.t("tech.commentary"),
    track.format === "image" && i18n.t("player.imageSubtitle"),
  ]);
  return tags ? i18n.t("player.trackTagged", { track: base, tags }) : base;
}

/** An audio track as the audio menu names it. */
export function audioLabel(stream: MediaStream): string {
  const channels = channelsLabel(stream);
  // Files often name the track "Stereo" or "5.1": don't print that twice.
  const commentary = i18n.t("tech.commentary");
  const title =
    stream.title && !sameText(stream.title, channels ?? "") && !sameText(stream.title, languageName(stream.language)) && !(stream.isCommentary && sameText(stream.title, commentary))
      ? stream.title
      : null;
  return joinMeta([languageName(stream.language), codecName(stream.codec), channels, title, stream.isCommentary && commentary]);
}

/** Plain-language "how this is playing", for the quality menu and the playback-info overlay. */
export function modeText(info: PlaybackInfo): string {
  if (info.mode === "direct") return i18n.t("player.modeDirect");
  if (info.mode === "remux") return i18n.t("player.modeRemux");
  return info.encoder && info.encoder !== "software" ? i18n.t("player.modeTranscodeGpu") : i18n.t("player.modeTranscodeCpu");
}
