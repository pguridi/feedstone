/**
 * What people see of an address: its real domain, or the recipient of an email. Null when it is
 * not one we open. Letters outside ASCII come out encoded, so look-alikes cannot hide.
 */
export function visibleAddress(url: string): string | null {
  if (!URL.canParse(url)) return null;
  const { protocol, host, pathname } = new URL(url);
  if (protocol === "mailto:") return pathname;
  return protocol === "https:" || protocol === "http:" ? host : null;
}
