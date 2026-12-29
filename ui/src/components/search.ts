import { defaultFilter } from "cmdk";

/** Without accents. */
export const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "");

/** Without accents and capital letters, to compare names. */
export const folded = (text: string) => plain(text).toLowerCase();

/** How well a name fits what was typed. Accents do not matter: "inicio" finds "Início". */
export const matchName = (name: string, search: string) => defaultFilter(plain(name), plain(search));
