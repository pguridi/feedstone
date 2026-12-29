import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import userEvent from "@testing-library/user-event";
import type { Api, Card, CardPictures, Home } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { languages } from "../feeds/testing";
import {
  card, goHome, goSaved, goSearch, home, later, manyArticles, manyCards, openReader, pass, press, ready, rows, scroller, scrollTo, selectedRow, setUpBrowser, showMain,
} from "./testing";

setUpBrowser();

const file = (digit: string) => digit.repeat(64);
const thumbnail = (row: Element) => row.querySelector<HTMLImageElement>("img[data-thumbnail]");
const icon = (row: Element) => row.querySelector("[data-icon]");
const thumbnails = () => rows().filter(thumbnail);
/** What decides where things stand in a row: its columns and its height, without colours. */
const shape = (row: Element) => [row.querySelector("button")!.className, row.querySelector("button")!.style.minHeight];
const places = () => rows().map((row) => (row as HTMLElement).style.top);

/** What Rust has fetched beside the cards, and who listens for it. */
function fetching() {
  const now = new Map<string, CardPictures>();
  const told = new Set<() => void>();
  return {
    pictures: vi.fn(async (ids: string[]) => ids.flatMap((id) => now.get(id) ?? [])),
    listen: (callback: () => void) => {
      told.add(callback);
      return () => told.delete(callback);
    },
    fetched: (them: Pick<Card, "id" | "site" | "icon" | "thumbnail">[], shown: Partial<CardPictures>) => {
      for (const { id, site, icon, thumbnail } of them) now.set(id, { id, site, icon, thumbnail, ...shown });
    },
    tell: () => act(async () => told.forEach((tell) => tell())),
  };
}

/** Home with these cards. What stands beside them changes when `arrive` says so, as when Rust fetched it. */
function changing(cards: { priority?: Card[]; rest: Card[] }, layout = "one_list", changes: Partial<Api> = {}) {
  const { pictures, listen, fetched, tell } = fetching();
  const loadHome = vi.fn(async () => home({ priority: cards.priority ?? [], rest: cards.rest }));
  const { api, user } = showMain({ home: loadHome, pictures, onPicturesChanged: listen, ...changes }, layout);
  const arrive = (them: Card[], shown: Partial<CardPictures> = { icon: file("a"), thumbnail: file("b") }) => {
    fetched(them, shown);
    return tell();
  };
  return { api, user, arrive, pictures, loadHome };
}

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test("a picture that arrives moves nothing", async () => {
    const long = "A long title that needs all the room there is. ".repeat(7);
    const rest = Array.from({ length: 200 }, (_, i) => card(`${i}`, { title: `${long}${i}` }));
    const priority = [card("p", { title: long, reason: { code: "important_feed" } })];
    const { arrive, loadHome } = changing({ priority, rest }, layout);
    await screen.findAllByRole("listitem");
    await scrollTo(2000);
    const before = { top: scroller().scrollTop, places: places(), shapes: rows().map(shape), texts: rows().map((row) => row.textContent) };
    expect(thumbnails()).toEqual([]);
    await arrive([...priority, ...rest]);
    await waitFor(() => expect(thumbnails()).toHaveLength(rows().length));
    expect(scroller().scrollTop).toBe(before.top);
    expect(places()).toEqual(before.places);
    expect(rows().map(shape)).toEqual(before.shapes);
    await scrollTo(0);
    expect(thumbnail(rows()[0]!)).toBeInTheDocument();
    // Home would pick new articles for Priority.
    expect(loadHome).toHaveBeenCalledOnce();
  });

  test("a picture has its size before it is there, waits until it is near, and is decoration", async () => {
    changing({ rest: [card("a", { thumbnail: file("b") }), card("b")] }, layout);
    const [first, second] = await screen.findAllByRole("listitem");
    const shown = thumbnail(first!)!;
    for (const [name, value] of Object.entries({ width: "72", height: "48", loading: "lazy", decoding: "async", alt: "" })) {
      expect(shown).toHaveAttribute(name, value);
    }
    // In pixels, as its column. With larger text it would otherwise grow, and its row with it.
    expect(shown).toHaveClass("h-[48px]", "w-[72px]");
    expect(within(first!).queryByRole("img")).toBeNull();
    // No empty box.
    expect(thumbnail(second!)).toBeNull();
    expect(second!.querySelector("[data-icon]")).toBeInTheDocument();
  });

  test("every text of a row grows with the letters that the user chose", async () => {
    changing({ priority: [card("a", { reason: { code: "important_feed" } })], rest: [card("b", { tags: ["Boats"] })] }, layout);
    await screen.findAllByRole("listitem");
    const classes = rows().flatMap((row) => [...row.querySelectorAll("*")].map((one) => one.getAttribute("class") ?? ""));
    expect(classes.filter((name) => /text-\[[\d.]+px\]/.test(name))).toEqual([]);
  });

  test("a picture that fails goes, and its row stays as it is", async () => {
    changing({ rest: [card("a", { thumbnail: file("b") })] }, layout);
    const [row] = await screen.findAllByRole("listitem");
    const before = shape(row!);
    fireEvent.error(thumbnail(row!)!);
    expect(thumbnail(row!)).toBeNull();
    expect(shape(row!)).toEqual(before);
  });

  test("a missing file is asked for once, however often its row is drawn, and again after news of pictures", async () => {
    const rest = Array.from({ length: 200 }, (_, i) => card(`${i}`, { thumbnail: file("b"), icon: file("a") }));
    const { arrive } = changing({ rest }, layout);
    await screen.findAllByRole("listitem");
    const pictures = () => rows().flatMap((row) => [...row.querySelectorAll("img")]);
    act(() => pictures().forEach((one) => fireEvent.error(one)));
    expect(pictures()).toEqual([]);
    for (const top of [5000, 0]) {
      await scrollTo(top);
      expect(pictures()).toEqual([]);
      expect(rows().filter((row) => icon(row)?.hasAttribute("data-letter"))).toHaveLength(rows().length);
    }
    // It may be there now, with the same name.
    await arrive([]);
    expect(thumbnails()).toHaveLength(rows().length);
    expect(pictures()).toHaveLength(2 * rows().length);
  });

  test("the keys work as before", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("jj");
    expect(selectedRow()).toHaveTextContent(cards[2]!.title);
    await user.keyboard("k{Enter}");
    expect(within(await openReader()).getByRole("heading", { level: 1 })).toHaveTextContent(cards[1]!.title);
  });

  test("of 1,000 articles only those near the screen are drawn", async () => {
    showMain({}, layout, createSampleApi(manyArticles(1000)));
    await screen.findAllByRole("listitem");
    press("j", 60);
    expect(rows().length).toBeLessThan(40);
    expect(document.querySelectorAll("img[data-thumbnail]").length).toBeLessThan(40);
  });
});

