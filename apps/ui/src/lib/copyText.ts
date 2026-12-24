import { toast } from "@/components/Toast";
import { i18n } from "@/i18n";

/**
 * Copies text and says so in a toast ("Copied"), or that it couldn't. The clipboard API exists
 * only on secure origins, and a home server is often opened over plain HTTP by its address on
 * the network: there the browser's older copy command does it.
 */
export async function copyText(text: string) {
  const copied = (await writeClipboard(text)) || runCopyCommand(text);
  toast(copied ? { title: i18n.t("common.copied") } : { title: i18n.t("common.copyFailed"), tone: "error" });
}

async function writeClipboard(text: string): Promise<boolean> {
  try {
    // Throws where there is no clipboard API, rejects where the browser doesn't allow it.
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/**
 * `execCommand("copy")` with this text as what is copied. The command needs something selected:
 * a hidden element, selected without taking focus (an open dialog would take it right back).
 * What the viewer had selected is selected again afterwards.
 */
function runCopyCommand(text: string): boolean {
  const selection = document.getSelection();
  if (!selection) return false;
  const before = Array.from({ length: selection.rangeCount }, (_, i) => selection.getRangeAt(i));
  const holder = document.createElement("span");
  holder.className = "visually-hidden";
  holder.style.userSelect = "text";
  holder.textContent = text;
  let taken = false;
  const onCopy = (e: ClipboardEvent) => {
    if (!e.clipboardData) return;
    e.preventDefault();
    // As it is: copied from the page, line breaks would follow the element's layout.
    e.clipboardData.setData("text/plain", text);
    taken = true;
  };
  document.body.append(holder);
  document.addEventListener("copy", onCopy);
  try {
    const range = document.createRange();
    range.selectNodeContents(holder);
    selection.removeAllRanges();
    selection.addRange(range);
    return document.execCommand("copy") && taken;
  } catch {
    return false;
  } finally {
    document.removeEventListener("copy", onCopy);
    holder.remove();
    selection.removeAllRanges();
    for (const range of before) selection.addRange(range);
  }
}
