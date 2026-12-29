import { act } from "@testing-library/react";
import { beforeEach, describe, expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { createDeck } from "./deck";
import { fakeMedia } from "./testing";

let media: ReturnType<typeof fakeMedia>;
/** The clock of the player, in milliseconds. */
let clock: number;
beforeEach(() => {
  media = fakeMedia();
  clock = 1_800_000_000_000;
  vi.spyOn(Date, "now").mockImplementation(() => clock);
});

const flush = () => act(async () => {});

const episode = { articleId: "one", item: "episode" as const, hash: "00000000" };

function setUp(kind: "audio" | "video" = "audio") {
  const element = document.createElement(kind);
  element.controls = kind === "video";
  const saved: number[] = [];
  const shown: number[] = [];
  const deck = createDeck(element, {
    api: createSampleApi([]), onChange: () => {}, onStart: () => {},
    onTime: (second) => shown.push(second), onSave: (second) => saved.push(second),
  });
  return { deck, element, saved, shown };
}

/** Goes on at 12:34, in a file of an hour. */
async function goOn(kind?: "audio" | "video", length = 3600) {
  const all = setUp(kind);
  all.deck.open(episode, 754);
  await flush();
  expect(media.sources).toHaveLength(1);
  await media.arrives(length);
  return all;
}

/** It plays for some seconds from a place on, and tells it four times in each. */
async function plays(from: number, seconds: number) {
  for (let i = 1; i <= seconds * 4; i++) {
    clock += 250;
    await media.goesTo(from + i / 4);
  }
}

describe.each(["audio", "video"] as const)("in %s, a jump to where the user stopped", (kind) => {
  test("that is lost is asked once more, and 0 is never saved", async () => {
    media.jumps.go = "lost";
    const { deck, saved, shown } = await goOn(kind);
    media.jumps.go = "at once";
    await plays(0, 0.25);
    expect(media.jumps.asked).toEqual([754, 754]);
    await plays(754, 11);
    deck.close();
    expect(new Set(shown.map(Math.floor))).not.toContain(0);
    expect(Math.min(...saved)).toBeGreaterThanOrEqual(754);
    expect(saved.at(-1)).toBe(765);
  });

  test("that says 0 for a moment keeps the place", async () => {
    media.jumps.go = "late";
    const { deck, saved, shown } = await goOn(kind);
    await media.lands(0);
    await media.lands(0);
    deck.keep();
    await media.goesTo(754);
    deck.keep();
    expect(shown).not.toContain(0);
    expect(saved).toEqual([754, 754]);
  });

  test("that takes long is not asked again, and saves nothing else", async () => {
    media.jumps.go = "late";
    const { saved, element } = await goOn(kind);
    clock += 60_000;
    await media.fire(element, "timeupdate");
    await media.lands();
    expect(media.jumps.asked).toEqual([754]);
    expect(saved.filter((second) => second !== 754)).toEqual([]);
  });

  test("that ends elsewhere after a word on the way is asked once more", async () => {
    media.jumps.go = "late";
    const { deck, saved, element } = await goOn(kind);
    await media.fire(element, "timeupdate");
    await media.lands(0);
    deck.keep();
    expect(media.jumps.asked).toEqual([754, 754]);
    expect(saved).toEqual([754]);
  });
});

describe("a jump that never arrives", () => {
  test("is asked twice, and then what is there is taken", async () => {
    media.jumps.go = "lost";
    const { deck, saved, shown } = await goOn();
    await plays(0, 2);
    deck.keep();
    expect(saved).toEqual([754]);
    await plays(2, 10);
    expect(media.jumps.asked).toEqual([754, 754]);
    expect(shown.at(-1)).toBe(12);
  });

  test("in a live stream that cannot jump is not asked again", async () => {
    Object.assign(media.jumps, { go: "lost", seekable: [] });
    const { deck, saved } = await goOn("audio", Infinity);
    await plays(0, 5);
    deck.keep();
    expect(media.jumps.asked).toEqual([754]);
    expect(saved.at(-1)).toBe(5);
  });

  test.each([[[]], [[[0, 5]]]])("is asked again only when the player can get there, and not with %j", async (seekable) => {
    Object.assign(media.jumps, { go: "lost", seekable });
    await goOn();
    await plays(0, 1);
    expect(media.jumps.asked).toEqual([754]);
    Object.assign(media.jumps, { go: "at once", seekable: [[0, 3600]] });
    await plays(1, 0.25);
    expect(media.jumps.asked).toEqual([754, 754]);
  });

  test("keeps the place when the user pauses, and when they close", async () => {
    media.jumps.go = "lost";
    const { deck, saved } = await goOn();
    await plays(0, 1);
    deck.pause();
    await flush();
    expect(saved).toEqual([754]);
    deck.close();
    expect(saved).toEqual([754, 754]);
  });

  test("keeps the place when another deck takes over, for the next load", async () => {
    media.jumps.go = "lost";
    const { deck, element, saved } = await goOn();
    await plays(0, 1);
    deck.giveWay();
    expect(saved).toEqual([754]);
    media.jumps.go = "at once";
    deck.play();
    await flush();
    expect(media.sources).toHaveLength(2);
    await media.arrives();
    expect(element.currentTime).toBe(754);
  });

  test("near the end of a file that turns out shorter does not go round", async () => {
    const { deck, saved } = await goOn();
    media.jumps.go = "late";
    deck.seek(3500);
    await media.lands(3400);
    await media.lands(3400);
    await media.ends();
    clock += 5000;
    await media.fire(media.newest(), "timeupdate");
    expect(media.jumps.asked).toEqual([754, 3500, 3500]);
    deck.keep();
    expect(saved).not.toContain(0);
  });
});

describe("when the player cannot go to where the user stopped", () => {
  /** It plays from the beginning, and 5 seconds were heard. */
  async function fails() {
    media.jumps.go = "lost";
    const all = await goOn();
    await plays(0, 5);
    return all;
  }

  test("nothing before that place is saved, also on pause, for another deck and on close", async () => {
    const { deck, saved } = await fails();
    await plays(5, 20);
    deck.pause();
    await flush();
    deck.giveWay();
    deck.play();
    await flush();
    await media.arrives();
    await plays(25, 5);
    deck.close();
    expect(saved).toEqual([]);
  });

  test("it is saved again once the sound passes that place", async () => {
    const { deck, saved } = await fails();
    await media.goesTo(755);
    deck.keep();
    expect(saved).toEqual([755]);
  });

  test("a jump of the user is saved", async () => {
    const { deck, saved } = await fails();
    media.jumps.go = "at once";
    deck.skip(30);
    await plays(35, 1);
    deck.keep();
    expect(saved).toEqual([35, 36]);
  });

  test("the end is saved, also when it comes before that place", async () => {
    const { element, saved } = await fails();
    await media.goesTo(700);
    await media.fire(element, "ended");
    expect(saved).toEqual([700]);
  });

  test("the next file is saved", async () => {
    const { deck, saved } = await fails();
    media.jumps.go = "at once";
    deck.open({ ...episode, articleId: "two" }, 0);
    await flush();
    await media.arrives();
    await plays(0, 3);
    deck.keep();
    expect(saved).toEqual([3]);
  });

  test("going back or forward from there does not lose it", async () => {
    media.jumps.go = "lost";
    const { deck, saved } = await goOn();
    deck.skip(-15);
    deck.skip(30);
    await plays(0, 20);
    deck.close();
    expect(saved).toEqual([739, 769]);
  });
});

test("when the player moves our jump elsewhere, it is not taken for one of the controls, which sound does not have", async () => {
  media.jumps.go = "late";
  const { deck, element, saved } = await goOn();
  await act(async () => void (element.currentTime = 0));
  await media.lands();
  deck.keep();
  expect(saved).toEqual([754]);
});

test("at double speed, word of a jump that comes a little late does not start it again", async () => {
  const { deck, element } = await goOn();
  element.playbackRate = 2;
  media.jumps.go = "late";
  deck.seek(100);
  await media.lands(103);
  expect(media.jumps.asked).toEqual([754, 100]);
});

test("a file that is shorter now starts at 0, and that is its place", async () => {
  media.jumps.go = "lost";
  const { deck, saved } = await goOn("audio", 600);
  await plays(0, 2);
  deck.keep();
  expect(media.jumps.asked).toEqual([]);
  expect(saved).toEqual([2]);
});

describe("jumps of the user", () => {
  test("quickly one after another add up, and only the last one counts", async () => {
    const { deck, element, saved } = await goOn();
    media.jumps.go = "late";
    [30, 30, -15].forEach(deck.skip);
    await media.fire(element, "timeupdate", "seeked");
    await media.lands();
    expect(media.jumps.asked).toEqual([754, 784, 814, 799]);
    expect(saved).toEqual([784, 814, 799]);
  });

  test("each may be asked once more", async () => {
    const { deck } = await goOn();
    media.jumps.go = "lost";
    deck.seek(100);
    await plays(754, 1);
    deck.seek(200);
    await plays(755, 1);
    expect(media.jumps.asked).toEqual([754, 100, 100, 200, 200]);
  });

  test("while it is paused keep the place until it plays", async () => {
    const { deck, saved } = await goOn();
    deck.pause();
    await flush();
    expect(saved).toEqual([754]);
    media.jumps.go = "lost";
    deck.skip(-15);
    media.jumps.go = "at once";
    deck.play();
    await plays(754, 0.25);
    deck.keep();
    expect(media.jumps.asked).toEqual([754, 739, 739]);
    expect(saved.at(-1)).toBe(739);
  });

  test("with the controls of a video win over one that has not arrived", async () => {
    media.jumps.go = "late";
    const { deck, element, saved } = await goOn("video");
    await act(async () => void (element.currentTime = 40));
    await media.lands();
    deck.keep();
    expect(media.jumps.asked).toEqual([754, 40]);
    expect(saved).toEqual([40]);
  });

  test("to a place that is not there yet are not taken for those of the controls", async () => {
    media.jumps.go = "lost";
    media.jumps.seekable = [[0, 5]];
    const { deck, element, saved } = await goOn("video");
    media.jumps.go = "late";
    await act(async () => void (element.currentTime = 5));
    await media.lands();
    deck.keep();
    expect(saved).toEqual([754]);
  });

  test("to the end, and Play after it begins again even when that jump is lost", async () => {
    const { deck, saved } = await goOn();
    deck.seek(3600);
    await media.ends();
    expect(saved.at(-1)).toBe(3600);
    media.jumps.go = "lost";
    deck.play();
    media.jumps.go = "at once";
    await media.goesTo(3600);
    expect(media.jumps.asked).toEqual([754, 3600, 0, 0]);
    deck.keep();
    expect(saved.at(-1)).toBe(0);
  });
});

describe("where the user stopped, when the player does not get there,", () => {
  test("is kept by a save while the first jump is under way", async () => {
    media.jumps.go = "lost";
    const { deck, saved } = await goOn();
    deck.keep();
    await plays(0, 20);
    deck.close();
    expect(saved).toEqual([754]);
  });

  test("is the newest place after another load, not that of the first one", async () => {
    const { deck, saved } = await goOn();
    await plays(754, 100);
    deck.giveWay();
    media.jumps.go = "lost";
    deck.play();
    await flush();
    await media.arrives();
    await plays(760, 20);
    deck.close();
    expect(saved.at(-1)).toBe(854);
  });

  test("goes when Play begins again after the end", async () => {
    media.jumps.go = "lost";
    const { deck, saved } = await goOn("audio", 780);
    deck.pause();
    media.jumps.go = "at once";
    deck.skip(30);
    deck.play();
    await plays(0, 300);
    deck.close();
    expect(saved.at(-1)).toBe(300);
  });

  test("goes when the file is shorter than that after another load", async () => {
    media.jumps.go = "lost";
    const { deck, saved } = await goOn();
    await plays(0, 20);
    deck.giveWay();
    media.jumps.go = "at once";
    deck.play();
    await flush();
    await media.arrives(600);
    await plays(20, 100);
    deck.close();
    expect(saved.at(-1)).toBe(120);
  });
});