test("a row is heard as its title, site, topic and time, each once", async () => {
  changing({ rest: [card("a", {
    title: "Sails", site: "Query Plan", tags: ["Boats"], saved: true, read: true, icon: null, thumbnail: file("b"), date: new Date(Date.now() - 3 * 3_600_000).toISOString(),
  })] }, "one_list");
  await screen.findAllByRole("listitem");
  const button = within(rows()[0]!).getByRole("button");
  const heard = [...button.querySelectorAll("*")].filter((one) => one.childElementCount === 0 && one.textContent && !one.closest("[aria-hidden]"));
  expect(heard.map((one) => one.textContent)).toEqual(["Sails", "Query Plan", "Boats", "Read", "Saved", "3h ago"]);
});

test("the picture of an article that was read is paler", async () => {
  changing({ rest: [card("a", { thumbnail: file("b"), read: true }), card("b", { thumbnail: file("c") })] }, "one_list");
  const [read, unread] = await screen.findAllByRole("listitem");
  expect(thumbnail(read!)).toHaveClass("opacity-72");
  expect(thumbnail(unread!)).not.toHaveClass("opacity-72");
});

test("a name from right to left has its icon at its start", async () => {
  changing({ rest: [card("a", { site: "دفتر البرمجة" })] }, "one_list");
  const [row] = await screen.findAllByRole("listitem");
  const line = icon(row!)!.closest("[dir]")!;
  expect(line).toHaveAttribute("dir", "auto");
  expect(line.querySelector("*:not(:has(*))")).toBe(icon(row!));
  // It is no text, so it cannot turn the line around.
  expect(icon(row!)).toHaveAttribute("data-letter", "د");
  expect(line).toHaveTextContent(/^دفتر/);
});

