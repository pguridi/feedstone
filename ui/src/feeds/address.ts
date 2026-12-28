/** What the user typed to add: an address, the name of a podcast, or an address with a mistake. */
export type Typed = { is: "link"; link: string } | { is: "name"; name: string } | { is: "invalid" };

const SCHEME = /^[a-z][a-z\d+.-]*:\/\//i;
/** Without `https://`: a dot or colon before the first slash, one word with a slash, or this computer. */
const ADDRESS = /^[^/]*[.:]|^[^/\s]\S*\/\S*$|^localhost$/i;
const EMAIL = /^[^/?#]*@/;
/** A scheme, an email address, a path or a domain with a path, somewhere in a text that is no address. */
const LIKE_ADDRESS = /^[a-z][a-z\d+.-]*:\S|\S@\S|^\/|\w\.\w+[/?:]/i;

/**
 * People leave out `https://`, and some sites write `feed:` in its place or before it. A name is
 * sent to a directory, so what may be an address with a mistake never is one: it can hold a secret.
 */
export function readTyped(text: string): Typed {
  const typed = text.trim();
  const address = typed.replace(/^feed:(\/\/)?/i, "");
  const link = SCHEME.test(address)
    ? address
    : ADDRESS.test(address) && !address.startsWith("/") && !EMAIL.test(address)
      ? `https://${address}`
      : null;
  if (link !== null && domainOf(link) !== null) return { is: "link", link };
  return typed === "" || LIKE_ADDRESS.test(typed) ? { is: "invalid" } : { is: "name", name: typed };
}

/** The real domain of a site, or null when it is not a web address. */
export function domainOf(site: string | null): string | null {
  if (site === null) return null;
  try {
    const { protocol, hostname } = new URL(site);
    return /^https?:$/.test(protocol) ? hostname : null;
  } catch {
    return null;
  }
}
