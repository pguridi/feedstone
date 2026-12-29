import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, onTestFinished, test, vi } from "vitest";
import type { Api, Catalogue, CatalogueFeed, LookEntry, ReadingLanguage } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { sampleCatalogue, sampleTopics } from "../api/sample-catalogue";
import { smallAddress } from "../api/small";
import { App } from "../App";
import { goHome, later, openMenu, setUpBrowser, setWide, showMain, title } from "../home/testing";
import i18n from "../i18n";

setUpBrowser();

const main = () => within(screen.getByRole("main"));
const goDiscover = () => within(screen.getByRole("navigation", { name: i18n.t("home.navigation") })).getByRole("button", { name: i18n.t("discover.title") });
const field = () => screen.getByRole("searchbox", { name: i18n.t("discover.search") });
const topics = () => within(screen.getByRole("navigation", { name: "Topics" }));
const topic = (name: string) => topics().getByRole("button", { name: new RegExp(`^${name}( |$)`) });
const list = () => screen.getByRole("list", { name: /./ });
const feedRows = () => main().queryAllByRole("listitem").filter((item) => item.parentElement!.hasAttribute("data-feeds"));
const names = () => feedRows().map((row) => row.querySelector("[data-name]")!.textContent);
const row = (name: string) => feedRows().find((one) => one.querySelector("[data-name]")!.textContent === name)!;
const inRow = (name: string, button: string | RegExp) => within(row(name)).getByRole("button", { name: button });
/** The part that scrolls. */
const scroller = () => title().closest<HTMLElement>("[data-tree-scroller]")!;

/** The app with Discover open. */
async function show(changes: Partial<Api> = {}, base = createSampleApi()) {
  const shown = showMain(changes, "one_list", base);
  await shown.user.click(goDiscover());
  await waitFor(() => expect(feedRows().length).toBeGreaterThan(0));
  return shown;
}

async function showAll(...args: Parameters<typeof show>) {
  const shown = await show(...args);
  await shown.user.click(topic("All"));
  return shown;
}

const like = (id: string, changes: Partial<CatalogueFeed> = {}): CatalogueFeed => ({ ...sampleCatalogue[0]!, id, title: id, host: `${id}.example`, icon: null, ...changes });
const withFeeds = (feeds: CatalogueFeed[], suggestions: Catalogue["suggestions"] = []) => ({ catalogue: async () => ({ topics: sampleTopics, feeds, suggestions }) });

test("opens from the sidebar and from the menu, and Escape goes to Home", async () => {
  const { user } = await show();
  expect(title()).toHaveTextContent("Discover");
  expect(goDiscover()).toHaveAttribute("aria-current", "page");
  await user.keyboard("{Escape}");
  expect(title()).toHaveTextContent("Home");
  await user.keyboard(openMenu);
  await user.keyboard("go to discover{Enter}");
  await waitFor(() => expect(title()).toHaveTextContent("Discover"));
  await user.click(field());
  await user.keyboard("tide{Escape}");
  expect(title()).toHaveTextContent("Home");
});

test("the catalogue is asked for when the screen opens, and no site for anything but a click on it", async () => {
  const base = createSampleApi();
  const catalogue = vi.fn(base.catalogue);
  const lookAtCatalogue = vi.fn(base.lookAtCatalogue);
  const { user } = showMain({ catalogue, lookAtCatalogue }, "one_list", base);
  await screen.findAllByRole("listitem");
  expect(catalogue).not.toHaveBeenCalled();
  await user.click(goDiscover());
  await waitFor(() => expect(feedRows().length).toBeGreaterThan(0));
  await user.click(topic("Science"));
  await user.type(field(), "lab");
  await user.click(screen.getByRole("button", { name: "Spanish" }));
  await user.hover(row("Lab Letters"));
  expect(lookAtCatalogue).not.toHaveBeenCalled();
  // The icons ship with the app, and are asked by name.
  for (const { src } of screen.getByRole("main").querySelectorAll("img")) expect(src).toMatch(/^data:/);
  expect(screen.getByRole("main").querySelector("picture, [style*='url']")).toBeNull();
  await user.click(inRow("Lab Letters", "Latest articles"));
  expect(lookAtCatalogue.mock.calls).toEqual([["lab_letters"]]);
});