test("Home, Saved, a search and the list of a feed all have icons and pictures", async () => {
  const { api, user } = showMain();
  const [first] = await ready(api);
  await api.setSaved(first!.id, true);
  const check = async () => waitFor(() => {
    expect(thumbnails().length).toBeGreaterThan(0);
    expect(rows().filter(icon)).toHaveLength(rows().length);
  });
  await check();
  await user.click(goSaved());
  await waitFor(() => expect(rows()).toHaveLength(1));
  await check();
  await user.click(goSearch());
  await user.type(screen.getByRole("searchbox"), "rust");
  await check();
  await user.click(within(screen.getByRole("tree")).getAllByRole("treeitem", { name: /^Desk Software/ })[0]!);
  await screen.findByRole("heading", { level: 2, name: "Desk Software" });
  await check();
});

describe("news of pictures", () => {
  const [one, two] = [card("a"), card("b")];

  test("never puts the icon of a site beside the name of another", async () => {
    const { arrive } = changing({ rest: [one, two] });
    await screen.findAllByRole("listitem");
    await arrive([one], { site: "Another site", icon: file("a"), thumbnail: file("b") });
    await arrive([two]);
    expect(rows().map((row) => Boolean(thumbnail(row)))).toEqual([false, true]);
    expect(icon(rows()[0]!)?.localName).toBe("span");
  });

  test("that comes while a list is on its way is not lost", async () => {
    const answer = later<Home>();
    const { arrive, pictures } = changing({ rest: [] }, "one_list", { home: () => answer.promise });
    await arrive([one]);
    expect(pictures).not.toHaveBeenCalled();
    await act(async () => answer.resolve(home({ rest: [one] })));
    expect(thumbnails()).toHaveLength(1);
  });

  test("that comes while the next page is on its way is not lost, and the page takes none away", async () => {
    const answers = [later<Home>(), later<Home>()];
    let asked = 0;
    const { arrive } = changing({ rest: [] }, "one_list", {
      home: async (cursor) => (cursor ? answers[asked++]!.promise : home({ rest: [one], next: "2" })),
    });
    await screen.findAllByRole("listitem");
    await waitFor(() => expect(asked).toBe(1));
    await arrive([one, two]);
    expect(thumbnails()).toHaveLength(1);
    await act(async () => answers[0]!.resolve(home({ rest: [two] })));
    expect(rows()).toHaveLength(2);
    expect(thumbnails()).toHaveLength(2);
  });

  test("stays in the list when a page arrives that was asked for before", async () => {
    const page = later<Home>();
    const { id, site } = one;
    // Only the first question gets its answer. The one after the page would hide a loss.
    const pictures = vi.fn<Api["pictures"]>(() => new Promise(() => {}))
      .mockResolvedValueOnce([{ id, site, icon: file("a"), thumbnail: file("b") }]);
    const { arrive } = changing({ rest: [] }, "one_list", {
      home: async (cursor) => (cursor ? page.promise : home({ rest: [one], next: "2" })), pictures,
    });
    await screen.findAllByRole("listitem");
    await arrive([]);
    expect(thumbnails()).toHaveLength(1);
    await act(async () => page.resolve(home({ rest: [two] })));
    expect(rows()).toHaveLength(2);
    expect(pictures).toHaveBeenCalledTimes(2);
    expect(thumbnails()).toHaveLength(1);
  });

  test("shows the newest answer when they come in another order", async () => {
    const answers = [later<CardPictures[]>(), later<CardPictures[]>()];
    let asked = 0;
    const { arrive } = changing({ rest: [one] }, "one_list", { pictures: () => answers[asked++]!.promise });
    await screen.findAllByRole("listitem");
    await arrive([one]);
    await arrive([one]);
    const { id, site } = one;
    await act(async () => answers[1]!.resolve([{ id, site, icon: null, thumbnail: file("c") }]));
    await act(async () => answers[0]!.resolve([{ id, site, icon: null, thumbnail: null }]));
    expect(thumbnails()).toHaveLength(1);
  });

  test("that cannot be asked for leaves the list as it is", async () => {
    const { arrive } = changing({ rest: [{ ...one, thumbnail: file("b") }] }, "one_list", { pictures: () => Promise.reject("storage") });
    await screen.findAllByRole("listitem");
    await arrive([one]);
    expect(thumbnails()).toHaveLength(1);
  });

  test("brings the new icons of the sidebar", async () => {
    const base = createSampleApi();
    let feeds = (await base.feeds()).map((feed) => ({ ...feed, icon: null as string | null }));
    const { arrive } = changing({ rest: [one] }, "one_list", { feeds: async () => feeds });
    const inTree = () => screen.getByRole("tree").querySelectorAll("img[data-icon]").length;
    await within(await screen.findByRole("tree")).findAllByRole("treeitem");
    expect(inTree()).toBe(0);
    feeds = feeds.map((feed) => ({ ...feed, icon: file("a") }));
    await arrive([]);
    await waitFor(() => expect(inTree()).toBeGreaterThan(0));
  });
});

