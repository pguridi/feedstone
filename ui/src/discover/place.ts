/** The lists that are no topic of the taxonomy. */
export const FOR_YOU = "for_you";
export const ALL = "all";

/** How many feeds a list shows at first, and how many more each time. */
export const PAGE = 50;

export type View = {
  /** A topic, `FOR_YOU` or `ALL`. Null until the user chooses. */
  topic: string | null;
  search: string;
  count: number;
};

/**
 * What Discover showed last, for when it opens again. `Main` keeps it and never renders because of
 * it: the screen has its own state.
 */
export function makePlace() {
  let view: View = { topic: null, search: "", count: PAGE };
  let top = 0;
  return {
    view: () => view,
    keepView: (next: View) => void (view = next),
    top: () => top,
    keepTop: (next: number) => void (top = next),
  };
}

export type Place = ReturnType<typeof makePlace>;
