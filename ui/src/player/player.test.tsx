import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, test, vi } from "vitest";
import type { Api, ArticleView, ErrorCode } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { type SampleArticle, sampleArticles } from "../api/sample-articles";
import { App } from "../App";
import { announce, later, opened, openMenu, openReader, press, selectedRow, setUpBrowser } from "../home/testing";
import en from "../locales/en.json";
import { fakeMedia } from "./testing";

setUpBrowser();

let media: ReturnType<typeof fakeMedia>;
/** The clock of the player, in milliseconds. */
let clock: number;
beforeEach(() => {
  media = fakeMedia();
  clock = 1_800_000_000_000;
  vi.spyOn(Date, "now").mockImplementation(() => clock);
});

const sample = (id: string, title: string, changes: Partial<SampleArticle>): SampleArticle => ({
  ...sampleArticles[0]!, id, title, feed: "desk", authors: [], discussion: undefined, blocks: [], ...changes,
});
const one = sample("one", "First episode", { episode: { seconds: 3723 } });
const two = sample("two", "Second episode", { episode: { seconds: 600 } });
const clip = sample("clip", "A clip", {
  blocks: [
    { id: 0, kind: { Audio: {} } },
    { id: 1, kind: { Quote: { blocks: [{ id: 2, kind: { Video: { src: { File: { src: "https://m.example/a.mp4" } } } } }] } } },
  ],
});
const plain = sample("plain", "No sound", {});

async function show(changes: Partial<Api> = {}, articles = [one, two, clip, plain]) {
  const base = createSampleApi(articles);
  const api: Api = { ...base, ...changes };
  for (const name of ["savePosition", "closeMedia", "nextMediaLoad", "setPlaying", "mediaProblem", "openOriginal"] as const) {
    vi.spyOn(api, name);
  }
  render(<ApiContext value={api}><App /></ApiContext>);
  await screen.findAllByRole("listitem");
  return { api, user: userEvent.setup() };
}

type User = ReturnType<typeof userEvent.setup>;
const bar = () => screen.getByRole("region", { name: "Player" });
const noBar = () => expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
const inBar = (name: string | RegExp) => within(bar()).getByRole("button", { name });
const inArticle = async (name: string | RegExp) => within(await screen.findByRole("article")).findByRole("button", { name });
const slider = () => within(bar()).getByRole("slider");
const saved = (api: Api) => vi.mocked(api.savePosition).mock.calls;

async function open(user: User, title: string) {
  if (opened()) await user.keyboard("{Escape}");
  await user.click(await screen.findByRole("button", { name: new RegExp(`^${title}`) }));
  await screen.findByRole("heading", { name: title });
}

/** Opens an article and plays its episode. */
async function listen(user: User, title = "First episode", length = 3600) {
  await open(user, title);
  const before = media.sources.length;
  await user.click(await inArticle(/^(Play|Continue)/));
  await waitFor(() => expect(media.sources).toHaveLength(before + 1));
  await media.arrives(length);
}

test("nothing plays or loads before the user presses Play", async () => {
  const { api, user } = await show();
  await open(user, "First episode");
  expect(await inArticle("Play 1 hr 2 min")).toBeVisible();
  await open(user, "A clip");
  expect(document.querySelector("audio, video, [autoplay]")).toBeNull();
  expect(api.nextMediaLoad).not.toHaveBeenCalled();
  expect(media.sources).toEqual([]);
  noBar();
});

test("an episode plays in the bar, and each source has a number of its own", async () => {
  const { user } = await show();
  await listen(user);
  expect(within(bar()).getByRole("button", { name: "First episode" })).toBeVisible();
  expect(inBar("Pause")).toBeVisible();
  await listen(user, "Second episode");
  expect(media.urls()).toEqual([
    "feedstone-media://localhost/1/one/episode/00000000",
    "feedstone-media://localhost/2/two/episode/00000000",
  ]);
  expect(new Set(media.sources.map(({ element }) => element)).size).toBe(1);
  expect(within(bar()).getByRole("button", { name: "Second episode" })).toBeVisible();
});

