import { type CSSProperties, createContext } from "react";

export type Surface = { className?: string; style?: CSSProperties };

/**
 * The colours of what is around, when they are not those of the app. A menu or a popover stands at the end
 * of the page and inherits none, so its content takes them from here: it looks like the place that it
 * opens from.
 */
export const SurfaceContext = createContext<Surface>({});
