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
  const fields = search.slice(1).split("&").map((field) => {
    const [name = "", ...value] = field.split("=");
    return { name: decode(name).toLowerCase(), value: value.join("=") };
  });
  const lists = [path, ...fields.filter(({ name }) => ["to", "cc", "bcc"].includes(name)).map(({ value }) => value)];
  const all = lists.flatMap((list) => decode(list).split(",")).map((one) => one.trim()).filter(Boolean);
  const shown = all.slice(0, SHOWN).join(", ").replace(/[^ -~]/gu, encodeURIComponent);
  return all.length > SHOWN ? `${shown} +${all.length - SHOWN}` : shown;
}

function decode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}