test("of two quick clicks the last one plays, also when the numbers arrive in the wrong order", async () => {
  const numbers = [later<number>(), later<number>()];
  let asked = 0;
  const { user } = await show({ nextMediaLoad: () => numbers[asked++]!.promise });
  await open(user, "First episode");
  await user.click(await inArticle(/^Play/));
  await open(user, "Second episode");
  await user.click(await inArticle(/^Play/));
  await act(async () => numbers[1]!.resolve(1));
  await act(async () => numbers[0]!.resolve(2));
  expect(media.urls()).toEqual(["feedstone-media://localhost/1/two/episode/00000000"]);
  expect(media.isPlaying()).toBe(true);
});

test("after the bar is closed, a number that comes late starts nothing", async () => {
  const number = later<number>();
  const { user } = await show({ nextMediaLoad: () => number.promise });
  await open(user, "First episode");
  await user.click(await inArticle(/^Play/));
  await user.click(inBar("Close the player"));
  await act(async () => number.resolve(1));
  expect(media.sources).toEqual([]);
  noBar();
});

test("pausing before the number is there keeps it quiet", async () => {
  const number = later<number>();
  const { user } = await show({ nextMediaLoad: () => number.promise });
  await open(user, "First episode");
  await user.click(await inArticle(/^Play/));
  await user.click(inBar("Pause"));
  await act(async () => number.resolve(1));
  expect(media.sources).toHaveLength(1);
  expect(media.isPlaying()).toBe(false);
  await user.click(inBar("Play"));
  expect(media.isPlaying()).toBe(true);
});

test("it goes on when the screen changes and when the article is loaded again", async () => {
  const { api, user } = await show();
  await listen(user);
  await announce(api);
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(opened()).toBeNull();
  await user.click(screen.getByRole("button", { name: "Saved" }));
  expect(media.isPlaying()).toBe(true);
  expect(media.sources).toHaveLength(1);
  expect(inBar("Pause")).toBeVisible();
});

describe("the title", () => {
  const reading = (title: string) => screen.findByRole("heading", { level: 1, name: title });

  test("opens the article from its list", async () => {
    const { user } = await show();
    await listen(user);
    await user.keyboard("{Escape}");
    await user.click(inBar("First episode"));
    await reading("First episode");
    expect(await openReader()).toHaveFocus();
  });

  test("opens it from a screen without a list, and closing goes to Home", async () => {
    const { user } = await show();
    await listen(user);
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(inBar("First episode"));
    await reading("First episode");
    expect(await openReader()).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    expect(selectedRow()).toHaveTextContent("First episode");
    expect(selectedRow()).toHaveTextContent("Read");
  });

  test("opens it over a search that did not find it, and closing goes back to the results", async () => {
    const { user } = await show();
    await listen(user);
    await user.keyboard("{Escape}/");
    await user.type(await screen.findByRole("searchbox"), "second");
    await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(1));
    await user.click(inBar("First episode"));
    await reading("First episode");
    await user.keyboard("{Escape}");
    expect(screen.getByRole("searchbox")).toHaveValue("second");
    expect(selectedRow()).toHaveTextContent("Second episode");
  });

  /** The episode leaves the list, and "A clip" is the current article. */
  async function leaves(user: User) {
    await listen(user);
    await user.keyboard("e");
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Second episode"));
    await user.keyboard("j");
    expect(selectedRow()).toHaveTextContent("A clip");
  }

  test.each([["j", "A clip"], ["k", "Second episode"]])("opens it after it left the list, and %s goes on from the place before", async (key, title) => {
    const { user } = await show();
    await leaves(user);
    await user.click(inBar("First episode"));
    await reading("First episode");
    await user.keyboard(key);
    await reading(title);
  });

  test("keeps the place in the list for when it is closed", async () => {
    const { user } = await show();
    await leaves(user);
    await user.click(inBar("First episode"));
    await reading("First episode");
    await user.keyboard("{Escape}");
    expect(selectedRow()).toHaveTextContent("A clip");
    expect(selectedRow()).toHaveFocus();
  });

  test("wins over an article that J was about to open", async () => {
    const { user } = await show();
    await leaves(user);
    await user.keyboard("{Enter}");
    await reading("A clip");
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    fireEvent.keyDown(document.activeElement!, { key: "j" });
    fireEvent.click(inBar("First episode"));
    await act(async () => void vi.runOnlyPendingTimers());
    vi.useRealTimers();
    await reading("First episode");
    expect(screen.queryByRole("heading", { level: 1, name: "No sound" })).toBeNull();
  });

  test("wins over an article that comes back to the list", async () => {
    const base = createSampleApi([one, two, clip, plain]);
    const undone = later<void>();
    const { api, user } = await show({
      ...base, setDone: async (id, done) => {
        if (!done) await undone.promise;
        return base.setDone(id, done);
      },
    });
    await leaves(user);
    await user.keyboard("e");
    await waitFor(() => expect(selectedRow()).toHaveTextContent("No sound"));
    await announce(api);
    await user.keyboard("z");
    await user.click(inBar("First episode"));
    await reading("First episode");
    await act(async () => undone.resolve());
    await reading("First episode");
    expect(await openReader()).toHaveFocus();
  });

  test("of an article that is gone says so, and the way back works", async () => {
    const base = createSampleApi([one, two, clip, plain]);
    let isGone = false;
    const { user } = await show({ openArticle: async (id, asked) => (isGone ? Promise.reject("not_found") : base.openArticle(id, asked)) });
    await leaves(user);
    isGone = true;
    await user.click(inBar("First episode"));
    expect(await screen.findByText(en.reader.error.missing)).toBeVisible();
    await user.keyboard("{Escape}");
    expect(selectedRow()).toHaveTextContent("A clip");
  });
});

