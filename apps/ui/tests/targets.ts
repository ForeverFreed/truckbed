import type { Page } from "@playwright/test";

/** Interactive elements on screen smaller than 44×44 (DESIGN.md §6.1, §12.2). */
export const smallTargets = (page: Page) =>
  page.evaluate(() => {
    const MIN = 44 - 0.5;
    const SEL =
      "a[href], button, input:not([type=hidden]), select, textarea, [role=button], [role=checkbox], [role=switch], [role=radio], [role=slider], [role=tab], [role=combobox]";
    const out: string[] = [];
    for (const el of Array.from(document.querySelectorAll<HTMLElement>(SEL))) {
      if (el.closest("[aria-hidden=true]")) continue; // duplicates of a bigger target (card captions)
      const style = getComputedStyle(el);
      if (style.visibility === "hidden" || style.pointerEvents === "none") continue;
      if (el.tagName === "A" && el.closest("p")) continue; // links inside a sentence (WCAG 2.5.8 inline)
      let r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0 || r.bottom <= 0 || r.top >= innerHeight || r.right <= 0 || r.left >= innerWidth) continue;
      // A control with its own <label>: the label is part of the target.
      const label = el.id ? document.querySelector(`label[for="${CSS.escape(el.id)}"]`) : null;
      if (label) {
        const l = label.getBoundingClientRect();
        const left = Math.min(r.left, l.left), top = Math.min(r.top, l.top);
        r = new DOMRect(left, top, Math.max(r.right, l.right) - left, Math.max(r.bottom, l.bottom) - top);
      }
      if (r.width < MIN || r.height < MIN) {
        const name = el.getAttribute("aria-label") || el.textContent?.trim().slice(0, 30) || el.getAttribute("title") || "";
        out.push(`${el.tagName.toLowerCase()}${el.getAttribute("role") ? `[${el.getAttribute("role")}]` : ""} "${name}" ${Math.round(r.width)}×${Math.round(r.height)}`);
      }
    }
    return out;
  });
