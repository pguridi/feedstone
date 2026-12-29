import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { toast } from "sonner";
import { afterEach, beforeAll, expect, vi } from "vitest";
import type { Api, Card, FeedInfo, Home } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { type SampleArticle, sampleArticles, sampleFeed } from "../api/sample-articles";
import i18n from "../i18n";
import { Main } from "./Main";

const observers = new Set<FakeResizeObserver>();

class FakeResizeObserver implements ResizeObserver {
  readonly targets = new Set<Element>();
  readonly notify: ResizeObserverCallback;
  constructor(notify: ResizeObserverCallback) {
    this.notify = notify;
    observers.add(this);
  }
  observe(target: Element) {
    this.targets.add(target);
  }
  unobserve(target: Element) {
    this.targets.delete(target);
  }
  disconnect() {
    this.targets.clear();
  }
}

/** Changes the height of the window or of the rows, and tells everything that watches sizes. */
export async function resize({ window = 800, row = 50 }: { window?: number; row?: number }) {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(window);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(row);
  await act(async () => {
    for (const observer of observers) {
      observer.notify([...observer.targets].map((target) => ({ target }) as ResizeObserverEntry), observer);
    }
  });
}

const width = Object.assign(new EventTarget(), { isWide: true });

/** Whether the window has 1000 pixels, so that the sidebar has room for names. */
export const setWide = (isWide: boolean) =>
  act(() => {
    width.isWide = isWide;
    width.dispatchEvent(new Event("change"));
  });

/** Adds what jsdom lacks, and puts language and messages back after each test. */
export function setUpBrowser() {
  beforeAll(() => {
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    vi.stubGlobal("matchMedia", (query: string) => ({
      get matches() {
        return query === "(min-width: 1000px)" && width.isWide;
      },
      addEventListener: width.addEventListener.bind(width),
      removeEventListener: width.removeEventListener.bind(width),
    }));
    // A window of 800 pixels, with rows of 50.
    const sizes: Record<string, (this: HTMLElement) => number> = {
      clientHeight: () => 800,
      offsetHeight: () => 50,
      scrollHeight() {
        return parseInt((this.firstElementChild as HTMLElement | null)?.style.height ?? "") || 800;
      },
    };
    for (const [name, get] of Object.entries(sizes)) {
      Object.defineProperty(HTMLElement.prototype, name, { configurable: true, get });
    }
    Element.prototype.scrollIntoView = () => {};
    // For the select.
    Object.assign(Element.prototype, { hasPointerCapture: () => false, releasePointerCapture: () => {} });
    Element.prototype.scrollTo = function (this: Element, options?: ScrollToOptions | number) {
      if (typeof options !== "object") return;
      this.scrollTop = options.top ?? 0;
      this.dispatchEvent(new Event("scroll"));
    } as Element["scrollTo"];
  });
  afterEach(async () => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    observers.clear();
    width.isWide = true;
    act(() => void toast.dismiss());
    await act(() => i18n.changeLanguage("en"));
  });
}

export function showMain(changes: Partial<Api> = {}, layout = "one_list", base = createSampleApi()) {
  const api: Api = { ...base, ...changes };
  render(
    <ApiContext value={api}>
      <Main layout={layout} />
    </ApiContext>,
  );
  return { api, user: userEvent.setup() };
}

export const selectedRow = () => document.querySelector<HTMLElement>("li [aria-current=true]");

/** The buttons of the sidebar. */
export const goHome = () => screen.getByRole("button", { name: /^Home/ });
export const goFeeds = () => screen.getByRole("button", { name: "Feeds" });
export const goSaved = () => screen.getByRole("button", { name: "Saved" });
export const goSearch = () => screen.getByRole("button", { name: "Search" });

/** The keys that open the menu of commands. jsdom is not a Mac. */
export const openMenu = "{Control>}k{/Control}";

