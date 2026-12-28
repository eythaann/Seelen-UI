import type { StartMenuItem } from "@seelen-ui/lib/types";

function fileStem(p: string | null | undefined): string {
  if (!p) {
    return "";
  }
  const s = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return (s >= 0 ? p.slice(s + 1) : p).replace(/\.[^.]+$/, "").toLowerCase();
}

/**
 * Extra search terms for well-known system apps whose display name does not
 * contain their common abbreviations, so that users can find them by typing
 * those abbreviations.
 *
 * Currently maps "rdp" to Remote Desktop Connection, whose localized display
 * name and `mstsc` executable never contain the literal "rdp" substring.
 */
export function getAppSearchKeywords(item: StartMenuItem): string {
  const name = item.display_name.toLowerCase();
  const stems = [fileStem(item.target), fileStem(item.path)];

  if (/remote\s*desktop/.test(name) || stems.includes("mstsc")) {
    return "rdp";
  }

  return "";
}