test("going through long lists, also with followed feeds, asks no site, and pictures only from the app", async () => {
  const base = createSampleApi();
  const asked: string[] = [];
  const watched = Object.fromEntries(Object.entries(base).map(([name, ask]) => [name, (...args: unknown[]) => {
    asked.push(name);
    return (ask as (...args: unknown[]) => unknown)(...args);
  }])) as unknown as Api;
  const feeds = Array.from({ length: 120 }, (_, i) => like(`feed-${i}`, { followed: i % 3 ? null : `followed-${i}`, icon: `0a1b2${i.toString(16).padStart(3, "0")}` }));
  vi.stubGlobal("isTauri", true);
  onTestFinished(() => void vi.stubGlobal("isTauri", false));
  const { user } = showMain({ ...watched, ...withFeeds(feeds) }, "one_list", base);
  await screen.findAllByRole("listitem");
  const fetched = vi.spyOn(globalThis, "fetch");
  asked.length = 0;
  await user.click(goDiscover());
  await waitFor(() => expect(feedRows()).toHaveLength(50));
  for (const length of [100, 120]) {
    await user.click(main().getByRole("button", { name: "Show more" }));
    expect(feedRows()).toHaveLength(length);
    act(() => scroller().scrollTo({ top: length * 50 }));
    for (let i = 0; i < 5; i++) await user.tab();
  }
  expect(inRow("feed-117", "Stop following feed-117")).toBeVisible();
  // It only listens for changes of the feeds.
  expect(asked.filter((name) => name !== "onArticlesChanged")).toEqual([]);
  expect(fetched).not.toHaveBeenCalled();
  const icons = [...screen.getByRole("main").querySelectorAll("img")].map((icon) => icon.getAttribute("src"));
  expect(icons).toEqual(feeds.map(({ icon }) => `feedstone-image://localhost/small/${icon}`));
  expect(screen.getByRole("main").querySelector("picture, image, iframe, [style*='url']")).toBeNull();
});

test("suggestions come first, with their reason", async () => {
  await show();
  expect(topic("For you")).toHaveAttribute("aria-current", "true");
  expect(main().getByRole("heading", { level: 2 })).toHaveTextContent("Suggestions");
  // The other suggestions are in languages that are not chosen.
  expect(names()).toEqual(["The B-Tree", "Vacuum Full", "Compiler Weekly"]);
  const feeds = await createSampleApi().feeds();
  const [query, lowlevel] = ["query", "lowlevel"].map((id) => feeds.find((feed) => feed.id === id)!.title);
  expect(row("The B-Tree")).toHaveTextContent(`Because you follow ${query}`);
  expect(row("Vacuum Full")).toHaveTextContent(`Because you follow ${query} and ${lowlevel}`);
});

test("a reason names a feed as the catalogue does until the feed says its own name", async () => {
  const base = createSampleApi();
  const [first, second] = (await base.feeds()).map((feed) => ({ ...feed, title: "feeds.one.example", ownTitle: "feeds.one.example", host: "feeds.one.example", named: false }));
  const catalogue = withFeeds(
    [like("one", { title: "The One", followed: first!.id }), like("two"), like("three")],
    [{ id: "two", because: [first!.id] }, { id: "three", because: [second!.id] }],
  );
  await show({ ...catalogue, feeds: async () => [first!, second!] }, base);
  await waitFor(() => expect(row("two")).toHaveTextContent("Because you follow The One"));
  // The catalogue does not have this one.
  expect(row("three")).toHaveTextContent("Because you follow feeds.one.example");
});

test("a name that the user gave a feed stays in the reason", async () => {
  const base = createSampleApi();
  const mine = { ...(await base.feeds())[0]!, title: "one.example", ownTitle: "One", host: "one.example", named: true };
  const catalogue = withFeeds([like("one", { title: "The One", followed: mine.id }), like("two")], [{ id: "two", because: [mine.id] }]);
  await show({ ...catalogue, feeds: async () => [mine] }, base);
  await waitFor(() => expect(row("two")).toHaveTextContent("Because you follow one.example"));
});

test("without suggestions it opens on all feeds, and offers no empty list", async () => {
  await show(withFeeds([like("one"), like("two")]));
  expect(topics().queryByRole("button", { name: "For you" })).toBeNull();
  expect(topic("All")).toHaveAttribute("aria-current", "true");
  expect(names()).toEqual(["one", "two"]);
});

test("suggestions in other languages only are said to be there", async () => {
  const { user } = await show();
  await user.click(screen.getByRole("button", { name: "English" }));
  expect(names()).toEqual([]);
  expect(main().getByText("There are more in other languages.")).toBeVisible();
  expect(main().queryByText(/Try another word/)).toBeNull();
});

