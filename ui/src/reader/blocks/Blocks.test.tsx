import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import type { Block, Inline } from "@/api";
import { block, link, p, showReader, text } from "../testing";

/** The article, once it is there. */
async function show(blocks: Block[], more: Parameters<typeof showReader>[0] = {}, api = {}) {
  showReader({ blocks, ...more }, api);
  return screen.findByRole("article");
}

test("each inline kind is the right element", async () => {
  const article = await show([
    p(
      { Strong: [text("strong")] }, { Emphasis: [text("emphasis")] }, { Code: "code" }, "LineBreak",
      { Sub: [text("sub")] }, { Sup: [text("sup")] },
    ),
  ]);
  for (const [tag, content] of [["strong", "strong"], ["em", "emphasis"], ["code", "code"], ["sub", "sub"], ["sup", "sup"]]) {
    expect(article.querySelector(`p > ${tag}`)).toHaveTextContent(content!);
  }
  expect(article.querySelector("p > br")).toBeInTheDocument();
});

test("each text block is the right element", async () => {
  const article = await show([
    p(text("para")),
    block({ Heading: { level: 1, text: [text("head")] } }),
    block({ List: { ordered: false, items: [[p(text("dot"))]] } }),
    block({ List: { ordered: true, items: [[p(text("one"))], [p(text("two"))]] } }),
    block({ Quote: { blocks: [p(text("quote"))] } }),
    block("Divider"),
    block({ Collapsible: { summary: [text("more")], blocks: [p(text("hidden"))] } }),
  ]);
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("The title");
  expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("head");
  expect(article.querySelector("ul > li")).toHaveTextContent("dot");
  expect(article.querySelectorAll("ol > li")).toHaveLength(2);
  expect(article.querySelector("blockquote")).toHaveTextContent("quote");
  expect(article.querySelector("hr")).toBeInTheDocument();
  expect(article.querySelector("details > summary")).toHaveTextContent("more");
  expect(article.querySelector("details")).toHaveTextContent("hidden");
});

test("code keeps its line breaks, reads left to right and can be scrolled with the keyboard", async () => {
  const code = "if a:\n    b()\n\n\treturn";
  await show([block({ Code: { language: "python", text: code } })]);
  const pre = screen.getByRole("group", { name: "Code" });
  expect(pre.tagName).toBe("PRE");
  expect(pre.textContent).toBe(code);
  expect(pre).toHaveAttribute("dir", "ltr");
  expect(pre).toHaveAttribute("tabindex", "0");
  expect(pre).toHaveClass("overflow-x-auto");
});

test("tables have headers and scroll by themselves", async () => {
  const cell = (value: string, header = false) => ({ header, text: [text(value)] });
  await show([
    block({ Table: { rows: [[cell("Step", true), cell("Time", true)], [cell("Copy", true), cell("19 h")]] } }),
  ]);
  const group = screen.getByRole("group", { name: "Table" });
  expect(group).toHaveAttribute("tabindex", "0");
  expect(group).toHaveClass("overflow-x-auto");
  expect(within(group).getByRole("columnheader", { name: "Time" })).toBeVisible();
  expect(within(group).getByRole("rowheader", { name: "Copy" })).toBeVisible();
  expect(within(group).getByRole("cell", { name: "19 h" })).toBeVisible();
  // Browsers centre headers, and "left" would be wrong in Arabic.
  for (const cell of group.querySelectorAll("th, td")) expect(cell).toHaveClass("text-start");
});

test("an image is loaded by its number, only when near the screen", async () => {
  const src = "https://images.example/b.png";
  const article = await show(
    [block({ Image: { src, alt: "A cat", caption: [text("My cat")] } })],
    { id: "a/../1", images: ["https://images.example/a.png", src] },
  );
  const image = screen.getByRole("img", { name: "A cat" });
  expect(image).toHaveAttribute("src", "feedstone-image://localhost/a%2F..%2F1/1/3c954e1c");
  // Safari starts loading as soon as it sees the address.
  const names = image.getAttributeNames();
  expect(image).toHaveAttribute("loading", "lazy");
  expect(names.indexOf("loading")).toBeLessThan(names.indexOf("src"));
  expect(article.querySelector("figure > figcaption")).toHaveTextContent("My cat");
});

