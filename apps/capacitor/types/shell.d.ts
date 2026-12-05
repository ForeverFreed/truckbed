// Types for assets/shell.js and the picker in www/ (checked with `pnpm --filter @truckbed/capacitor typecheck`): the
// bridge contract comes from the UI's own source, so a change there that the shell doesn't follow
// fails the check.
import type { ClientCapabilities } from "@truckbed/api-client";
import type { ShellBridge as Bridge } from "../../ui/src/platform/bridge";
import type * as P from "../../ui/src/player/types";

declare global {
  type ShellBridge = Bridge;
  type Player = P.Player;
  type PlayerEvent = P.PlayerEvent;
  type PlayerSource = P.PlayerSource;
  type PlayerLevel = P.PlayerLevel;
  type PlayerError = P.PlayerError;

  /** What PlayerHost.kt sends with every `player` event. */
  type NativePlayerMessage = {
    /** The `load` call this state belongs to. */
    load: number;
    state: {
      currentTime: number;
      duration: number;
      paused: boolean;
      ended: boolean;
      loading: boolean;
      bufferedEnd: number;
      levels: PlayerLevel[];
      level: number;
      playingLevel: number;
      error: PlayerError | null;
      stats: { dropped: number; decoded: number };
    };
    events: PlayerEvent[];
  };

  /** What the server picker hears back about one address. */
  type ProbeAnswer =
    | { ok: true; name: string; version: string }
    | { ok: false; reason: "unreachable" | "tls" | "not-truckbed" }
    /** The address redirects to `to` (a normalized server URL). */
    | { ok: false; reason: "moved"; to: string };

  /** The shell's Capacitor plugin (ShellPlugin.kt). */
  type ShellPlugin = {
    /** Asks the server at `url` who it is. */
    probe(args: { url: string }): Promise<ProbeAnswer>;
    /** Remembers `url` and reopens the shell with that server's UI. */
    connect(args: { url: string }): Promise<void>;
    /** The remembered server, if any, and whether the picker shows because it didn't answer. */
    server(): Promise<{ url: string | null; unreachable: boolean }>;
    player(args: Record<string, unknown>): Promise<void>;
    setFullscreen(args: Record<string, unknown>): Promise<void>;
    pipHint(args: Record<string, unknown>): Promise<void>;
    changeServer(args: Record<string, unknown>): Promise<void>;
    addListener(event: "player", fn: (msg: NativePlayerMessage) => void): Promise<unknown>;
  };

  interface Window {
    truckbedShell?: ShellBridge;
    __truckbedInit?: { name: string; capabilities: Partial<ClientCapabilities> };
    Capacitor?: { Plugins?: { TruckBedShell?: ShellPlugin } };
  }
}