describe("the position", () => {
  test("goes on at the stored second", async () => {
    const base = createSampleApi([one]);
    await base.savePosition("one", 754);
    const { api, user } = await show({ openArticle: base.openArticle });
    await open(user, "First episode");
    await user.click(await inArticle("Continue at 12:34"));
    await waitFor(() => expect(media.sources).toHaveLength(1));
    // Closing before the file is there must not lose the place.
    expect(media.newest().currentTime).toBe(0);
    await media.arrives();
    expect(media.newest().currentTime).toBe(754);
    await user.click(inBar("Close the player"));
    expect(saved(api).at(-1)).toEqual(["one", 754]);
  });

  test("is not lost when the bar closes before the file is there", async () => {
    const base = createSampleApi([one]);
    await base.savePosition("one", 754);
    const { api, user } = await show({ openArticle: base.openArticle });
    await open(user, "First episode");
    await user.click(await inArticle("Continue at 12:34"));
    await waitFor(() => expect(media.sources).toHaveLength(1));
    await user.click(inBar("Close the player"));
    expect(saved(api).filter(([, seconds]) => seconds !== 754)).toEqual([]);
    expect(await inArticle("Continue at 12:34")).toBeVisible();
  });

  test("after the end of a file that became shorter starts at the beginning", async () => {
    const base = createSampleApi([one]);
    await base.savePosition("one", 5000);
    const { user } = await show({ openArticle: base.openArticle });
    await listen(user, "First episode", 3600);
    expect(media.newest().currentTime).toBe(0);
  });

  test("is saved on pause, seek, close and when the page goes", async () => {
    const { api, user } = await show();
    await listen(user);
    await media.goesTo(100);
    expect(saved(api)).toEqual([]);
    await user.click(inBar("Pause"));
    await waitFor(() => expect(saved(api)).toEqual([["one", 100]]));
    await user.click(inBar("Forward 30 seconds"));
    expect(saved(api).at(-1)).toEqual(["one", 130]);
    await user.click(inBar("Back 15 seconds"));
    expect(saved(api).at(-1)).toEqual(["one", 115]);
    await media.goesTo(120);
    fireEvent(window, new Event("pagehide"));
    expect(saved(api).at(-1)).toEqual(["one", 120]);
    await media.goesTo(121);
    await user.click(inBar("Close the player"));
    expect(saved(api).at(-1)).toEqual(["one", 121]);
    noBar();
  });

  test("is saved at most every 10 seconds while it plays", async () => {
    const { api, user } = await show();
    await listen(user);
    for (let i = 1; i <= 100; i++) {
      clock += 250;
      await media.goesTo(i / 4);
    }
    expect(saved(api)).toEqual([["one", 10], ["one", 20]]);
  });

  test("is the beginning in the last 30 seconds, and after the end Play starts there", async () => {
    const { api, user } = await show();
    await listen(user);
    await media.goesTo(3570);
    await user.click(inBar("Pause"));
    await waitFor(() => expect(saved(api)).toEqual([["one", 3570]]));
    await user.click(inBar("Play"));
    await media.goesTo(3571);
    await user.click(inBar("Pause"));
    await waitFor(() => expect(saved(api).at(-1)).toEqual(["one", 0]));
    await media.ends();
    expect(saved(api).at(-1)).toEqual(["one", 0]);
    expect(inBar("Play")).toBeVisible();
    expect(await inArticle(/^Play/)).toBeVisible();
    await user.click(inBar("Play"));
    expect(media.newest().currentTime).toBe(0);
    expect(media.isPlaying()).toBe(true);
  });

  test("of the episode before is saved when another one starts", async () => {
    const { api, user } = await show();
    await listen(user);
    await media.goesTo(300);
    await listen(user, "Second episode");
    expect(saved(api)).toEqual([["one", 300]]);
    await open(user, "First episode");
    expect(await inArticle("Continue at 5:00")).toBeVisible();
  });

  test("is not kept for a sound in the text", async () => {
    const { api, user } = await show();
    await open(user, "A clip");
    await user.click((await screen.findAllByRole("button", { name: "Play" }))[0]!);
    await waitFor(() => expect(media.urls()).toEqual(["feedstone-media://localhost/1/clip/0/00000000"]));
    await media.arrives();
    await media.goesTo(40);
    await user.click(inBar("Forward 30 seconds"));
    await user.click(inBar("Close the player"));
    expect(api.savePosition).not.toHaveBeenCalled();
    expect(api.closeMedia).toHaveBeenLastCalledWith(1);
  });
});