describe("cards in view", () => {
  /** A list whose cards get what `now` has, either with the answer or when `arrive` tells of it. */
  const looking = async (rest: Card[], changes: Partial<Api> = {}, layout = "one_list") => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { pictures, listen, fetched: put, tell } = fetching();
    const seen = vi.fn((ids: string[]) => pictures.getMockImplementation()!(ids));
    const { api, user } = showMain({
      home: async () => home({ rest }), pictures, picturesInView: seen, onInViewChanged: listen, ...changes,
    }, layout);
    await screen.findAllByRole("listitem");
    const fetched = (ids: string[]) => put(ids.map((id) => card(id)), { thumbnail: file("b") });
    const arrive = (ids: string[]) => {
      fetched(ids);
      return tell();
    };
    return { api, user, seen, pictures, fetched, arrive };
  };
  /** Long enough to count as looking. */
  const rest = () => pass(300);
  const last = (seen: { mock: { calls: string[][][] } }) => seen.mock.calls.at(-1)![0]!;

  test.each(["one_list", "three_panes"])("in %s are told once the user rests, without those outside", async (layout) => {
    const { seen } = await looking(manyCards(500), {}, layout);
    await rest();
    expect(seen).toHaveBeenCalledOnce();
    expect(last(seen)[0]).toBe("0");
    for (let top = 500; top <= 10_000; top += 500) {
      await scrollTo(top);
      await pass(50);
    }
    expect(seen).toHaveBeenCalledOnce();
    await rest();
    expect(seen).toHaveBeenCalledTimes(2);
    const ids = last(seen).map(Number);
    expect(ids.length).toBeGreaterThan(10);
    expect(ids.length).toBeLessThan(20);
    expect(ids).toEqual(ids.map((_, i) => ids[0]! + i));
    expect(rows().length).toBeGreaterThan(ids.length);
    await pass(5000);
    expect(seen).toHaveBeenCalledTimes(2);
  });

  test("that have a picture are not told, and nobody is asked for a full screen", async () => {
    const cards = manyCards(500);
    for (const one of cards.slice(0, 200)) one.thumbnail = file("b");
    const { seen } = await looking(cards);
    await rest();
    expect(seen).not.toHaveBeenCalled();
    await scrollTo(15_000);
    await rest();
    expect(last(seen).length).toBeGreaterThan(10);
    await scrollTo(0);
    await rest();
    expect(last(seen)).toEqual([]);
    expect(seen).toHaveBeenCalledTimes(2);
  });

  test("get what is there with the answer, and the rest with the news, and nothing moves", async () => {
    const { seen, pictures, fetched, arrive } = await looking(manyCards(500));
    await scrollTo(5000);
    const middle = rows().slice(12, 14).map((row) => /Title (\d+)/.exec(row.textContent!)![1]!);
    fetched(middle);
    await rest();
    expect(thumbnails()).toHaveLength(2);
    const before = { top: scroller().scrollTop, places: places(), shapes: rows().map(shape) };
    const ids = last(seen);
    await arrive(ids);
    expect(pictures).toHaveBeenCalledExactlyOnceWith(ids);
    expect(thumbnails()).toHaveLength(ids.length);
    expect({ top: scroller().scrollTop, places: places(), shapes: rows().map(shape) }).toEqual(before);
    await rest();
    expect(seen).toHaveBeenCalledOnce();
  });

  test("keep a picture when an older answer without it comes later", async () => {
    const slow = later<CardPictures[]>();
    const { arrive } = await looking([card("0")], { picturesInView: () => slow.promise });
    await rest();
    await arrive(["0"]);
    expect(thumbnails()).toHaveLength(1);
    await act(async () => slow.resolve([{ id: "0", site: "A site", icon: null, thumbnail: null }]));
    expect(thumbnails()).toHaveLength(1);
  });

  test("get their picture although a list that lacks it was on its way", async () => {
    const answers = [Promise.resolve(home({ rest: [card("0")] })), later<Home>()] as const;
    let asked = 0;
    const { api, arrive } = await looking([], {
      home: () => (asked++ ? answers[1].promise : answers[0]),
    });
    await rest();
    act(() => void api.refresh());
    await arrive(["0"]);
    await act(async () => answers[1].resolve(home({ rest: [card("0")] })));
    await waitFor(() => expect(thumbnails()).toHaveLength(1));
  });

  test("are forgotten when another screen comes, and told again after it", async () => {
    const { user, seen } = await looking(manyCards(500));
    await rest();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(last(seen)).toEqual([]);
    await user.click(goHome());
    await rest();
    expect(last(seen)[0]).toBe("0");
    expect(seen).toHaveBeenCalledTimes(3);
  });

  test("are told again when the network is back", async () => {
    const { seen } = await looking(manyCards(500));
    await rest();
    const before = last(seen);
    act(() => void window.dispatchEvent(new Event("online")));
    await rest();
    expect(seen).toHaveBeenCalledTimes(2);
    expect(last(seen)).toEqual(before);
  });

  test("that cannot be asked for leave the list as it is", async () => {
    await looking(manyCards(500), { picturesInView: () => Promise.reject("storage") });
    await rest();
    expect(rows().length).toBeGreaterThan(10);
  });

  test("are not told without pictures in lists", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const base = createSampleApi(manyArticles(100));
    const seen = vi.fn(base.picturesInView);
    const settings = { ...(await base.settings()), list_pictures: false };
    render(<ApiContext value={{ ...base, settings: async () => settings, picturesInView: seen }}><App /></ApiContext>);
    await screen.findAllByRole("listitem");
    await rest();
    expect(seen).not.toHaveBeenCalled();
  });

  test("are told in Saved, a search and the list of a feed too", async () => {
    vi.useRealTimers();
    const some = manyCards(3);
    const { user, seen } = await looking(some, {
      saved: async () => ({ items: some.slice(0, 1), next: null }),
      articlesIn: async () => ({ items: some.slice(1), next: null, moment: "m" }),
      search: async () => ({ items: some.slice(2), next: null, indexing: false }),
    });
    await user.click(goSaved());
    await rest();
    expect(last(seen)).toEqual(["0"]);
    await user.click(within(screen.getByRole("tree")).getAllByRole("treeitem", { name: /^Desk Software/ })[0]!);
    await rest();
    expect(last(seen)).toEqual(["1", "2"]);
    await user.click(goSearch());
    await user.type(screen.getByRole("searchbox"), "rust");
    await rest();
    await rest();
    expect(last(seen)).toEqual(["2"]);
  });
});

