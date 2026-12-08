import { useBrand, type Brand } from "@/lib/branding";
import { cx } from "@/lib/cx";
import s from "./ServerMark.module.css";

/**
 * The server's logo, or TruckBed's mark without one (DESIGN.md §5.1, §11.1). The caller's
 * class sets `--mark-size` (the height; the mark is square) and may set `--logo-max-w`. A logo
 * keeps its aspect ratio and is never stretched. `brand` is `null` only before the server's
 * first answer on a first visit: the box keeps its size, so nothing swaps in later.
 * `alt` is empty where the server's name shows as text beside it.
 */
export function ServerMark({ brand, alt = "", className }: { brand: Brand | null; alt?: string; className?: string }) {
  if (!brand) return <span className={cx(s.mark, className)} aria-hidden="true" />;
  if (brand.logoUrl) return <img src={brand.logoUrl} alt={alt} className={cx(s.logo, className)} />;
  return <img src="/favicon.svg" alt={alt} className={cx(s.mark, className)} />;
}

/**
 * The signed-out pages' heading mark (DESIGN.md §11.1): the owner's logo on its own (its
 * text alternative is the server's name), or TruckBed's mark with the server's name beside it.
 */
export function ServerBrand() {
  const brand = useBrand();
  if (brand?.logoUrl) return <ServerMark brand={brand} alt={brand.name} className={s.brandMark} />;
  return (
    <p className={s.brand}>
      <ServerMark brand={brand} className={s.brandMark} />
      <span className={s.brandName}>{brand?.name}</span>
    </p>
  );
}