describe("a video", () => {
  async function watch(user: User) {
    await open(user, "A clip");
    await user.click((await screen.findAllByRole("button", { name: "Play" })).at(-1)!);
    await waitFor(() => expect(media.newest().tagName).toBe("VIDEO"));
    await media.arrives(60);
    return media.newest();
  }

  test("takes the place of the podcast, which goes on at the same second with a new load", async () => {
    const { api, user } = await show();
    await listen(user);
    const audio = media.newest();
    await media.goesTo(200);
    const video = await watch(user);
    expect(media.isPlaying(audio)).toBe(false);
    expect(media.isPlaying(video)).toBe(true);
    expect(media.urls().at(-1)).toBe("feedstone-media://localhost/2/clip/1/00000001");
    await media.fails(audio);
    expect(within(bar()).queryByRole("alert")).toBeNull();
    expect(api.mediaProblem).not.toHaveBeenCalled();
    expect(within(bar()).getByText("3:20")).toBeVisible();

    await user.click(inBar("Play"));
    await waitFor(() => expect(media.urls().at(-1)).toBe("feedstone-media://localhost/3/one/episode/00000000"));
    await media.arrives(3600, audio);
    expect(audio.currentTime).toBe(200);
    expect(media.isPlaying(audio)).toBe(true);
    expect(media.isPlaying(video)).toBe(false);

    // Its own controls.
    await act(async () => void video.play());
    await waitFor(() => expect(media.urls().at(-1)).toBe("feedstone-media://localhost/4/clip/1/00000001"));
    expect(media.isPlaying(audio)).toBe(false);
  });

  test("ends with its article", async () => {
    const { api, user } = await show();
    const video = await watch(user);
    expect(video).toHaveAttribute("controls");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(api.closeMedia).toHaveBeenLastCalledWith(1));
    expect(media.isPlaying(video)).toBe(false);
    expect(api.savePosition).not.toHaveBeenCalled();
  });

  test("goes on when its article is loaded again", async () => {
    const { api, user } = await show();
    const video = await watch(user);
    await announce(api);
    expect(video).toBeInTheDocument();
    expect(media.sources).toHaveLength(1);
  });

  test("that fails says why, with a way on", async () => {
    const { user } = await show({ mediaProblem: async () => "not_media" });
    const video = await watch(user);
    await media.goesTo(12);
    await media.fails(video);
    const article = screen.getByRole("article");
    expect(await within(article).findByRole("alert")).toHaveTextContent(en.player.error.not_media);
    expect(within(article).getAllByRole("button", { name: "Open the original page" }).length).toBeGreaterThan(0);
    await user.click(within(article).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(media.sources).toHaveLength(2));
    await media.arrives(60, video);
    expect(video.currentTime).toBe(12);
    expect(within(article).queryByRole("alert")).toBeNull();
  });
});

