import { ChevronLeft } from "lucide-react";
import { Link } from "react-router";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { Icon } from "./Icon";
import { Delayed, SkeletonText } from "./Skeleton";
import s from "./Subpage.module.css";

/**
 * A page below a page in a settings area (a plugin, a custom theme, one user's statistics,
 * DESIGN.md §11.2): the way back to the list above the page header, from `md` up. Phones have
 * it in the top bar instead (§5.1).
 */
export function SubpageBack({ to, label }: { to: string; label: string }) {
  const phone = !useMediaQuery("(min-width: 900px)");
  if (phone) return null;
  return (
    <Link to={to} className={s.back}>
      <Icon icon={ChevronLeft} size="sm" className={s.backIcon} />
      {label}
    </Link>
  );
}

/** A subpage while it loads, in the page's gutter. */
export function SubpageSkeleton() {
  return (
    <Delayed>
      <div className={s.loading}>
        <SkeletonText lines={6} />
      </div>
    </Delayed>
  );
}