test("an image that is not listed is not requested, and its description is shown", async () => {
  const article = await show([
    block({ Image: { src: "https://tracker.example/x.png", alt: "A chart", caption: [text("Sales")] } }),
  ]);
  expect(article.querySelector("img")).toBeNull();
  expect(article).toHaveTextContent("A chart");
  expect(article).toHaveTextContent("Sales");
  expect(new XMLSerializer().serializeToString(document)).not.toContain("tracker.example");
});

test("an image that fails shows its description, or says that it is missing", async () => {
  const images = ["https://i.example/1", "https://i.example/2"];
  const article = await show(
    images.map((src, i) => block({ Image: { src, alt: i ? "" : "A chart", caption: [] } })),
    { images },
  );
  article.querySelectorAll("img").forEach((image) => fireEvent.error(image));
  expect(article.querySelector("img")).toBeNull();
  expect(screen.getByText("A chart")).toBeVisible();
  expect(screen.getByText("Image not available")).toBeVisible();
});

test("a link opens by its number and has no address of its own", async () => {
  const openLink = vi.fn(async () => {});
  const links = ["https://one.example/", "https://two.example/"];
  await show([p(link(links[1]!, "second"))], { links }, { openLink });
  const element = screen.getByRole("link", { name: "second" });
  expect(element).not.toHaveAttribute("href");
  await userEvent.click(element);
  expect(openLink).toHaveBeenLastCalledWith("a1", 1, links[1]);
  element.focus();
  await userEvent.keyboard("{Enter}");
  expect(openLink).toHaveBeenCalledTimes(2);
  // Marked as used, so that the keys of the app leave it alone.
  expect(fireEvent.keyDown(element, { key: "Enter" })).toBe(false);
  expect(fireEvent.keyDown(element, { key: "j" })).toBe(true);
});

test("a link that is not listed, or with another scheme, is plain text", async () => {
  const bad = "javascript:alert(1)";
  const article = await show([p(link("https://other.example/", "one"), link(bad, "two"))], { links: [bad] });
  expect(screen.queryByRole("link")).toBeNull();
  expect(article).toHaveTextContent("onetwo");
});

test("a link inside a link is plain text", async () => {
  const url = "https://one.example/";
  await show([p({ Link: { url, text: [text("outer "), link(url, "inner")] } })], { links: [url] });
  expect(screen.getAllByRole("link")).toHaveLength(1);
});

test("the real domain of a link shows on hover and on focus", async () => {
  const url = "https://bank.example@evil.example/login";
  await show([p(link(url, "https://bank.example"))], { links: [url] });
  const element = screen.getByRole("link");
  expect(element).toHaveAttribute("aria-description", "evil.example");
  expect(screen.queryByText("evil.example")).toBeNull();
  await userEvent.hover(element);
  expect(screen.getByText("evil.example")).toBeVisible();
  await userEvent.unhover(element);
  expect(screen.queryByText("evil.example")).toBeNull();
  fireEvent.focus(element);
  expect(screen.getByText("evil.example")).toBeVisible();
  fireEvent.blur(element);
  expect(screen.queryByText("evil.example")).toBeNull();
});

test("a link that cannot be opened says so", async () => {
  const url = "https://one.example/";
  await show([p(link(url, "go"))], { links: [url] }, { openLink: () => Promise.reject("refused") });
  await userEvent.click(screen.getByRole("link"));
  expect(await screen.findByRole("alert")).toHaveTextContent("The link could not be opened");
  await userEvent.unhover(screen.getByRole("link"));
  expect(screen.getByRole("alert")).toBeVisible();
});

test("while a failure is shown, the real domain of the next link shows too", async () => {
  const links = ["https://one.example/", "https://evil.example/"];
  const openLink = async (_id: string, number: number) => {
    if (number === 0) throw "refused";
  };
  await show([p(link(links[0]!, "first"), link(links[1]!, "https://good.example"))], { links }, { openLink });
  await userEvent.click(screen.getByRole("link", { name: "first" }));
  expect(await screen.findByRole("alert")).toBeVisible();
  const second = screen.getByRole("link", { name: "https://good.example" });
  fireEvent.mouseMove(second, { movementX: 1 });
  expect(screen.getByText("evil.example")).toBeVisible();
  expect(screen.getByRole("alert")).toBeVisible();
  // A link that opens takes the message away.
  await userEvent.click(second);
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByText("evil.example")).toBeVisible();
});

