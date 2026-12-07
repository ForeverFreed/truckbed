import { shell } from "@/platform";
import type { Player } from "./types";
import { WebPlayer } from "./web";

export type { Player, PlayerError, PlayerEvent, PlayerLevel, PlayerMetadata, PlayerSource, PlayerStats, PlayerSubtitle } from "./types";

/** The player for this device: the shell's native one if it has one, else the browser's. */
export function createPlayer(video: HTMLVideoElement): Player {
  return shell?.createPlayer?.(video) ?? new WebPlayer(video);
}
