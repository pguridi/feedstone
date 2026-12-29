const topOf = (element: Element) => element.getBoundingClientRect().top;

/** An element on the screen. With a text, it only counts afterwards if it still has that text. */
type Anchor = { element: Element; top: number; text?: string | null };

/** Blocks to try when the first one is gone: one of them will still be there. */
const FOLLOWING = 20;

/** What is at the top of the screen, the best to hold on to first. */
function anchorsBelow(edge: number, article: Element): Anchor[] {
  const path: Element[] = [];
  let element: Element | undefined = article;
  while ((element = [...element.children].find((child) => child.getBoundingClientRect().bottom > edge))) path.push(element);
  // The body or the header, and one of its blocks.
  const [part, block, ...inner] = path;
  if (!part) return [];
  const hold = (element: Element, text?: string | null): Anchor => ({ element, top: topOf(element), text });
  const withText = (element: Element) => hold(element, element.textContent);
  const blocks = [...part.children];
  const after = block ? blocks.indexOf(block) + 1 : blocks.length;
  return [
    ...inner.reverse().map(withText),
    // A block that goes on is still the one being read.
    ...(block ? [hold(block)] : []),
    ...blocks.slice(after, after + FOLLOWING).map(withText),
    hold(part),
  ];
}

/**
 * Remembers what is being read in `scroller`, where the toolbar ends at `edge`. The answer scrolls by as
 * much as that has moved since then.
 */
export function holdPlace(scroller: HTMLElement, edge: number): () => void {
  // The last one, because an open version stands after the hidden article.
  const article = [...scroller.querySelectorAll("article")].at(-1);
  // At the top people see the beginning, also a new one.
  const anchors = article && scroller.scrollTop > 0 ? anchorsBelow(edge, article) : [];
  return () => {
    const anchor = anchors.find(({ element, text }) => element.isConnected && (text === undefined || text === element.textContent));
    if (!anchor) return;
    const moved = topOf(anchor.element) - anchor.top;
    if (moved !== 0) scroller.scrollTop += moved;
  };
}

/**
 * Makes a change to the article in `scroller` without disturbing the reader: the text at `edge`,
 * where the toolbar ends, stays there, and the focus and the selected text stay too.
 */
export function keepReading(scroller: HTMLElement, edge: number, change: () => void) {
  const goBack = holdPlace(scroller, edge);
  const focused = scroller.contains(document.activeElement) && document.activeElement;
  const selection = document.getSelection();
  const selected = selection && !selection.isCollapsed && scroller.contains(selection.anchorNode) && {
    text: selection.toString(),
    ends: [selection.anchorNode!, selection.anchorOffset, selection.focusNode!, selection.focusOffset] as const,
  };

  change();

  goBack();
  if (focused && !focused.isConnected) scroller.focus({ preventScroll: true });
  if (selected && selection.toString() !== selected.text) restore(selection, selected);
}

/** Text that goes on is a change of its node, which takes the selection away. */
function restore(selection: Selection, { text, ends }: { text: string; ends: readonly [Node, number, Node, number] }) {
  const [anchor, from, focus, to] = ends;
  const lengthOf = (node: Node) => node.nodeValue?.length ?? node.childNodes.length;
  if (anchor.isConnected && focus.isConnected && from <= lengthOf(anchor) && to <= lengthOf(focus)) {
    selection.setBaseAndExtent(anchor, from, focus, to);
  }
  // Better nothing than other words.
  if (selection.toString() !== text) selection.removeAllRanges();
}