test("the domain of the focused link comes back when the mouse leaves another one", async () => {
  const links = ["https://one.example/", "https://two.example/"];
  await show([p(link(links[0]!, "first"), link(links[1]!, "second"))], { links });
  act(() => screen.getByRole("link", { name: "first" }).focus());
  fireEvent.mouseMove(screen.getByRole("link", { name: "second" }), { movementX: 1 });
  expect(screen.getByText("two.example")).toBeVisible();
  fireEvent.mouseLeave(screen.getByRole("link", { name: "second" }));
  expect(screen.getByText("one.example")).toBeVisible();
});

test("the latest of mouse and keyboard decides whose domain shows", async () => {
  const links = ["https://good.example/", "https://evil.example/"];
  await show([p(link(links[0]!, "first"), link(links[1]!, "second"))], { links });
  const [first, second] = screen.getAllByRole("link") as [HTMLElement, HTMLElement];
  await userEvent.hover(first);
  act(() => second.focus());
  expect(screen.getByText("evil.example")).toBeVisible();
  expect(screen.queryByText("good.example")).toBeNull();
  // Scrolling to the focused link moves another one under the resting mouse.
  fireEvent.mouseMove(first, { movementX: 0 });
  expect(screen.getByText("evil.example")).toBeVisible();
  // The mouse moves again, over the same link.
  fireEvent.mouseMove(first, { movementX: 1 });
  expect(screen.getByText("good.example")).toBeVisible();
  expect(screen.queryByText("evil.example")).toBeNull();
  // The keyboard goes on to something without an address.
  act(() => second.blur());
  expect(screen.queryByText(/\.example$/)).toBeNull();
});

test("Enter on a link whose address is not the one shown first shows it", async () => {
  const openLink = vi.fn(async () => {});
  const links = ["https://one.example/", "https://two.example/"];
  await show([p(link(links[0]!, "first"), link(links[1]!, "second"))], { links }, { openLink });
  const [first, second] = screen.getAllByRole("link") as [HTMLElement, HTMLElement];
  act(() => first.focus());
  fireEvent.mouseMove(second, { movementX: 1 });
  expect(screen.getByText("two.example")).toBeVisible();
  fireEvent.keyDown(first, { key: "Enter" });
  expect(screen.getByText("one.example")).toBeVisible();
  // A key that is held down is still the same press.
  expect(fireEvent.keyDown(first, { key: "Enter", repeat: true })).toBe(false);
  expect(openLink).not.toHaveBeenCalled();
  fireEvent.keyDown(first, { key: "Enter" });
  expect(openLink).toHaveBeenCalledExactlyOnceWith("a1", 0, links[0]);
});

test("a link without visible text is not a stop for the keyboard", async () => {
  const url = "https://one.example/";
  await show([
    p(link(url, ""), link(url, " \u200b\u2060"), { Link: { url, text: [{ Strong: [] }, "LineBreak"] } }, link(url, "seen")),
  ], { links: [url] });
  expect(screen.getAllByRole("link")).toHaveLength(1);
});

/** One image that has not loaded yet, and what loads it with a size. */
async function showImage() {
  const src = "https://i.example/1";
  const article = await show([block({ Image: { src, alt: "A cat", caption: [] } })], { images: [src] });
  const image = screen.getByRole("img", { name: "A cat" });
  const load = (width: number, height: number) => {
    Object.defineProperties(image, { naturalWidth: { value: width }, naturalHeight: { value: height } });
    fireEvent.load(image);
  };
  return { frame: image.parentElement!, scroller: article.closest("section")!, load };
}

