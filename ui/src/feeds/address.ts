/**
 * What the user typed as the address of a site, or null when it is none. People leave out
 * `https://`, and some sites write `feed:` in its place or before it.
 */
export function toLink(text: string): string | null {
  const address = text.trim().replace(/^feed:(\/\/)?/i, "");
  const hasScheme = /^[a-z][a-z\d+.-]*:\/\//i.test(address);
  // Without a scheme, an @ before the path is that of an email address.
  if (!hasScheme && /^[^/?#]*@/.test(address)) return null;
  const link = hasScheme ? address : `https://${address}`;
  return domainOf(link) === null ? null : link;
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
