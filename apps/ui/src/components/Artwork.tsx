import { itemImageUrl, type ImageKind, type ImageRef, type ItemKind } from "@truckbed/api-client";
import { Clapperboard, Film, Image as ImageIcon, Tv } from "lucide-react";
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
  const color = item.images.find((i) => i.kind === kind)?.color;
  const [failed, setFailed] = useState(false);
  const [loaded, setLoaded] = useState(false);
  return (
    // The image's average colour fills the box until it loads (blur-up stand-in, §7.1).
    <div className={cx(s.box, s[shape], className)} style={url && !failed && color ? { backgroundColor: color } : undefined}>
      {url && !failed ? (
        <img
          className={cx(s.img, loaded && s.loaded)}
          src={url}
          alt=""
          loading={eager ? "eager" : "lazy"}
          decoding="async"
          onLoad={() => setLoaded(true)}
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

/**
 * A picture from a URL that isn't the server's artwork (a plugin's result), in the same
 * reserved box. Sent without a referrer. Missing or failing, it falls back to the type icon
 * alone: the title is shown beside it.
 */
export function UrlArtwork({ src, shape, className }: { src: string | null; shape: ArtShape; className?: string }) {
  const [failed, setFailed] = useState<string | null>(null);
  const [loaded, setLoaded] = useState<string | null>(null);
  const shown = src !== null && failed !== src;
  return (
    <div className={cx(s.box, s[shape], className)}>
      {shown ? (
        <img
          className={cx(s.img, loaded === src && s.loaded)}
          src={src}
          alt=""
          loading="lazy"
          decoding="async"
          referrerPolicy="no-referrer"
          onLoad={() => setLoaded(src)}
          onError={() => setFailed(src)}
        />
      ) : (
        <div className={s.fallback} aria-hidden="true">
          <Icon icon={ImageIcon} size="md" className={s.fallbackIcon} />
        </div>
      )}
    </div>
  );
}