describe("a failure", () => {
  const codes: [ErrorCode | null, string][] = [
    ["no_ranges", en.player.error.no_ranges], ["not_media", en.player.error.not_media],
    ["too_large", en.player.error.too_large], ["too_soon", en.player.error.too_soon],
    ["not_found", en.player.error.not_found], ["network", en.player.error.network],
    ["timeout", en.player.error.timeout], ["refused", en.player.error.refused],
    ["server", en.player.error.server], ["blocked_address", en.player.error.blocked_address],
    ["storage", en.player.error.storage], ["not_opml", en.player.error.unknown],
    ["unknown", en.player.error.unknown], [null, en.player.error.unknown],
  ];
  test.each(codes)("with %s has its text and a way on at the same second", async (code, text) => {
    const { api, user } = await show({ mediaProblem: async () => code });
    await listen(user);
    await media.goesTo(90);
    await media.fails();
    expect(await within(bar()).findByRole("alert")).toHaveTextContent(text);
    expect(api.mediaProblem).toHaveBeenCalledWith("one", "episode", "00000000");
    await user.click(inBar("Open the original page"));
    expect(api.openOriginal).toHaveBeenCalledWith("one");
    await user.click(inBar("Try again"));
    await waitFor(() => expect(media.urls().at(-1)).toBe("feedstone-media://localhost/2/one/episode/00000000"));
    await media.arrives();
    expect(media.newest().currentTime).toBe(90);
    expect(within(bar()).queryByRole("alert")).toBeNull();
    expect(media.isPlaying()).toBe(true);
  });

  test("because the file changed tries again once by itself", async () => {
    const { user } = await show({ mediaProblem: async () => "changed" });
    await listen(user);
    await media.goesTo(90);
    await media.fails();
    await waitFor(() => expect(media.sources).toHaveLength(2));
    await media.arrives();
    expect(media.newest().currentTime).toBe(90);
    expect(media.isPlaying()).toBe(true);
    await media.fails();
    expect(await within(bar()).findByRole("alert")).toHaveTextContent(en.player.error.changed);
    expect(media.sources).toHaveLength(2);
  });

  test("of the number has a text too", async () => {
    const { user } = await show({ nextMediaLoad: () => Promise.reject("unknown") });
    await open(user, "First episode");
    await user.click(await inArticle(/^Play/));
    expect(await within(bar()).findByRole("alert")).toHaveTextContent(en.player.error.unknown);
    expect(media.sources).toEqual([]);
  });

  test("offers no original page when the article has none", async () => {
    const base = createSampleApi([one]);
    const openArticle = async (id: string, asked: boolean) => ({ ...(await base.openArticle(id, asked)), url: null });
    const { user } = await show({ openArticle, mediaProblem: async () => "network" });
    await listen(user);
    await media.fails();
    await within(bar()).findByRole("alert");
    expect(within(bar()).queryByRole("button", { name: "Open the original page" })).toBeNull();
  });

  test("is over when the feed has given the episode another address", async () => {
    const base = createSampleApi([one]);
    let hash = "0000000a";
    const openArticle = async (id: string, asked: boolean): Promise<ArticleView> => {
      const view = await base.openArticle(id, asked);
      return { ...view, episode: { ...view.episode!, hash } };
    };
    const { user } = await show({ openArticle, mediaProblem: async () => "not_found" });
    await listen(user);
    hash = "0000000b";
    await media.fails();
    await user.click(await within(bar()).findByRole("button", { name: "Try again" }));
    await waitFor(() => expect(media.urls().at(-1)).toBe("feedstone-media://localhost/2/one/episode/0000000b"));
  });
});