test("a suggestion stays in its place after it was followed, until the next visit", async () => {
  const { user } = await show();
  const before = names();
  await user.click(inRow("The B-Tree", "Follow The B-Tree"));
  await waitFor(() => expect(inRow("The B-Tree", "Stop following The B-Tree")).toHaveFocus());
  expect(names()).toEqual(before);
  await user.click(goHome());
  await user.click(goDiscover());
  await waitFor(() => expect(names()).toEqual(before.slice(1)));
});

test("a topic shows its feeds and those below it, with numbers in the chosen languages", async () => {
  const { user } = await show();
  expect(topics().queryByRole("button", { name: /^Space/ })).toBeNull();
  await user.click(topic("Science"));
  expect(topic("Science")).toHaveAttribute("aria-current", "true");
  expect(main().getByRole("heading", { level: 2 })).toHaveTextContent("Science");
  const count = names().length;
  expect(names()).toEqual(expect.arrayContaining(["Lab Letters", "Orbit Report", "Terminal Velocity"]));
  expect(names()).not.toContain("El Microscopio");
  expect(topic("Science")).toHaveTextContent(`Science ${count}`);
  expect(main().getByText(`${count} feeds`)).toBeVisible();
  expect(main().queryByText("There are more in other languages.")).toBeNull();
  await user.click(topic("Space"));
  expect(names()).toContain("Orbit Report");
  expect(names()).not.toContain("Lab Letters");
  expect(topic("Science")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Spanish" }));
  expect(names()).toContain("Cielo Austral");
  expect(topic("Science")).not.toHaveTextContent(`Science ${count}`);
});

test.each([[["pt"], "en", ["Portuguese"]], [[], "es", ["Español"]]] as [ReadingLanguage[], "en" | "es", string[]][])(
  "the languages %j of the settings are chosen at first, in an app in %s", async (reading, language, pressed) => {
    const base = createSampleApi();
    const saveSettings = vi.fn(base.saveSettings);
    const settings = async () => ({ ...(await base.settings()), reading, language });
    const { unmount } = render(<ApiContext value={{ ...base, settings, saveSettings }}><App /></ApiContext>);
    await waitFor(() => expect(i18n.language).toBe(language));
    await screen.findAllByRole("listitem");
    const user = userEvent.setup();
    await user.click(goDiscover());
    const group = within(await screen.findByRole("group", { name: i18n.t("discover.languages.title") }));
    const chosen = () => group.getAllByRole("button", { pressed: true }).map((button) => button.textContent);
    expect(chosen()).toEqual(pressed);
    await user.click(group.getAllByRole("button", { pressed: false })[0]!);
    expect(chosen()).toHaveLength(2);
    // For this visit only.
    expect(saveSettings).not.toHaveBeenCalled();
    await user.keyboard("{Escape}");
    await user.click(goDiscover());
    expect(within(await screen.findByRole("group", { name: i18n.t("discover.languages.title") })).getAllByRole("button", { pressed: true })).toHaveLength(1);
    // Otherwise it would bring its language back after the test.
    unmount();
  });

test("another list begins at its top", async () => {
  const { user } = await showAll();
  for (const change of [() => user.click(topic("Science")), () => user.type(field(), "a"), () => user.click(screen.getByRole("button", { name: "Spanish" }))]) {
    act(() => scroller().scrollTo({ top: 500 }));
    await change();
    expect(scroller().scrollTop).toBe(0);
  }
});

test("the second of two quick clicks on a topic does nothing, because the topics may have moved", async () => {
  const { user } = await show();
  await user.click(topic("Science"));
  fireEvent.click(topic("Food"), { detail: 2 });
  expect(topic("Science")).toHaveAttribute("aria-current", "true");
});

test("a search looks through all topics, and says when other languages have more", async () => {
  const { user } = await show();
  await user.click(topic("Food"));
  await user.type(field(), "SPACE");
  expect(names()).toContain("Orbit Report");
  expect(names()).not.toContain("Órbita Baixa");
  expect(main().getByRole("status")).toHaveTextContent(`${names().length} feeds`);
  expect(main().getByText("There are more in other languages.")).toBeVisible();
  await user.clear(field());
  await user.type(field(), "zzzz");
  expect(names()).toEqual([]);
  expect(main().getByText("No feed was found. Try another word.")).toBeVisible();
  expect(main().queryByText("There are more in other languages.")).toBeNull();
  await user.click(topic("Science"));
  expect(field()).toHaveValue("");
  expect(names()).toContain("Lab Letters");
});

test("following and unfollowing keep the place and the focus, with Undo", async () => {
  const { api, user } = await showAll({}, createSampleApi(undefined, { isSilent: true }));
  const before = names();
  scroller().scrollTop = 120;
  await user.click(inRow("Tide Tables", "Follow Tide Tables"));
  await waitFor(async () => expect((await api.feeds()).some((feed) => feed.title === "Tide Tables")).toBe(true));
  const button = inRow("Tide Tables", "Stop following Tide Tables");
  expect(button).toHaveFocus();
  expect(button).toHaveTextContent("Following");
  // The sidebar has it too, and its name opens its list.
  await within(screen.getByRole("tree")).findByText("Tide Tables");
  await within(row("Tide Tables")).findByRole("button", { name: "Tide Tables" });
  expect(within(row("Tide Tables")).queryByRole("button", { name: "Latest articles" })).toBeNull();

  await user.keyboard(" ");
  await waitFor(() => expect(within(screen.getByRole("tree")).queryByText("Tide Tables")).toBeNull());
  expect(inRow("Tide Tables", "Follow Tide Tables")).toHaveFocus();
  expect(names()).toEqual(before);
  expect(scroller().scrollTop).toBe(120);
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await waitFor(() => expect(inRow("Tide Tables", "Stop following Tide Tables")).toBeVisible());
  await within(screen.getByRole("tree")).findByText("Tide Tables");
});

test("the name of a followed feed opens its list", async () => {
  const { user } = await showAll();
  await user.click(inRow("Query Plan", "Query Plan"));
  await waitFor(() => expect(title()).toHaveTextContent("Query Plan"));
  expect(goDiscover()).not.toHaveAttribute("aria-current");
});

test("two quick clicks, or a key that is held, follow once", async () => {
  const base = createSampleApi();
  const followCatalogue = vi.fn(base.followCatalogue);
  const removeFeed = vi.fn(base.removeFeed);
  const { user } = await showAll({ followCatalogue, removeFeed }, base);
  await user.dblClick(inRow("Tide Tables", "Follow Tide Tables"));
  await user.tab();
  act(() => inRow("Small Samples", "Follow Small Samples").focus());
  await user.keyboard("{Enter>5/}");
  await waitFor(() => expect(inRow("Small Samples", "Stop following Small Samples")).toBeVisible());
  expect(followCatalogue.mock.calls).toEqual([[["tide_tables"]], [["small_samples"]]]);
  expect(removeFeed).not.toHaveBeenCalled();
});

test("a feed can be unfollowed before following it has ended", async () => {
  const base = createSampleApi();
  const gate = later<void>();
  const followCatalogue = (ids: string[]) => gate.promise.then(() => base.followCatalogue(ids));
  const { api, user } = await showAll({ followCatalogue }, base);
  await user.click(inRow("Tide Tables", "Follow Tide Tables"));
  // Its list cannot be opened yet.
  expect(within(row("Tide Tables")).queryByRole("button", { name: "Tide Tables" })).toBeNull();
  fireEvent.click(inRow("Tide Tables", "Stop following Tide Tables"));
  expect(inRow("Tide Tables", "Follow Tide Tables")).toBeVisible();
  await act(async () => gate.resolve());
  await waitFor(async () => expect((await api.catalogue()).feeds.find(({ id }) => id === "tide_tables")!.followed).toBeNull());
  expect((await api.feeds()).some((feed) => feed.title === "Tide Tables")).toBe(false);
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await waitFor(async () => expect((await api.feeds()).some((feed) => feed.title === "Tide Tables")).toBe(true));
});

test("a feed that could not be followed says so, and is offered again", async () => {
  const { user } = await showAll({ followCatalogue: () => Promise.reject("storage") });
  await user.click(inRow("Tide Tables", "Follow Tide Tables"));
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  expect(inRow("Tide Tables", "Follow Tide Tables")).toHaveFocus();
});

test("the latest articles open below the feed, as plain text, and say who was asked", async () => {
  const { user } = await showAll();
  const button = inRow("Tide Tables", "Latest articles");
  expect(button).toHaveAttribute("aria-expanded", "false");
  await user.click(button);
  expect(button).toHaveAttribute("aria-expanded", "true");
  expect(await within(row("Tide Tables")).findByText("<b>Not</b> bold")).toBeVisible();
  expect(within(row("Tide Tables")).getByRole("status")).toHaveTextContent("feedstone asked the feed of tide-tables.example for these. Nothing was stored.");
  expect(row("Tide Tables").querySelector("a, b")).toBeNull();
  await user.click(button);
  expect(within(row("Tide Tables")).queryByText("<b>Not</b> bold")).toBeNull();
});

test("a look that arrives after it was closed stays closed, and is not asked for twice", async () => {
  const answer = later<LookEntry[]>();
  const lookAtCatalogue = vi.fn(() => answer.promise);
  const { user } = await showAll({ lookAtCatalogue });
  await user.click(inRow("Tide Tables", "Latest articles"));
  expect(within(row("Tide Tables")).getByRole("status")).toHaveTextContent("Asking the feed of tide-tables.example");
  await user.click(inRow("Tide Tables", "Latest articles"));
  await act(async () => answer.resolve([{ title: "It came late", published: null }]));
  expect(screen.queryByText("It came late")).toBeNull();
  await user.click(inRow("Tide Tables", "Latest articles"));
  expect(screen.getByText("It came late")).toBeVisible();
  expect(lookAtCatalogue).toHaveBeenCalledOnce();
});

test("an open look belongs to its feed, and goes away when that is followed", async () => {
  const lookAtCatalogue = async (): Promise<LookEntry[]> => [{ title: "مرحبا", published: null }, { title: " \u00a0 ", published: null }];
  const { user } = await show({ lookAtCatalogue, followCatalogue: async () => 1, ...withFeeds([like("one"), like("two")]) });
  await user.click(inRow("one", "Latest articles"));
  expect(await within(row("one")).findByText("مرحبا")).toHaveAttribute("dir", "auto");
  expect(within(row("one")).getByText("Untitled")).toBeVisible();
  await user.type(field(), "two");
  expect(names()).toEqual(["two"]);
  expect(inRow("two", "Latest articles")).toHaveAttribute("aria-expanded", "false");
  await user.clear(field());
  await user.click(inRow("one", "Latest articles"));
  await within(row("one")).findByText("مرحبا");
  fireEvent.click(inRow("one", "Follow one"));
  expect(inRow("one", "Stop following one")).toBeVisible();
  expect(screen.queryByText("مرحبا")).toBeNull();
});

test("a key that is held asks a site once, also when it refuses at once", async () => {
  const lookAtCatalogue = vi.fn(() => Promise.reject("offline"));
  const { user } = await showAll({ lookAtCatalogue });
  act(() => inRow("Tide Tables", "Latest articles").focus());
  await user.keyboard("{Enter>9/}");
  expect(await within(row("Tide Tables")).findByRole("alert")).toBeVisible();
  expect(lookAtCatalogue).toHaveBeenCalledTimes(1);
  act(() => inRow("Tide Tables", "Try again").focus());
  await user.keyboard("{Enter>9/}");
  expect(await screen.findByText("It failed again.")).toBeVisible();
  expect(lookAtCatalogue).toHaveBeenCalledTimes(2);
});

test("a key that is held switches a language once", async () => {
  await showAll();
  const button = screen.getByRole("button", { name: "Spanish" });
  // Whether the browser would press the button for it.
  expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
  expect(fireEvent.keyDown(button, { key: "Enter", repeat: true })).toBe(false);
});

test("closing and opening a look while it is tried again does not ask a second time", async () => {
  const answers = [later<LookEntry[]>(), later<LookEntry[]>()];
  const lookAtCatalogue = vi.fn(() => answers[lookAtCatalogue.mock.calls.length - 1]!.promise);
  const { user } = await showAll({ lookAtCatalogue });
  await user.click(inRow("Tide Tables", "Latest articles"));
  await act(async () => answers[0]!.reject("timeout"));
  await user.click(inRow("Tide Tables", "Try again"));
  await user.click(inRow("Tide Tables", "Latest articles"));
  await user.click(inRow("Tide Tables", "Latest articles"));
  expect(lookAtCatalogue).toHaveBeenCalledTimes(2);
  await act(async () => answers[1]!.resolve([{ title: "It worked", published: null }]));
  expect(screen.getByText("It worked")).toBeVisible();
  expect(lookAtCatalogue).toHaveBeenCalledTimes(2);
});

test("a row keeps the focus when its feed is followed or removed elsewhere", async () => {
  const { api, user } = await showAll();
  await user.click(inRow("Tide Tables", "Latest articles"));
  await act(async () => void (await api.followCatalogue(["tide_tables"])));
  await waitFor(() => expect(inRow("Tide Tables", "Stop following Tide Tables")).toHaveFocus());
  const name = await within(row("Tide Tables")).findByRole("button", { name: "Tide Tables" });
  act(() => name.focus());
  const { followed } = (await api.catalogue()).feeds.find(({ id }) => id === "tide_tables")!;
  await act(() => api.removeFeed(followed!));
  await waitFor(() => expect(inRow("Tide Tables", "Latest articles")).toHaveFocus());
  // It stays where the user puts it.
  await user.click(field());
  await act(async () => void (await api.followCatalogue(["tide_tables"])));
  await waitFor(() => expect(inRow("Tide Tables", "Stop following Tide Tables")).toBeVisible());
  expect(field()).toHaveFocus();
});

test("the focus goes to the next row when an unfollowed feed goes away, or to the list", async () => {
  // A stopped feed is left out once it is unfollowed.
  const base = createSampleApi(undefined, { isSilent: true });
  let feeds = ["one", "two", "three"].map((id) => like(id, { followed: `followed-${id}` }));
  const removeFeed = async (followed: string) => {
    feeds = feeds.filter((feed) => feed.followed !== followed);
  };
  const catalogue = async () => ({ topics: sampleTopics, feeds, suggestions: [] });
  const { user } = await show({ catalogue, removeFeed }, base);
  await user.click(inRow("two", "Stop following two"));
  await waitFor(() => expect(names()).toEqual(["one", "three"]));
  expect(row("three")).toHaveFocus();
  await user.click(inRow("three", "Stop following three"));
  await waitFor(() => expect(names()).toEqual(["one"]));
  expect(row("one").parentElement).toHaveFocus();
  // It stays where the user put it meanwhile.
  await user.click(inRow("one", "Stop following one"));
  act(() => field().focus());
  await waitFor(() => expect(names()).toEqual([]));
  expect(field()).toHaveFocus();
});

test("podcasts are found by the word in their rows", async () => {
  const { user } = await show(withFeeds([like("heard", { kind: "podcast" }), like("read", { kind: "blog" })]));
  await user.type(field(), i18n.t("discover.podcast"));
  await waitFor(() => expect(names()).toEqual(["heard"]));
});

test("a look that failed says so in its place, and trying again keeps the focus in the row", async () => {
  const base = createSampleApi();
  let fails = true;
  const { user } = await showAll({ lookAtCatalogue: (id) => (fails ? Promise.reject("timeout") : base.lookAtCatalogue(id)) }, base);
  await user.click(inRow("Tide Tables", "Latest articles"));
  expect(await within(row("Tide Tables")).findByRole("alert")).toHaveTextContent("No answer came from the feed of tide-tables.example in time.");
  await user.click(inRow("Tide Tables", "Try again"));
  expect(await screen.findByText("It failed again.")).toBeVisible();
  expect(inRow("Tide Tables", "Try again")).toHaveFocus();
  fails = false;
  await user.click(inRow("Tide Tables", "Try again"));
  expect(await screen.findByText("Where to begin")).toBeVisible();
  expect(inRow("Tide Tables", "Latest articles")).toHaveFocus();
});

test.each([
  ["network", "could not be reached. Check your internet connection"],
  // It may have waited only for its turn.
  ["timeout", "in time. Try again later."],
  // Also when the host asked for a pause, and nobody asked it now.
  ["refused", "does not let feedstone in right now"],
  ["server", "has a problem of its own"],
  ["not_found", "did not answer as expected"],
  ["gone", "did not answer as expected"],
  ["not_a_feed", "did not answer as expected"],
  ["blocked_address", "leads to a private network, so feedstone does not open it."],
  ["storage", null],
  ["unknown", null],
  [new Error("no code"), null],
])("a look that fails with %s blames the site only for what it did", async (error, text) => {
  const { user } = await showAll({ lookAtCatalogue: () => Promise.reject(error) });
  await user.click(inRow("Tide Tables", "Latest articles"));
  const alert = await within(row("Tide Tables")).findByRole("alert");
  if (text) expect(alert).toHaveTextContent(`feed of tide-tables.example ${text}`);
  else expect(alert).toHaveTextContent(/^The latest articles could not be loaded/);
});

test.each(["en", "es", "pt"])("in %s each failed look has a text of its own", (language) => {
  const texts = Object.values(i18n.t("discover.look_errors", { lng: language, returnObjects: true }) as Record<string, string>);
  expect(new Set(texts).size).toBe(texts.length);
  const timeout = i18n.t("discover.look_errors.timeout", { lng: language, host: "a.example" });
  expect(timeout).toMatch(/in time|a tiempo|a tempo/);
});

test("an article says how old it is", async () => {
  const published = new Date(Date.now() - 3 * 60 * 60 * 1000 - 1000).toISOString();
  const { user } = await showAll({ lookAtCatalogue: async () => [{ title: "Low water", published }] });
  await user.click(inRow("Tide Tables", "Latest articles"));
  expect(await within(row("Tide Tables")).findByText(/^3\s?h/)).toBeVisible();
});

test("a feed without articles says so, and that it was asked", async () => {
  const { user } = await showAll({ lookAtCatalogue: async () => [] });
  await user.click(inRow("Tide Tables", "Latest articles"));
  await waitFor(() => expect(within(row("Tide Tables")).getByRole("status"))
    .toHaveTextContent("feedstone asked the feed of tide-tables.example. It has no articles right now."));
});

test("a long list shows 50 feeds, and more with a button that hands on the focus", async () => {
  const feeds = Array.from({ length: 120 }, (_, i) => like(`feed-${i}`));
  const { user } = await show(withFeeds(feeds));
  expect(feedRows()).toHaveLength(50);
  await user.click(main().getByRole("button", { name: "Show more" }));
  expect(feedRows()).toHaveLength(100);
  expect(row("feed-50")).toHaveFocus();
  await user.click(main().getByRole("button", { name: "Show more" }));
  expect(feedRows()).toHaveLength(120);
  expect(row("feed-100")).toHaveFocus();
  expect(main().queryByRole("button", { name: "Show more" })).toBeNull();
  await user.type(field(), "feed");
  expect(feedRows()).toHaveLength(50);
});

test("search, topic and scroll position are there after another screen", async () => {
  const { user } = await show();
  await user.click(topic("Science"));
  await user.type(field(), "space");
  const found = names();
  act(() => scroller().scrollTo({ top: 240 }));
  await user.click(screen.getByRole("button", { name: "Settings" }));
  await user.click(goDiscover());
  await waitFor(() => expect(names()).toEqual(found));
  expect(field()).toHaveValue("space");
  expect(scroller().scrollTop).toBe(240);
  await user.clear(field());
  expect(topic("Science")).toHaveAttribute("aria-current", "true");
});

test("hostile and unusual names stay text beside their square", async () => {
  const long = `Long ${"name ".repeat(59)}`.trim();
  const names = [long, "مجلة البرمجيات", "«Quoted»", "🧪", "<img src=x onerror=alert(1)>"];
  await show(withFeeds(names.map((title, i) => like(`f${i}`, { title }))));
  expect(feedRows().map((one) => one.querySelector("[data-letter]")!.getAttribute("data-letter"))).toEqual(["L", "م", "Q", "", "I"]);
  for (const one of feedRows()) {
    expect(one.querySelector("[data-icon]")).toHaveAttribute("aria-hidden", "true");
    expect(one.querySelector("[data-name]")).toHaveAttribute("dir", "auto");
  }
  expect(row(names[4]!)).toBeVisible();
  expect(screen.getByRole("main").querySelector("img")).toBeNull();
  // The names of buttons are read out as a whole.
  for (const button of within(row(long)).getAllByRole("button")) expect(button.getAttribute("aria-label")?.length ?? 0).toBeLessThan(100);
});

test("everything works with the keyboard", async () => {
  const { api, user } = await show();
  act(() => field().focus());
  const tabTo = async (target: () => HTMLElement) => {
    for (let i = 0; i < 60 && document.activeElement !== target(); i++) await user.tab();
    expect(target()).toHaveFocus();
  };
  await tabTo(() => screen.getByRole("button", { name: "Spanish" }));
  await user.keyboard(" ");
  await tabTo(() => topic("Science"));
  await user.keyboard("{Enter}");
  expect(topic("Science")).toHaveFocus();
  await tabTo(() => inRow("Lab Letters", "Latest articles"));
  await user.keyboard("{Enter}");
  expect(await within(row("Lab Letters")).findByText("Where to begin")).toBeVisible();
  await tabTo(() => inRow("Lab Letters", "Follow Lab Letters"));
  await user.keyboard("{Enter}");
  await waitFor(async () => expect((await api.feeds()).some((feed) => feed.title === "Lab Letters")).toBe(true));
});

test("in a narrow window a select above the list takes the place of the topics", async () => {
  const { user } = await show();
  setWide(false);
  expect(screen.queryByRole("navigation", { name: "Topics" })).toBeNull();
  const select = main().getByRole("combobox", { name: "Topics" });
  expect(select).toHaveTextContent("For you");
  act(() => select.focus());
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("option", { name: /^Science/ }));
  expect(names()).toContain("Lab Letters");
  await waitFor(() => expect(main().getByRole("combobox", { name: "Topics" })).toHaveTextContent("Science"));
});

