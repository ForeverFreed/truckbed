import { useEffect } from "react";
import { useSystemInfo } from "@/api/queries";
import { setSiteName } from "@/lib/pageTitle";

/**
 * The server's name and logo (`GET /system/info`; docs/decisions.md, Branding): the app shell,
 * the signed-out pages and the browser tab show them instead of TruckBed's. The last answer is
 * kept in localStorage, so the next visit shows them at once instead of swapping them in.
 */
export type Brand = { name: string; logoUrl: string | null };

const KEY = "truckbed.brand";

function remembered(): Brand | null {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (v && typeof v === "object" && "name" in v && typeof v.name === "string") {
      const logoUrl = "logoUrl" in v && typeof v.logoUrl === "string" ? v.logoUrl : null;
      return { name: v.name, logoUrl };
    }
  } catch {
    // Storage blocked or a value from elsewhere: nothing remembered.
  }
  return null;
}

const last = remembered();
setSiteName(last?.name ?? null);

/** The server's name and logo; `null` only before the first answer on a first visit. */
export function useBrand(): Brand | null {
  const info = useSystemInfo().data;
  return info ? { name: info.name, logoUrl: info.logoUrl ?? null } : last;
}

/** Keeps the browser tab's title and the remembered brand in step with the server's answer. */
export function useBrandSync() {
  const info = useSystemInfo().data;
  const name = info?.name;
  const logoUrl = info?.logoUrl ?? null;
  useEffect(() => {
    if (name === undefined) return;
    setSiteName(name);
    try {
      localStorage.setItem(KEY, JSON.stringify({ name, logoUrl }));
    } catch {
      // Storage full or blocked: the next visit asks again.
    }
  }, [name, logoUrl]);
}
