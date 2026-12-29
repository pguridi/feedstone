/** The first digits of the names say what to draw. */
const digits = { icon: "a", picture: "b" };

/** The name of a small copy, as Rust gives it. The samples have no files: `drawSample` draws them. */
export const sampleFile = (kind: keyof typeof digits, number: number) => number.toString(16).padStart(64, digits[kind]);

/** The name of an icon that ships with the app, which is short. */
export const sampleShipped = (number: number) => number.toString(16).padStart(8, digits.icon);

const svg = (width: number, height: number, view: string, drawing: string) =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="${view}">${drawing}</svg>`)}`;

const square = (drawing: string, size = 64) => svg(size, size, "0 0 16 16", drawing);
const wide = (drawing: string) => svg(216, 144, "0 0 72 48", drawing);

/** Icons that try to look bad: each takes a hue. All but the first and the last are transparent around their drawing. */
const icons: ((hue: number) => string)[] = [
  // Fills its square.
  (hue) => square(`<path fill="hsl(${hue} 60% 38%)" d="M0 0h16v16H0z"/><path stroke="#fff" stroke-width="1.7" stroke-linecap="round" d="M4 9v3M8 4v8M12 7v5"/>`),
  // Nearly black, for a light page.
  (hue) => square(`<g fill="none" stroke="hsl(${hue} 30% 9%)" stroke-width="1.3"><circle cx="8" cy="4" r="1.5"/><path d="M8 5.500V14M5 7.500h6M3 10c.5 2.500 2.500 4 5 4s4.500-1.500 5-4"/></g>`),
  // Much wider than high.
  (hue) => svg(64, 20, "0 0 64 20", `<g fill="hsl(${hue} 65% 40%)"><circle cx="10" cy="10" r="9"/><path d="M24 3h38v5H24zM24 12h26v5H24z"/></g>`),
  // Only 16 pixels.
  (hue) => square(`<path fill="hsl(${hue} 70% 36%)" d="M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM10 10h3v3h-3z"/>`, 16),
  (hue) => square(`<path fill="hsl(${hue} 45% 18%)" d="M0 0h16v16H0z"/><circle cx="8" cy="8" r="3.200" fill="#f0c659"/><ellipse cx="8" cy="8" rx="6.500" ry="2.200" fill="none" stroke="#fff" transform="rotate(-25 8 8)"/>`),
];

const pictures: ((hue: number) => string)[] = [
  (hue) => wide(`<path fill="hsl(${hue} 32% 82%)" d="M0 0h72v48H0z"/><circle cx="54" cy="13" r="6" fill="#fbe7b2"/><path fill="hsl(${hue} 28% 56%)" d="M0 26q9-4 18 0t18 0 18 0 18 0v22H0z"/><path fill="hsl(${hue} 36% 36%)" d="M0 34q9-4 18 0t18 0 18 0 18 0v14H0z"/>`),
  (hue) => wide(`<path fill="hsl(${hue} 50% 13%)" d="M0 0h72v48H0z"/><circle cx="26" cy="25" r="15" fill="#d8dbe2"/><g fill="#b4bac6"><circle cx="21" cy="20" r="3"/><circle cx="31" cy="29" r="4"/></g><path fill="#f0c659" d="M50 12l9-2-5 8z"/>`),
  // Nearly white, for a light page.
  (hue) => wide(`<path fill="#fff" d="M0 0h72v48H0z"/><g fill="none" stroke="hsl(${hue} 50% 45%)" stroke-width="2"><circle cx="24" cy="24" r="11"/><circle cx="48" cy="24" r="11"/></g>`),
  (hue) => wide(`<path fill="hsl(${hue} 45% 76%)" d="M0 0h72v48H0z"/><path fill="hsl(${hue} 40% 52%)" d="M0 24l14-10 12 9 17-15 29 17v23H0z"/><path fill="hsl(${hue} 40% 32%)" d="M0 36l20-8 16 7 18-9 18 8v14H0z"/>`),
];

const drawn = new Map<string, string>();

/** Draws the small copy with this name. The same name always gives the same picture. */
export function drawSample(file: string): string {
  const known = drawn.get(file);
  if (known) return known;
  const number = parseInt(file.slice(-6), 16) || 0;
  const drawings = file.startsWith(digits.icon) ? icons : pictures;
  // No two numbers near each other have hues that are.
  const address = drawings[number % drawings.length]!((number * 137) % 360);
  drawn.set(file, address);
  return address;
}
