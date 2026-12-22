import { useBrand, type Brand } from "@/lib/branding";
import { cx } from "@/lib/cx";
import s from "./ServerMark.module.css";

/**
 * The server's logo, or TruckBed's mark without one (DESIGN.md §5.1, §11.1). The caller's
 * class sets `--mark-size` (the height; the mark is square) and may set `--logo-max-w`. A logo
 * keeps its aspect ratio and is never stretched. `brand` is `null` only before the server's
 * first answer on a first visit: the box keeps its size, so nothing swaps in later.
 * `alt` is empty where the server's name shows as text beside it. `full` draws TruckBed's
 * whole mark (the truck) where there's room for it, not the small square one (the fox).
 */
export function ServerMark({ brand, alt = "", full = false, className }: { brand: Brand | null; alt?: string; full?: boolean; className?: string }) {
  if (!brand) return <span className={cx(s.mark, className)} aria-hidden="true" />;
  if (brand.logoUrl) return <img src={brand.logoUrl} alt={alt} className={cx(s.logo, className)} />;
  // The width and height give the box its shape before the file has loaded.
  if (full) return <img src="/logo.svg" width={158} height={107} alt={alt} className={cx(s.logo, className)} />;
  return <img src="/favicon.svg" alt={alt} className={cx(s.mark, className)} />;
}

/**
 * The signed-out pages' heading mark (DESIGN.md §11.1): the owner's logo on its own (its
 * text alternative is the server's name), or TruckBed's whole mark with the server's name
 * beside it.
 */
export function ServerBrand() {
  const brand = useBrand();
  if (brand?.logoUrl) return <ServerMark brand={brand} alt={brand.name} className={s.brandMark} />;
  return (
    <p className={s.brand}>
      <ServerMark brand={brand} full className={s.brandMark} />
      <span className={s.brandName}>{brand?.name}</span>
    </p>
  );
}
