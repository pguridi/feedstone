import { defaultFilter } from "cmdk";

/** Without accents. */
export const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "");

/** How well a name fits what was typed. Accents do not matter: "inicio" finds "Início". */
export const matchName = (name: string, search: string) => defaultFilter(plain(name), plain(search));