describe("the slider", () => {
  test("does not move the next episode when the one before was about to jump", async () => {
    const { user } = await show();
    await listen(user);
    fireEvent.keyDown(slider(), { key: "End" });
    await listen(user, "Second episode");
    expect(slider()).toHaveAttribute("aria-valuenow", "0");
    expect(media.newest().currentTime).toBe(0);
  });

  test("seeks once with the keyboard, a moment after the last key", async () => {
    const { api, user } = await show();
    await listen(user);
    await media.goesTo(754);
    expect(slider()).toHaveAttribute("aria-valuetext", "12 minutes 34 seconds");
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    act(() => slider().focus());
    press("ArrowRight", 3);
    expect(media.newest().currentTime).toBe(754);
    expect(within(bar()).getByText("12:45")).toBeVisible();
    expect(saved(api)).toEqual([]);
    await act(async () => void vi.runAllTimers());
    vi.useRealTimers();
    expect(media.newest().currentTime).toBe(765);
    expect(saved(api)).toEqual([["one", 765]]);
  });

  test("seeks once with the mouse, when it is let go", async () => {
    Object.assign(Element.prototype, { setPointerCapture: () => {}, releasePointerCapture: () => {}, hasPointerCapture: () => true });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 100, 10));
    const { api, user } = await show();
    await listen(user);
    const track = slider().closest("[data-orientation]")!.parentElement!.closest("[data-orientation]") ?? slider();
    const at = (type: string, x: number) =>
      fireEvent(track, Object.assign(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x }), { pointerId: 1 }));
    at("pointerdown", 25);
    at("pointermove", 40);
    at("pointermove", 50);
    await media.goesTo(3);
    expect(within(bar()).getByText("30:00")).toBeVisible();
    expect(saved(api)).toEqual([]);
    expect(media.newest().currentTime).toBe(3);
    at("pointerup", 50);
    expect(saved(api)).toEqual([["one", 1800]]);
    expect(media.newest().currentTime).toBe(1800);
  });

  test("does not say each second while it has the focus", async () => {
    const { user } = await show();
    await listen(user);
    await media.goesTo(10);
    act(() => slider().focus());
    await media.goesTo(11);
    await media.goesTo(12);
    expect(slider()).toHaveAttribute("aria-valuetext", "10 seconds");
    expect(slider()).toHaveAttribute("aria-valuenow", "10");
    expect(within(bar()).getByText("0:12")).toBeVisible();
    act(() => slider().blur());
    expect(slider()).toHaveAttribute("aria-valuetext", "12 seconds");
  });

  test.each([Infinity, NaN])("is not there when the length is %s", async (length) => {
    const { user } = await show();
    await listen(user, "First episode", length);
    await media.goesTo(5);
    expect(within(bar()).queryByRole("slider")).toBeNull();
    expect(within(bar()).getByText("0:05")).toBeVisible();
    expect(bar()).not.toHaveTextContent(/NaN|Infinity|∞/);
  });
});

test("the speed is kept, for the next episode and in the settings", async () => {
  const { api, user } = await show();
  await listen(user);
  await user.click(inBar(/^Speed/));
  await user.click(await screen.findByRole("menuitemradio", { name: "1.5×" }));
  expect(media.newest().playbackRate).toBe(1.5);
  await waitFor(async () => expect((await api.settings()).playback_speed).toBe(1.5));
  await listen(user, "Second episode");
  expect(media.newest().playbackRate).toBe(1.5);
  expect(media.newest().defaultPlaybackRate).toBe(1.5);
  expect(inBar("Speed: 1.5×")).toBeVisible();
});

test("P plays and pauses, but not in a text field", async () => {
  const { user } = await show();
  await user.keyboard("p");
  expect(media.sources).toEqual([]);
  await listen(user);
  await user.keyboard("p");
  expect(media.isPlaying()).toBe(false);
  await user.keyboard("p");
  expect(media.isPlaying()).toBe(true);
  await user.keyboard("{Escape}/");
  expect(await screen.findByRole("searchbox")).toHaveFocus();
  await user.keyboard("p");
  expect(screen.getByRole("searchbox")).toHaveValue("p");
  expect(media.isPlaying()).toBe(true);
});

test("the menu of commands goes back and forward", async () => {
  const { user } = await show();
  await listen(user);
  await media.goesTo(100);
  await user.keyboard(`${openMenu}forward 30{Enter}`);
  await waitFor(() => expect(media.newest().currentTime).toBe(130));
  await user.keyboard(`${openMenu}back 15{Enter}`);
  await waitFor(() => expect(media.newest().currentTime).toBe(115));
});

test("Pause in the menu of the icon pauses, and Rust knows what plays", async () => {
  let choose = () => {};
  const { api, user } = await show({ onPauseChosen: (run) => ((choose = run), () => {}) });
  const told = () => vi.mocked(api.setPlaying).mock.calls.flat();
  // The page can be loaded anew while Rust still thinks that something plays.
  await waitFor(() => expect(told()).toEqual([false]));
  await listen(user);
  await waitFor(() => expect(told()).toEqual([false, true]));
  await act(async () => choose());
  expect(media.isPlaying()).toBe(false);
  await waitFor(() => expect(told()).toEqual([false, true, false]));
});

