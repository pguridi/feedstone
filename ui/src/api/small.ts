import { isTauri } from "@tauri-apps/api/core";
import { drawSample } from "./sample-pictures";

/** Where the small copy of an icon or a picture is. In a browser nobody has the files, so samples are drawn. */
export const smallAddress = (file: string): string =>
  isTauri() ? `feedstone-image://localhost/small/${encodeURIComponent(file)}` : drawSample(file);
