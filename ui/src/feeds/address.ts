/**
 * What the user typed as the address of a site, or null when it is none. People leave out
 * `https://`, and some sites write `feed:` in its place or before it.
 */
export function toLink(text: string): string | null {
  const address = text.trim().replace(/^feed:(\/\/)?/i, "");
  const hasScheme = /^[a-z][a-z\d+.-]*:\/\//i.test(address);
  // Without a scheme, an @ before the path is that of an email address, and words are a name.
  if (!hasScheme && (/^\/|^[^/?#]*@/.test(address) || !/^[^/]*[.:]|^\S+\/\S*$|^localhost$/i.test(address))) return null;
  const link = hasScheme ? address : `https://${address}`;
  return domainOf(link) === null ? null : link;
}

/**
 * What the user typed as the name of a podcast, or null when it rather is an address with a
 * mistake. That can hold a secret, and names are sent to a directory.
 */
export function toName(text: string): string | null {
  const name = text.trim();
  const isLikeAddress = /^[a-z][a-z\d+.-]*:\S|\S@\S|^\/|\w\.\w+[/?:]/i.test(name);
  return name === "" || isLikeAddress || toLink(name) !== null ? null : name;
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
