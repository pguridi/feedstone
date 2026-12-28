/** Without accents, so that "inicio" finds "Início". */
export const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "");