test("in a narrow window the select says that these are results, and choosing all ends the search", async () => {
  const { user } = await showAll();
  const all = names();
  setWide(false);
  await user.type(field(), "tide");
  expect(names()).toEqual(["Tide Tables"]);
  const select = main().getByRole("combobox", { name: "Topics" });
  expect(select).toHaveTextContent("Results");
  act(() => select.focus());
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("option", { name: /^All/ }));
  expect(field()).toHaveValue("");
  expect(names()).toEqual(all);
});

test("a catalogue that cannot be loaded says so, and can be tried again", async () => {
  const base = createSampleApi();
  let fails = true;
  const { user } = showMain({ catalogue: () => (fails ? Promise.reject("storage") : base.catalogue()) }, "one_list", base);
  await user.click(goDiscover());
  expect(await main().findByRole("alert")).toHaveTextContent("The catalogue could not be loaded.");
  fails = false;
  await user.click(main().getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(feedRows().length).toBeGreaterThan(0));
});

test.each(["es", "pt"] as const)("the texts of the catalogue are in the language of the app: %s", async (language) => {
  await i18n.changeLanguage(language);
  const { user } = showMain();
  await user.click(goDiscover());
  await waitFor(() => expect(feedRows().length).toBeGreaterThan(0));
  const { description } = sampleCatalogue.find(({ language: own }) => own === language)!;
  await user.type(field(), "semana");
  expect(list()).toHaveTextContent(description[language]);
  expect(list()).not.toHaveTextContent(description.en);
});

