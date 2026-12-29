/** The first letter or digit of a name, or null when it has none. */
export function letterOf(name: string): string | null {
  const letter = /[\p{L}\p{N}]/u.exec(name.normalize("NFC"))?.[0];
  if (!letter) return null;
  const capital = letter.toUpperCase();
  // "ß" would become two.
  return [...capital].length === 1 ? capital : letter;
}

/** A hue for a name, in degrees. The same name always has the same one. */
export function hueOf(name: string): number {
  let hash = 0x811c9dc5;
  for (const letter of name.normalize("NFC")) hash = Math.imul(hash ^ letter.codePointAt(0)!, 0x01000193);
  return (hash >>> 0) % 360;
}