test("before it loads an image has a frame of 3 by 2, and then its own shape", async () => {
  const { frame, load } = await showImage();
  expect(frame).toHaveClass("aspect-3/2");
  load(400, 1000);
  expect(frame).not.toHaveClass("aspect-3/2");
  expect(frame.style.aspectRatio.replaceAll(" ", "")).toBe("400/1000");
  // Never wider than the image or the text, nor higher than the window.
  expect(frame.style.width).toMatch(/^min\(/);
  for (const limit of ["100%", "400px", "40vh"]) expect(frame.style.width).toContain(limit);
});

test.each([
  ["above the text being read", -500, 1300],
  ["cut by the top edge", -100, 1300],
  ["below the top edge", 300, 900],
])("an image that loads %s keeps the reader's place", async (_name, top, expected) => {
  const { frame, scroller, load } = await showImage();
  scroller.scrollTop = 900;
  // The frame grows from 400 to 800 pixels.
  frame.getBoundingClientRect = () => new DOMRect(0, top, 600, frame.className.includes("aspect-3/2") ? 400 : 800);
  load(600, 800);
  expect(scroller.scrollTop).toBe(expected);
});

test("at the end of an article the text stays when an image above it becomes smaller", async () => {
  const { frame, scroller, load } = await showImage();
  const height = () => (frame.className.includes("aspect-3/2") ? 500 : 100);
  frame.getBoundingClientRect = () => new DOMRect(0, -700, 600, height());
  // As in a browser: never beyond the end, which moves up with the text.
  let top = 0;
  Object.defineProperty(scroller, "scrollTop", {
    get: () => Math.min(top, 1500 + height()),
    set: (value: number) => { top = value; },
  });
  scroller.scrollTop = 2000;
  load(60, 40);
  expect(scroller.scrollTop).toBe(1600);
});

test("a link in the title of a collapsible section does not open or close it", async () => {
  const url = "https://one.example/";
  await show([block({ Collapsible: { summary: [link(url, "go")], blocks: [] } })], { links: [url] });
  // False when the browser's own action was prevented.
  expect(fireEvent.click(screen.getByRole("link"))).toBe(false);
});

test.each([
  ["YouTube video", block({ Video: { src: { YouTube: { id: "aaaaaaaaaaa" } } } })],
  ["Video", block({ Video: { src: { File: { src: "https://media.example/a.mp4" } } } })],
  ["Video", block({ Video: { src: { Link: { url: "https://video.example/a" } } } })],
  ["Audio", block({ Audio: { src: "https://media.example/a.mp3" } })],
])("%s shows a title and opens the original page", async (title, media) => {
  const openOriginal = vi.fn(async () => {});
  const article = await show([media], {}, { openOriginal });
  expect(screen.getByText(title)).toBeVisible();
  expect(article.querySelector("video, audio, iframe")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Open the original page" }));
  expect(openOriginal).toHaveBeenCalledWith("a1");
});

test("markup in the text is shown as characters", async () => {
  const markup = "<img src=x onerror=alert(1)>";
  const article = await show(
    [
      p(text(markup), { Code: markup }), block({ Code: { language: markup, text: markup } }),
      block({ Image: { src: "x", alt: markup, caption: [text(markup)] } }),
    ],
    { title: markup, authors: [markup], site: markup, tags: [markup] },
  );
  expect(article.querySelector("img")).toBeNull();
  expect(article.textContent!.split(markup)).toHaveLength(10);
});

test("100 levels of blocks and of inline text are shown", async () => {
  let blocks = [p(text("deep block"))];
  let inline: Inline[] = [text("deep text")];
  for (let i = 0; i < 100; i++) {
    blocks = [i % 2 ? block({ Quote: { blocks } }) : block({ List: { ordered: false, items: [blocks] } })];
    inline = [i % 2 ? { Sup: inline } : { Strong: inline }];
  }
  await show([...blocks, p(...inline)]);
  expect(screen.getByText("deep block")).toBeVisible();
  expect(screen.getByText("deep text")).toBeVisible();
  // Markers without room beside the text would each take a line above it.
  expect(screen.getByText("deep block").closest("ul")).toHaveClass("list-none");
});

test("100 collapsible sections leave room for the text", async () => {
  let blocks = [p(text("deep block"))];
  for (let i = 0; i < 100; i++) blocks = [block({ Collapsible: { summary: [text("more")], blocks } })];
  const article = await show(blocks);
  const padded = [...article.querySelectorAll("details")].filter((details) => /\bpx-/.test(details.className));
  expect(padded).toHaveLength(6);
});

test("thousands of images and links wait until they are needed", async () => {
  const urls = Array.from({ length: 3000 }, (_, i) => `https://i.example/${i}`);
  const article = await show(
    urls.flatMap((url) => [block({ Image: { src: url, alt: "", caption: [] } }), p(link(url, "x"))]),
    { images: urls, links: urls },
  );
  await waitFor(() => expect(article.querySelectorAll('img[loading="lazy"]')).toHaveLength(3000));
  // Slow on a busy computer.
}, 30_000);
