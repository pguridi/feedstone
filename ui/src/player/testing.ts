import { act } from "@testing-library/react";

type Fake = { paused: boolean; time: number; length: number };

/**
 * Gives every `<audio>` and `<video>` of a test a player without sound, because jsdom has none. It does
 * what a real one does by itself, and `arrives`, `goesTo` and `fails` are what comes from outside.
 */
export function fakeMedia() {
  const fakes = new WeakMap<Element, Fake>();
  /** Every address that a player got, in order. */
  const sources: { element: HTMLMediaElement; url: string }[] = [];
  const fake = (element: Element) => {
    if (!fakes.has(element)) fakes.set(element, { paused: true, time: 0, length: NaN });
    return fakes.get(element)!;
  };
  const send = (element: Element, events: string[]) => events.forEach((event) => void element.dispatchEvent(new Event(event)));
  const fire = (element: Element, ...events: string[]) => act(async () => send(element, events));
  /** Real players tell what happened a little later. */
  const tell = (element: Element, ...events: string[]) => queueMicrotask(() => act(() => send(element, events)));
  const empty = (element: Element) => fakes.set(element, { paused: true, time: 0, length: NaN });

  const property = (name: string, get: (this: HTMLMediaElement) => unknown, set?: (this: HTMLMediaElement, value: never) => void) =>
    Object.defineProperty(HTMLMediaElement.prototype, name, { configurable: true, get, set });
  property("paused", function () { return fake(this).paused; });
  property("duration", function () { return fake(this).length; });
  property("currentTime", function () { return fake(this).time; }, function (value: number) {
    fake(this).time = value;
    tell(this, "timeupdate", "seeked");
  });
  property("src", function () { return this.getAttribute("src") ?? ""; }, function (url: string) {
    this.setAttribute("src", url);
    empty(this);
    sources.push({ element: this, url });
  });
  // Not spies, because the page goes after those are taken back.
  const method = (name: "load" | "play" | "pause", value: (this: HTMLMediaElement) => unknown) =>
    Object.defineProperty(HTMLMediaElement.prototype, name, { configurable: true, value });
  method("load", function () {
    empty(this);
  });
  method("play", async function () {
    if (!fake(this).paused) return;
    fake(this).paused = false;
    tell(this, "play", ...(Number.isNaN(fake(this).length) ? [] : ["playing"]));
  });
  method("pause", function () {
    if (fake(this).paused) return;
    fake(this).paused = true;
    tell(this, "timeupdate", "pause");
  });

  const newest = () => sources.at(-1)!.element;
  return {
    sources,
    urls: () => sources.map(({ url }) => url),
    newest,
    isPlaying: (element = newest()) => !fake(element).paused,
    /** The beginning of the file is there. */
    arrives: (length = 3600, element = newest()) => {
      fake(element).length = length;
      return fire(element, "durationchange", "loadedmetadata", ...(fake(element).paused ? [] : ["playing"]));
    },
    /** It has played up to here. */
    goesTo: (seconds: number, element = newest()) => {
      fake(element).time = seconds;
      return fire(element, "timeupdate");
    },
    ends: (element = newest()) => {
      Object.assign(fake(element), { time: fake(element).length, paused: true });
      return fire(element, "timeupdate", "pause", "ended");
    },
    fails: (element = newest()) => fire(element, "error"),
    fire,
  };
}