describe("the switch", () => {
  const show = async (changes: Partial<Api> = {}) => {
    const api: Api = { ...createSampleApi(undefined, { isSilent: true }), ...changes };
    render(<ApiContext value={api}><App /></ApiContext>);
    await screen.findAllByRole("listitem");
    return { api, user: userEvent.setup() };
  };
  const box = () => screen.getByRole("checkbox", { name: "Pictures in lists" });
  const settings = () => screen.getByRole("button", { name: "Settings" });

  test("hides the pictures at once, keeps the icons, and shows the pictures again without a restart", async () => {
    const { api, user } = await show();
    expect(thumbnails().length).toBeGreaterThan(0);
    await user.click(settings());
    expect(box()).toBeChecked();
    expect(box()).toHaveAccessibleDescription(/newest and the saved articles when it checks.*other articles.*sites can learn/i);
    await user.click(box());
    await user.click(goHome());
    await screen.findAllByRole("listitem");
    expect(thumbnails()).toEqual([]);
    expect(rows().filter((row) => icon(row)?.localName === "img").length).toBeGreaterThan(0);
    expect((await api.settings()).list_pictures).toBe(false);
    await user.click(settings());
    await user.click(box());
    await user.click(goHome());
    await waitFor(() => expect(thumbnails().length).toBeGreaterThan(0));
  });

  test("does not wait until it is stored", async () => {
    const { user } = await show({ saveSettings: vi.fn(() => new Promise<never>(() => {})) });
    await user.click(settings());
    await user.click(box());
    await user.click(goHome());
    await screen.findAllByRole("listitem");
    expect(thumbnails()).toEqual([]);
  });

  test.each(languages)("in %s it has its text", async (language, texts) => {
    const base = createSampleApi();
    const stored = { ...(await base.settings()), language };
    render(<ApiContext value={{ ...base, settings: async () => stored }}><App /></ApiContext>);
    await screen.findAllByRole("listitem");
    fireEvent.click(await screen.findByRole("button", { name: texts.home.views.settings }));
    const { title, text } = texts.settings.list_pictures;
    expect(screen.getByRole("checkbox", { name: title })).toHaveAccessibleDescription(text);
    await act(async () => {});
  });
});
