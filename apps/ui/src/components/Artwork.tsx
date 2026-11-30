import { itemImageUrl, type ImageKind, type ImageRef } from "@nitrate/api-client";
import { useState, type CSSProperties } from "react";

type Props = {
  item: { id: number; images: ImageRef[]; title: string };
  kind: ImageKind;
  /** Requested pixel width; the server rounds up to a standard size. */
  width: number;
  /** Aspect box: "poster" 2:3, "wide" 16:9. Fixed so nothing jumps when the image loads. */
  shape: "poster" | "wide";
  /** Text for the placeholder when there's no artwork. Defaults to the title. */
  label?: string;
  sublabel?: string;
  eager?: boolean;
};

/** Artwork in a fixed aspect-ratio box, with a styled title placeholder when there is none. */
export function Artwork({ item, kind, width, shape, label, sublabel, eager }: Props) {
  const url = itemImageUrl(item, kind, width);
  const [failed, setFailed] = useState(false);
  const hue = 255 + ((item.id * 37) % 50) - 25;

  return (
    <div className={`art art-${shape}`}>
      {url && !failed ? (
        <img
          src={url}
          alt=""
          loading={eager ? "eager" : "lazy"}
          decoding="async"
          onError={() => setFailed(true)}
        />
      ) : (
        <div className="art-placeholder" style={{ "--ph-hue": hue } as CSSProperties} aria-hidden="true">
          <span className="art-placeholder-title">{label ?? item.title}</span>
          {sublabel && <span className="art-placeholder-sub">{sublabel}</span>}
        </div>
      )}
    </div>
  );
}
