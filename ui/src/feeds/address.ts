/** What the user typed to add: an address, the name of a podcast, or an address with a mistake. */
export type Typed = { is: "link"; link: string } | { is: "name"; name: string } | { is: "invalid" };

const SCHEME = /^[a-z][a-z\d+.-]*:\/\//i;
/** Without `https://`: a dot or colon before the first slash, one word with a slash, or this computer. */
const ADDRESS = /^[^/]*[.:]|^[^/\s]\S*\/\S*$|^localhost$/i;
const EMAIL = /^[^/?#]*@/;
/** What a text can have that is no address, but may be one with a mistake. */
const LIKE_ADDRESS = [
  // A scheme, an email address, or this computer.
  /^[a-z][a-z\d+.-]*:\S/i, /\S@\S/, /^localhost\b/i,
  // The start of a path, or a path with two parts.
  /(^|\s)\/\S/, /\/\//, /\S\/\S*\//,
  // `?name` or `name=value`.
  /\?\S/, /=/,
  // A domain with something of an address behind it, also after a space.
  /[\p{L}\p{N}]\.[\p{L}\p{N}].*[/?#:]/u, /\.[\p{L}\p{N}]+[/?#:]/u,
  // An IP address, or a word that looks like a key.
  /\d+\.\d+\.\d+\.\d+/, /(?=[\w-]*\d)[\w-]{20,}/,
];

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
  return typed === "" || LIKE_ADDRESS.some((pattern) => pattern.test(typed)) ? { is: "invalid" } : { is: "name", name: typed };
}

/** The real domain of a site, or null when it is not a web address. */
export function domainOf(site: string | null): string | null {
  if (site === null) return null;
  try {
    const { protocol, hostname } = new URL(site);
    // Chromium takes a space in a host, which no domain has. Then a name would be an address.
    return /^https?:$/.test(protocol) && !/[\s%]/.test(hostname) ? hostname : null;
  } catch {
    return null;
  }
}
