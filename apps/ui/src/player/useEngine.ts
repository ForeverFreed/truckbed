import { useEffect, useState, type RefObject } from "react";
import { platform } from "@/platform";
import { createPlayer } from "./index";
import type { Player, PlayerLevel } from "./types";

/** What the engine plays: its name, the renditions, the viewer's pick (-1: Auto) and the height playing (ABR). */
export type EngineStream = { engine: string; levels: readonly PlayerLevel[]; level: number; height: number | null };

/**
 * The player screen's engine (`createPlayer`) on its `<video>`: it lives as long as the screen,
 * and claims the remote's media keys meanwhile. `stream` follows the engine's `stream` events.
 */
export function usePlayerEngine(videoRef: RefObject<HTMLVideoElement | null>) {
  const [player, setPlayer] = useState<Player | null>(null);
  const [stream, setStream] = useState<EngineStream>({ engine: "", levels: [], level: -1, height: null });
  useEffect(() => {
    const p = createPlayer(videoRef.current!);
    setPlayer(p);
    platform.mediaKeys(true);
    const offStream = p.on("stream", () =>
      setStream({ engine: p.engine, levels: [...p.levels], level: p.level, height: p.levels[p.playingLevel]?.height ?? null }),
    );
    return () => {
      offStream();
      platform.mediaKeys(false);
      p.destroy();
    };
  }, [videoRef]);
  return { player, stream };
}

/**
 * Whether the player can send the current source to another screen (the browser's Remote
 * Playback API: Chromium on Android, some TVs; plain files only). `source` identifies it.
 */
export function useCastAvailable(player: Player | null, source: string | null): boolean {
  // Keyed by source, so a new stream starts out unavailable until the player says otherwise.
  const [available, setAvailable] = useState<{ source: string; available: boolean } | null>(null);
  useEffect(() => {
    if (!player?.cast || !source) return;
    return player.cast.watch((a) => setAvailable({ source, available: a }));
  }, [player, source]);
  return Boolean(source && available?.source === source && available.available);
}