test("a followed feed has the icon that was loaded for it, also one that arrives while the screen is open", async () => {
  const base = createSampleApi();
  let icon: string | null = null;
  const arrived: (() => void)[] = [];
  const src = () => row("Query Plan").querySelector("img")!.getAttribute("src");
  await showAll({
    feeds: async () => (await base.feeds()).map((feed) => (feed.id === "query" ? { ...feed, icon } : feed)),
    onPicturesChanged: (callback) => {
      arrived.push(callback);
      return () => {};
    },
  }, base);
  // Until then, the one that ships.
  expect(src()).toBe(smallAddress(sampleCatalogue.find(({ id }) => id === "query_plan")!.icon!));
  icon = "f".repeat(63) + "1";
  act(() => arrived.forEach((tell) => tell()));
  await waitFor(() => expect(src()).toBe(smallAddress(icon!)));
});

test("a feed has its icon, and its letter without one or when it is missing, in a place of the same size", async () => {
  await show(withFeeds([like("With", { icon: "aaaaaaa1" }), like("Without"), like("Lost", { icon: "aaaaaaa2" })]));
  const place = (name: string) => row(name).querySelector("[data-icon]")!;
  fireEvent.error(row("Lost").querySelector("img")!);
  expect(place("With").tagName).toBe("IMG");
  expect(place("With")).toHaveAttribute("alt", "");
  expect(place("Without")).toHaveAttribute("data-letter", "W");
  expect(place("Lost")).toHaveAttribute("data-letter", "L");
  // So nothing moves when the picture arrives.
  for (const name of ["With", "Without", "Lost"]) expect(place(name)).toHaveClass("size-5", "shrink-0");
});

test("a loaded icon whose file is gone gives way to the one that ships, and then to the letter", async () => {
  const base = createSampleApi();
  const loaded = "e".repeat(64);
  await showAll({ feeds: async () => (await base.feeds()).map((feed) => (feed.id === "query" ? { ...feed, icon: loaded } : feed)) }, base);
  const icon = () => row("Query Plan").querySelector<HTMLElement>("[data-icon]")!;
  await waitFor(() => expect(icon()).toHaveAttribute("src", smallAddress(loaded)));
  fireEvent.error(icon());
  expect(icon()).toHaveAttribute("src", smallAddress(sampleCatalogue.find(({ id }) => id === "query_plan")!.icon!));
  expect(row("Query Plan").querySelectorAll("[data-icon]")).toHaveLength(1);
  fireEvent.error(icon());
  expect(icon()).toHaveAttribute("data-letter", "Q");
});
