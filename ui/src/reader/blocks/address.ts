import type { Media } from "@/player/tracks";

/**
 * What people see of an address: its real domain, or the recipients of an email. Null when it is
 * not one we open. Letters outside ASCII come out encoded, so look-alikes cannot hide.
 */
export function visibleAddress(url: string): string | null {
  if (!URL.canParse(url)) return null;
  const { protocol, host, pathname, search } = new URL(url);
  if (protocol === "mailto:") return recipients(pathname, search) || protocol;
  return protocol === "https:" || protocol === "http:" ? host : null;
}

/**
 * Where Rust serves the image at a position of an article. The hash of its own address, FNV-1a as in
 * `crates/desktop/src/images.rs`, tells it apart from one that was at this position before. `version` is
 * that of the view, for a picture of an old version.
 */
export function imageAddress(articleId: string, position: number, url: string, version: string | null = null): string {
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(url)) hash = Math.imul(hash ^ byte, 0x01000193);
  const digits = (hash >>> 0).toString(16).padStart(8, "0");
  const text = [articleId, ...(version === null ? [] : [version])].map(encodeURIComponent).join("/");
  return `feedstone-image://localhost/${text}/${position}/${digits}`;
}

/** Where Rust serves a file for a player. `load` is a number from `nextMediaLoad`, for this source alone. */
export const mediaAddress = (load: number, { articleId, item, hash }: Media) =>
  `feedstone-media://localhost/${load}/${encodeURIComponent(articleId)}/${item}/${hash}`;

const SHOWN = 3;

/** Everyone who would get the email, also those in copy. After a few, how many more there are. */
function recipients(path: string, search: string): string {
  // In the address of an email a plus is a plus, not a space.
  const fields = `to=${path.replaceAll("&", "%26")}&${search.slice(1)}`.replaceAll("+", "%2B");
  const all = [...new URLSearchParams(fields)]
    .filter(([name]) => ["to", "cc", "bcc"].includes(name.toLowerCase()))
    .flatMap(([, value]) => value.split(","))
    .map((one) => one.trim())
    .filter(Boolean);
  const shown = all.slice(0, SHOWN).join(", ").replace(/[^ -~]/gu, encodeURIComponent);
  return all.length > SHOWN ? `${shown} +${all.length - SHOWN}` : shown;
}