test("Rust hears the newest state last, however slow it answers", async () => {
  const first = later<void>();
  const told: boolean[] = [];
  const { user } = await show({ setPlaying: (playing) => (told.push(playing), told.length === 1 ? first.promise : Promise.resolve()) });
  await listen(user);
  await user.keyboard("pp");
  expect(told).toEqual([false]);
  await act(async () => first.resolve());
  await waitFor(() => expect(told).toEqual([false, true]));
});

test("waiting is shown and said once, and not each second", async () => {
  const { user } = await show();
  await open(user, "First episode");
  await user.click(await inArticle(/^Play/));
  expect(within(bar()).getByRole("status")).toHaveTextContent("Loading");
  await waitFor(() => expect(media.sources).toHaveLength(1));
  await media.arrives();
  expect(within(bar()).getByRole("status")).toBeEmptyDOMElement();
  await media.goesTo(1);
  expect(within(bar()).getByRole("status")).toBeEmptyDOMElement();
  await media.fire(media.newest(), "waiting");
  expect(within(bar()).getByRole("status")).toHaveTextContent("Loading");
});

test("media keys get the title and the site, and lose them with the bar", async () => {
  const handlers: Record<string, (() => void) | null> = {};
  const session = { metadata: null as unknown, playbackState: "none", setActionHandler: (name: string, run: (() => void) | null) => void (handlers[name] = run) };
  vi.stubGlobal("MediaMetadata", class { constructor(values: object) { Object.assign(this, values); } });
  Object.defineProperty(navigator, "mediaSession", { configurable: true, value: session });
  try {
    const { user } = await show();
    await listen(user);
    expect(session.metadata).toMatchObject({ title: "First episode", artist: "Desk Software" });
    expect(session.playbackState).toBe("playing");
    await act(async () => handlers.pause!());
    expect(media.isPlaying()).toBe(false);
    await act(async () => handlers.play!());
    expect(media.isPlaying()).toBe(true);
    await user.click(inBar("Close the player"));
    expect(session.metadata).toBeNull();
    expect(handlers.play).toBeNull();
  } finally {
    Reflect.deleteProperty(navigator, "mediaSession");
  }
});

test.each([
  ["long", "A very long title ".repeat(17)],
  ["right-to-left", "كيف تعمل فهارس قواعد البيانات"],
])("a %s title stays in its place", async (_name, title) => {
  const { user } = await show({}, [{ ...one, title }]);
  await user.click(screen.getAllByRole("listitem")[0]!.querySelector("button")!);
  await user.click(await inArticle(/^Play/));
  const button = within(bar()).getAllByRole("button").find((button) => button.textContent!.startsWith(title.trim()))!;
  expect(button.querySelector("[dir=auto]")).toHaveClass("truncate");
});

test("the sound in the words of a feed does not play under the name of the other site", async () => {
  const comment = { feed: "Some blog", host: "blog.example", language: "en", blocks: [{ id: 0, kind: { Audio: {} } }] };
  const { user } = await show({}, [{ ...plain, comment }]);
  await open(user, "No sound");
  await user.click(await inArticle("Play"));
  await waitFor(() => expect(media.urls()).toEqual(["feedstone-media://localhost/1/plain/0/00000000"]));
  expect(bar()).toHaveTextContent("Some blog");
  expect(bar()).toHaveTextContent("blog.example");
  expect(bar()).not.toHaveTextContent("No sound");
  expect(bar()).not.toHaveTextContent("Desk Software");
});

test("nothing can be played when the blocks and their hashes do not fit together", async () => {
  const base = createSampleApi([clip]);
  const { user } = await show({ openArticle: async (id, asked) => ({ ...(await base.openArticle(id, asked)), media: ["00000000"] }) });
  await open(user, "A clip");
  expect(screen.getByText("Audio")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Play" })).toBeNull();
});

test.each([
  [{ hash: "../../x", seconds: 5, position: 0 }],
  [{ hash: 5, seconds: 5, position: 0 }],
  ["x"],
])("a broken episode is left out: %j", async (episode) => {
  const base = createSampleApi([one]);
  const openArticle = async (id: string, asked: boolean) => ({ ...(await base.openArticle(id, asked)), episode }) as unknown as ArticleView;
  const { user } = await show({ openArticle });
  await open(user, "First episode");
  expect(screen.queryByRole("button", { name: /^Play/ })).toBeNull();
});
