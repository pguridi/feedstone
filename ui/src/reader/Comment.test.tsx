import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Comment } from "@/api";
import { smallAddress } from "@/api/small";
import i18n from "@/i18n";
import { article, block, image, link, p, showReader, text } from "./testing";

let heightOfText = 0;
let resized: () => void;

beforeEach(() => {
  heightOfText = 0;
  vi.stubGlobal("ResizeObserver", class {
    constructor(notify: () => void) { resized = notify; }
    observe() {}
    disconnect() {}
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(() => heightOfText);
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(async () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  await i18n.changeLanguage("en");
});

const words = "I took that ferry as a child.";
const comment = (changes: Partial<Comment> = {}): Comment => ({
  feed: "Daring Fireball", host: "daringfireball.net", language: "en", blocks: [p(text(words))], icon: null, ...changes,
});
const box = () => screen.findByRole("region", { name: /Daring Fireball/ });

test("the words of the feed stand in a box of their own, before the page", async () => {
  showReader({ comment: comment(), blocks: [p(text("What happened."))] });
  const region = await box();
  expect(region).toHaveAccessibleName("From Daring Fireball The feed’s own text, from daringfireball.net");
  expect(region).toHaveTextContent(words);
  expect(region).not.toHaveTextContent("What happened.");
  const title = screen.getByRole("heading", { level: 1, name: "The title" });
  expect(region.compareDocumentPosition(title)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(region).not.toContainElement(title);
  // Who only listens hears where it ends.
  expect(region.lastElementChild).toHaveTextContent("End of the text from the feed");
});

test("an article without a comment has no box", async () => {
  showReader({ blocks: [p(text("What happened."))] });
  await screen.findByRole("article");
  expect(screen.queryByText(/From/)).toBeNull();
});

test.each([
  ["en", "From Daring Fireball", "The feed’s own text, from daringfireball.net", "The feed’s own text, from a private feed"],
  ["es", "De Daring Fireball", "Texto propio de la fuente, desde daringfireball.net", "Texto propio de la fuente, desde una fuente privada"],
  ["pt", "De Daring Fireball", "Texto da própria fonte, de daringfireball.net", "Texto da própria fonte, de uma fonte privada"],
])("in %s it says whose words they are", async (language, from, host, hidden) => {
  await i18n.changeLanguage(language);
  const { unmount } = showReader({ comment: comment({ language: "ar" }) });
  const label = within(await box()).getByRole("heading", { level: 2 });
  expect(label).toHaveTextContent(`${from} ${host}`);
  // The app speaks its own language, whatever that of the feed is.
  expect(label.closest("[lang]")).toHaveAttribute("lang", language);
  expect(screen.getByText(words).closest("[lang]")).toHaveAttribute("lang", "ar");
  unmount();
  showReader({ comment: comment({ host: null }) });
  expect(within(await box()).getByRole("heading", { level: 2 })).toHaveTextContent(`${from} ${hidden}`);
});

test("a hostile name is only text, and the host stands apart from it", async () => {
  const feed = "The New York Times</source><b>, from nytimes.com</b>{{host}}";
  showReader({ comment: comment({ feed, host: "evil.example" }) });
  expect((await screen.findByText(feed)).tagName).toBe("BDI");
  const host = screen.getByText("evil.example");
  expect(host.tagName).toBe("BDI");
  expect(host).not.toHaveClass("truncate");
  expect(document.querySelector("b")).toBeNull();
});

test("its headings come below the label, and those of the page stay as they are", async () => {
  const heading = (level: number, value: string) => block({ Heading: { level, text: [text(value)] } });
  showReader({ comment: comment({ blocks: [heading(1, "Mine"), heading(4, "Smaller")] }), blocks: [heading(3, "Theirs")] });
  await box();
  const level = (name: string) => screen.getByRole("heading", { name }).tagName;
  expect([level("Mine"), level("Smaller"), level("Theirs")]).toEqual(["H3", "H4", "H2"]);
});

test("its links and pictures use the numbers of the article", async () => {
  const [own, theirs] = ["https://blog.example/1", "https://news.example/1"];
  const openLink = vi.fn(async () => {});
  showReader({
    comment: comment({ blocks: [p(link(own, "More")), image("https://images.example/b.png", "A boat")] }),
    blocks: [p(link(theirs, "Theirs"))],
    links: [theirs, own], images: ["https://images.example/a.png", "https://images.example/b.png"],
  }, { openLink });
  const more = await screen.findByRole("link", { name: "More" });
  expect(more).toHaveAccessibleDescription("blog.example");
  expect(more).not.toHaveAttribute("href");
  await userEvent.click(more);
  expect(openLink).toHaveBeenCalledExactlyOnceWith("a1", 1, own, null);
  expect(screen.getByRole("img", { name: "A boat" })).toHaveAttribute("src", "feedstone-image://localhost/a1/1/3c954e1c");
});

test("a video in it does not offer the page of the other site", async () => {
  showReader({ comment: comment({ blocks: [block({ Audio: {} })] }) });
  expect(within(await box()).getByText("Audio")).toBeVisible();
  expect(within(await box()).queryByRole("button")).toBeNull();
});

test("a long comment is short until the user wants all of it", async () => {
  heightOfText = 3000;
  showReader({ comment: comment() });
  const more = within(await box()).getByRole("button", { name: "Show all" });
  expect(more).toHaveAttribute("aria-expanded", "false");
  const shown = document.getElementById(more.getAttribute("aria-controls")!)!;
  expect(shown).toHaveTextContent(words);
  expect(shown).toHaveClass("overflow-clip");
  await userEvent.click(more);
  expect(shown).not.toHaveClass("overflow-clip");
  const less = within(await box()).getByRole("button", { name: "Show less" });
  expect(less).toHaveFocus();
  expect(less).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(less);
  expect(shown).toHaveClass("overflow-clip");
  // Or the reader would be somewhere in the article.
  expect(Element.prototype.scrollIntoView).toHaveBeenCalledOnce();
});

test("a short comment has no button until a picture makes it long", async () => {
  heightOfText = 100;
  showReader({ comment: comment() });
  expect(within(await box()).queryByRole("button")).toBeNull();
  heightOfText = 3000;
  act(() => resized());
  expect(within(await box()).getByRole("button", { name: "Show all" })).toBeVisible();
});

test("a link that is cut away shows all when it gets the focus", async () => {
  heightOfText = 3000;
  const url = "https://blog.example/1";
  showReader({ comment: comment({ blocks: [p(link(url, "Seen")), p(link(url, "Hidden"))] }), links: [url] });
  await box();
  const at = (element: Element, bottom: number) =>
    vi.spyOn(element, "getBoundingClientRect").mockReturnValue({ bottom } as DOMRect);
  const more = screen.getByRole("button", { name: "Show all" });
  at(document.getElementById(more.getAttribute("aria-controls")!)!, 300);
  // In the part that fades out.
  const [seen, hidden] = [screen.getByRole("link", { name: "Seen" }), screen.getByRole("link", { name: "Hidden" })];
  at(seen, 50);
  at(hidden, 290);
  act(() => seen.focus());
  expect(more).toHaveAttribute("aria-expanded", "false");
  act(() => hidden.focus());
  expect(more).toHaveAttribute("aria-expanded", "true");
  expect(hidden).toHaveFocus();
});

test("a comment is cut to less in a small window", async () => {
  heightOfText = 300;
  showReader({ comment: comment() });
  expect(within(await box()).queryByRole("button")).toBeNull();
  vi.stubGlobal("innerHeight", 500);
  fireEvent(window, new Event("resize"));
  const more = within(await box()).getByRole("button", { name: "Show all" });
  expect(document.getElementById(more.getAttribute("aria-controls")!)).toHaveStyle({ maxHeight: "175px" });
});

test("a part that the user opens in a short comment is shown whole", async () => {
  heightOfText = 100;
  const details = block({ Collapsible: { summary: [text("More")], blocks: [p(text("The rest"))] } });
  showReader({ comment: comment({ blocks: [details] }) });
  await box();
  await userEvent.click(screen.getByText("More"));
  heightOfText = 3000;
  act(() => resized());
  expect(within(await box()).getByRole("button", { name: "Show less" })).toBeVisible();
});

/** Gives an element a place, which can change while it is on the screen. */
const place = (element: Element, now: () => { top: number; height: number }) =>
  vi.spyOn(element, "getBoundingClientRect").mockImplementation(() => {
    const { top, height } = now();
    return { top, height, bottom: top + height } as DOMRect;
  });

type Heights = [top: number, before: number, after: number];
test.each<[string, { box: Heights; picture: Heights; moved: number }]>([
  ["a cut box above does not grow, and nothing moves", { box: [-900, 386, 386], picture: [-700, 400, 1400], moved: 0 }],
  ["a box above that gets shorter", { box: [-900, 386, 172], picture: [-700, 400, 30], moved: -214 }],
  ["a hidden picture of a cut box above", { box: [-300, 200, 172], picture: [50, 400, 30], moved: -28 }],
  ["an open box that grows above what is read in it", { box: [-900, 1300, 2300], picture: [-700, 400, 1400], moved: 1000 }],
  ["a picture that is in sight", { box: [-100, 900, 1900], picture: [200, 400, 1400], moved: 0 }],
])("a picture that arrives keeps the place by the height of the box: %s", async (_, { box: [top, before, after], picture, moved }) => {
  const src = "https://images.example/a.png";
  showReader({ comment: comment({ blocks: [image(src, "A boat")] }), images: [src] });
  const region = await box();
  const img = screen.getByRole("img");
  Object.defineProperties(img, { naturalWidth: { value: 600 }, naturalHeight: { value: 1400 } });
  const frame = img.parentElement!;
  const hasArrived = () => frame.style.aspectRatio !== "";
  place(region, () => ({ top, height: hasArrived() ? after : before }));
  place(frame, () => ({ top: picture[0], height: hasArrived() ? picture[2] : picture[1] }));
  const scroller = region.closest<HTMLElement>("[tabindex]")!;
  scroller.scrollTop = 5000;
  fireEvent.load(img);
  expect(hasArrived()).toBe(true);
  expect(scroller.scrollTop).toBe(5000 + moved);
});

test("a box above that is cut later moves nothing", async () => {
  heightOfText = 100;
  showReader({ comment: comment() });
  const region = await box();
  const scroller = region.closest<HTMLElement>("[tabindex]")!;
  place(region, () => ({ top: -900, height: within(region).queryByRole("button") ? 386 : 200 }));
  scroller.scrollTop = 5000;
  heightOfText = 3000;
  act(() => resized());
  expect(scroller.scrollTop).toBe(5186);
});

test("another article starts with a short comment again", async () => {
  heightOfText = 3000;
  const { update } = showReader({}, { openArticle: async (id) => article({ id, title: id, comment: comment() }) });
  fireEvent.click(await screen.findByRole("button", { name: "Show all" }));
  update({ articleId: "a2" });
  await screen.findByRole("heading", { name: "a2" });
  expect(screen.getByRole("button", { name: "Show all" })).toBeVisible();
});

test("a damaged comment costs no more than itself", async () => {
  for (const damaged of [5, {}, { feed: 7, host: {}, blocks: "x" }, { feed: "Blog", host: null, blocks: [{ kind: 3 }] }]) {
    const { unmount } = showReader({ comment: damaged as unknown as Comment, blocks: [p(text("What happened."))] });
    expect(await screen.findByText("What happened.")).toBeVisible();
    expect(screen.queryByRole("heading", { level: 2 })).toBeNull();
    unmount();
  }
});

test("the box has the icon of its feed, not that of the page, and its name stays the same", async () => {
  const [ofFeed, ofPage] = ["a".repeat(64), "b".repeat(64)];
  showReader({ icon: ofPage, comment: comment({ icon: ofFeed }) });
  const region = await box();
  expect(region).toHaveAccessibleName("From Daring Fireball The feed’s own text, from daringfireball.net");
  const own = region.querySelector("img[data-icon]")!;
  expect(own).toHaveAttribute("src", smallAddress(ofFeed));
  expect(document.querySelector("header img[data-icon]")).toHaveAttribute("src", smallAddress(ofPage));
});
