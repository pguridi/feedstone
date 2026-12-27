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
