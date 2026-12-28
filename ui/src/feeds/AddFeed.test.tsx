import { cleanup, act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { FeedInfo, Podcast } from "../api";
import { createSampleApi } from "../api/sample";
import { feed, goHome, later, setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { feedRow, field, languages, news, showFeeds } from "./testing";

setUpBrowser();

const { podcasts } = en.feeds;
const found = (title: string, changes: Partial<Podcast> = {}): Podcast =>
  ({ title, author: "Somebody", link: "https://show.example/feed", ...changes });
const results = () => within(screen.getByRole("list", { name: podcasts.title })).getAllByRole("listitem");

test("the hint names what can be pasted", async () => {
  await showFeeds();
  for (const name of ["podcast", "Bluesky", "Mastodon", "GitHub", "arXiv", "Substack", "Medium", "Hacker News"]) {
    expect(field()).toHaveAccessibleDescription(new RegExp(name));
  }
});

describe("podcasts", () => {
  test("a name is searched for only after Enter, and shows titles and authors", async () => {
    const base = createSampleApi();
    const findPodcasts = vi.fn(base.findPodcasts);
    const addFeed = vi.fn(base.addFeed);
    const { user } = await showFeeds({ findPodcasts, addFeed }, "one_list", base);
    await user.type(field(), " radio ");
    expect(findPodcasts).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(findPodcasts).toHaveBeenCalledExactlyOnceWith("radio");
    await screen.findByText("Radio Compiler");
    expect(results()).toHaveLength(2);
    expect(results()[0]).toHaveTextContent("Ada Byte");
    expect(results()[1]).toHaveTextContent("La radio del códigoEva Nube");
    expect(news()).toHaveTextContent("2 podcasts found.");
    expect(screen.getByText(podcasts.from)).toBeVisible();
    expect(addFeed).not.toHaveBeenCalled();
  });

  test("the chosen one is added, and the results go", async () => {
    const base = createSampleApi();
    const addFeed = vi.fn(base.addFeed);
    const { user } = await showFeeds({ addFeed }, "one_list", base);
    await user.type(field(), "papo de dados{Enter}");
    await user.click(await screen.findByRole("button", { name: "Add Papo de Dados" }));
    expect(addFeed).toHaveBeenCalledExactlyOnceWith("https://papo.example/feed");
    expect(await feedRow("papo.example")).toBeVisible();
    expect(screen.queryByText("Papo de Dados")).toBeNull();
    expect(field()).toHaveValue("");
    expect(field()).toHaveFocus();
  });

  test("the results stay when one cannot be added", async () => {
    const { user } = await showFeeds({ addFeed: () => Promise.reject("timeout") });
    await user.type(field(), "radio{Enter}");
    await user.click(await screen.findByRole("button", { name: "Add Radio Compiler" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.timeout);
    expect(results()).toHaveLength(2);
  });

  test("one on a private address cannot be allowed: the directory named it, not the user", async () => {
    const { user } = await showFeeds({ addFeed: () => Promise.reject("blocked_address") });
    await user.type(field(), "radio{Enter}");
    await user.click(await screen.findByRole("button", { name: "Add Radio Compiler" }));
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(screen.queryByRole("button", { name: en.feeds.allow })).toBeNull();
  });

  test("an answer to an older text never shows", async () => {
    const answer = later<Podcast[]>();
    const { user } = await showFeeds({ findPodcasts: () => answer.promise });
    await user.type(field(), "radio{Enter}");
    expect(news()).toHaveTextContent(podcasts.searching);
    await user.type(field(), " two");
    await act(async () => answer.resolve([found("Old answer")]));
    expect(screen.queryByText("Old answer")).toBeNull();
    expect(news()).toBeEmptyDOMElement();
  });

  test("Enter again while it searches does not search twice", async () => {
    const findPodcasts = vi.fn(() => new Promise<Podcast[]>(() => {}));
    const { user } = await showFeeds({ findPodcasts });
    await user.type(field(), "radio{Enter}{Enter}");
    expect(findPodcasts).toHaveBeenCalledOnce();
  });

  test.each(["user@site.example", "https://a b.example/feed?token=secret", "a b.example/feed?token=secret", "javascript:alert(1)", "/etc/passwd"])(
    "%j looks like an address, so it is not sent to the directory",
    async (text) => {
      const findPodcasts = vi.fn(async () => []);
      const { user } = await showFeeds({ findPodcasts });
      await user.click(field());
      await user.paste(text);
      await user.keyboard("{Enter}");
      expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.invalid_link);
      expect(findPodcasts).not.toHaveBeenCalled();
    },
  );

  test.each(["99% Invisible", "1619", "Dr. House", "What If? The podcast", "24/7 Wall St", "C# Radio", "AC/DC, the story", "Café", "Dr. Death", "بودكاست"])("%j is a name", async (text) => {
    const findPodcasts = vi.fn(async () => []);
    const { user } = await showFeeds({ findPodcasts });
    await user.type(field(), `${text}{Enter}`);
    expect(findPodcasts).toHaveBeenCalledExactlyOnceWith(text);
  });

  test.each(languages)("in %s, nothing found and a failure have their texts", async (language, texts) => {
    await i18n.changeLanguage(language);
    let findPodcasts = async (): Promise<Podcast[]> => [];
    const { user } = await showFeeds({ findPodcasts: () => findPodcasts() });
    await user.type(field(), "zzz{Enter}");
    expect(await screen.findByText(texts.feeds.podcasts.none)).toBeVisible();
    findPodcasts = () => Promise.reject("network");
    await user.type(field(), "z{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(texts.feeds.podcasts.errors.network);
  });

  test.each([
    ["timeout", "timeout"], ["server", "server"], ["not_a_feed", "server"], ["too_large", "server"], ["refused", "server"], ["unknown", "server"],
  ] as const)("a search that fails with %s does not blame the connection", async (code, text) => {
    for (const [language, texts] of languages) {
      await i18n.changeLanguage(language);
      const { user } = await showFeeds({ findPodcasts: () => Promise.reject(code) });
      await user.type(field(), "z{Enter}");
      expect(await screen.findByRole("alert")).toHaveTextContent(texts.feeds.podcasts.errors[text]);
      cleanup();
    }
  });

  test("hostile results are ordinary text", async () => {
    const title = "<img src=x onerror=alert(1)>";
    const { user } = await showFeeds({ findPodcasts: async () => [found(title), found("x".repeat(500), { author: "" })] });
    await user.type(field(), "radio{Enter}");
    expect(await screen.findByText(title)).toBeVisible();
    expect(document.querySelector("main img, main a")).toBeNull();
    expect(results()).toHaveLength(2);
  });
});

describe("an address on the own network", () => {
  test("can be allowed, and is then added", async () => {
    const base = createSampleApi();
    const allowPrivateFeed = vi.fn(base.allowPrivateFeed);
    const { user } = await showFeeds({ allowPrivateFeed }, "one_list", base);
    await user.type(field(), "http://localhost:8080/feed{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.blocked);
    await user.click(screen.getByRole("button", { name: en.feeds.allow }));
    expect(allowPrivateFeed).toHaveBeenCalledExactlyOnceWith("http://localhost:8080/feed");
    expect(await feedRow("localhost")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(field()).toHaveFocus();
  });

  test("is asked about by its name alone, too", async () => {
    const { user } = await showFeeds();
    await user.type(field(), "localhost{Enter}");
    expect(await screen.findByRole("button", { name: en.feeds.allow })).toBeVisible();
  });

  test("stays as it was when the user refuses", async () => {
    const { user } = await showFeeds({ allowPrivateFeed: async () => null });
    await user.type(field(), "http://localhost/{Enter}");
    await user.click(await screen.findByRole("button", { name: en.feeds.allow }));
    expect(await screen.findByRole("button", { name: en.feeds.allow })).toBeVisible();
    expect(field()).toHaveValue("http://localhost/");
  });

  test("says that it is too soon to ask again after a refusal", async () => {
    const answers = [null, Promise.reject("too_soon"), Promise.reject("too_soon"), null];
    answers.forEach((answer) => answer?.catch(() => {}));
    const { user } = await showFeeds({ allowPrivateFeed: async () => answers.shift()! });
    const press = async () => user.click(await screen.findByRole("button", { name: en.feeds.allow }));
    await user.type(field(), "http://localhost/{Enter}");
    await press();
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.blocked);
    for (let time = 0; time < 2; time++) {
      const before = screen.getByRole("alert");
      await press();
      expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.too_soon);
      // A new one, so that screen readers say it each time.
      expect(before).not.toBeInTheDocument();
    }
    await press();
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.blocked);
    expect(answers).toHaveLength(0);
  });

  test("cannot be allowed when a public address leads to it", async () => {
    const no = () => Promise.reject("blocked_address");
    const { user } = await showFeeds({ addFeed: no, allowPrivateFeed: no });
    await user.type(field(), "public.example{Enter}");
    await user.click(await screen.findByRole("button", { name: en.feeds.allow }));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(en.feeds.not_allowable));
    expect(screen.queryByRole("button", { name: en.feeds.allow })).toBeNull();
  });

  test("tells another failure after it was allowed", async () => {
    const { user } = await showFeeds({ allowPrivateFeed: () => Promise.reject("not_a_feed") });
    await user.type(field(), "http://localhost/{Enter}");
    await user.click(await screen.findByRole("button", { name: en.feeds.allow }));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(en.feeds.adding_errors.not_a_feed));
  });

  test("is told after leaving the screen", async () => {
    const answer = later<FeedInfo | null>();
    const { user } = await showFeeds({ allowPrivateFeed: () => answer.promise });
    await user.type(field(), "http://localhost/{Enter}");
    await user.click(await screen.findByRole("button", { name: en.feeds.allow }));
    await user.click(goHome());
    await act(async () => answer.resolve(feed({ title: "My server" })));
    expect(await screen.findByText("My server was added.")).toBeVisible();
  });
});