/** Whether the menu of commands offers each of these now. It is closed again after. */
export async function offered(user: UserEvent, ...names: (string | RegExp)[]) {
  await user.keyboard(openMenu);
  const all: boolean[] = [];
  for (const name of names) all.push((await screen.findByRole("option", { name })).getAttribute("aria-disabled") !== "true");
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  return all;
}

/** The open article, or null. */
export const opened = () => screen.queryByRole("article");

/** The open article with its toolbar. It scrolls and takes the focus. */
export const openReader = async () => (await screen.findByRole("article")).closest("section")!;

/** The title of the screen. */
export const title = () => within(screen.getByRole("main")).getByRole("heading", { level: 1 });

/** The sample data before any feed was added. */
export async function withoutFeeds(options?: Parameters<typeof createSampleApi>[1]) {
  const api = createSampleApi([], options);
  for (const { id } of await api.feeds()) await api.removeFeed(id);
  return api;
}

/** The part of the list that scrolls. */
export const scroller = () => screen.getAllByRole("region")[0]!.parentElement!.parentElement!;

/** Scrolls like the mouse does. */
export const scrollTo = (top: number) => act(async () => scroller().scrollTo({ top }));

/** Lets time go by while the timers are fake. */
export const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

/** Tells the app that its articles changed. */
export const announce = (api: Api) => act(() => api.refresh());

/** An answer that comes when the test says so. */
export function later<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((onDone, onFail) => {
    resolve = onDone;
    reject = onFail;
  });
  return { promise, resolve, reject };
}

/** Presses a key many times, faster than `user.keyboard`. */
export function press(key: string, times: number) {
  for (let i = 0; i < times; i++) fireEvent.keyDown(document.activeElement!, { key });
}

/** The rows of the list, without messages. */
export const rows = () => within(screen.getByRole("main")).queryAllByRole("listitem");

/** Waits for the list, and returns the cards in the order in which they are shown. */
export async function ready(api: Api): Promise<Card[]> {
  await screen.findAllByRole("listitem");
  const { priority, rest } = await api.home(null);
  return [...priority, ...rest];
}

export function manyArticles(count: number): SampleArticle[] {
  return Array.from({ length: count }, (_, i) => ({
    ...sampleArticles[0]!,
    id: `many-${i}`,
    title: `Article number ${i}`,
    date: new Date(Date.UTC(2026, 0, 1) - i * 60_000).toISOString(),
  }));
}

export function card(id: string, changes: Partial<Card> = {}): Card {
  return {
    id, title: `Title ${id}`, site: "A site", author: null, date: "2026-01-01T00:00:00Z", tags: [],
    read: false, saved: false, done: false, reason: null, feeds: ["f"], icon: null, thumbnail: null, ...changes,
  };
}

export function home(changes: Partial<Home> = {}): Home {
  return { priority: [], rest: [], next: null, canShowMore: false, ...changes };
}

export const manyCards = (count: number, prefix = "") =>
  Array.from({ length: count }, (_, i) => card(`${prefix}${i}`));

/** An API with `count` articles in everything else, in small pages, so that tests need few key presses. */
export function pagedHome(count: number, size: number): Api["home"] {
  const cards = manyCards(count);
  return async (cursor) => {
    const start = Number(cursor);
    const next = start + size < count ? `${start + size}` : null;
    return home({ rest: cards.slice(start, start + size), next });
  };
}

export const feed = (changes: Partial<FeedInfo> = {}): FeedInfo =>
  sampleFeed("f", "A feed", { site: null, important: true, ...changes });

/** The rows of the tree in the sidebar whose name starts like this. A feed can stand in several folders. */
export const treeRows = (name: string) =>
  within(screen.getByRole("navigation")).findAllByRole("treeitem", { name: (own) => own.startsWith(name) });

/** Goes on with Tab until this has the focus. */
export async function tabTo(user: UserEvent, target: () => HTMLElement) {
  for (let i = 0; i < 100 && document.activeElement !== target(); i++) await user.tab();
  expect(target()).toHaveFocus();
}
