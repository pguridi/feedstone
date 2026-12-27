/** What the user typed as an address that can be asked for. People leave out `https://`. */
export function toLink(text: string): string {
  const link = text.trim();
  return !link || /^[a-z][a-z\d+.-]*:\/\//i.test(link) ? link : `https://${link}`;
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
