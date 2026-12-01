import { itemImageUrl, type ImageKind, type ImageRef, type ItemKind } from "@nitrate/api-client";
import { Clapperboard, Film, Tv } from "lucide-react";
import { useState } from "react";
import { cx } from "@/lib/cx";
import { Icon } from "./Icon";
import s from "./Artwork.module.css";

export type ArtShape = "poster" | "landscape" | "square";

/**
 * Artwork in a reserved box of a fixed shape (no layout shift, DESIGN.md §6.2), lazy-loaded
 * at the size it's drawn ×DPR from the server's resized copies (§7.1). Missing or failing
 * artwork falls back to the title on --surface-2 with a type icon; never a broken image.
 */
export function Artwork({
  item,
  kind,
  shape,
  width,
  eager,
  className,
}: {
  item: { id: number; images: ImageRef[]; title: string; kind: ItemKind };
  kind: ImageKind;
  shape: ArtShape;
  /** Rendered width in CSS pixels; the request is scaled by the device pixel ratio. */
  width: number;
  eager?: boolean;
  className?: string;
}) {
  const url = itemImageUrl(item, kind, Math.round(width * (window.devicePixelRatio || 1)));
  const [failed, setFailed] = useState(false);
  return (
    <div className={cx(s.box, s[shape], className)}>
      {url && !failed ? (
        <img
          className={s.img}
          src={url}
          alt=""
          loading={eager ? "eager" : "lazy"}
          decoding="async"
          onError={() => setFailed(true)}
        />
      ) : (
        <div className={s.fallback} aria-hidden="true">
          <Icon icon={item.kind === "movie" ? Film : item.kind === "episode" ? Clapperboard : Tv} size="md" className={s.fallbackIcon} />
          <span className={s.fallbackTitle}>{item.title}</span>
        </div>
      )}
    </div>
  );
}
