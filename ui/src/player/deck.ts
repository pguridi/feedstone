import type { Api, ErrorCode } from "@/api";
import { toErrorCode } from "@/api/errors";
import { isSame } from "@/hooks/isSame";
import { mediaAddress } from "@/reader/blocks/address";
import { type Media, renewed } from "./tracks";

export type DeckState = {
  /** Whether the user wants to hear it now, also while it loads. */
  isOn: boolean;
  isWaiting: boolean;
  failure: ErrorCode | null;
};

const still: DeckState = { isOn: false, isWaiting: false, failure: null };

export type DeckOptions = {
  api: Api;
  onChange: (state: DeckState) => void;
  /** It starts to load, so that every other deck has to give way. */
  onStart: () => void;
  /** The second that is heard, and the length once it is known. */
  onTime?: (second: number, length: number | null) => void;
  /** Keeps the second for the next time. */
  onSave?: (second: number, length: number | null) => void;
};

/** In milliseconds: how often the second is kept while it plays. */
const SAVE_EVERY = 10_000;

/**
 * One `<audio>` or `<video>` with what it plays. Rust reads for one source at a time, so a deck can be
 * replaced by another one: it then keeps its file and its second, and loads anew when it is wanted again.
 */
export function createDeck(element: HTMLMediaElement, { api, onChange, onStart, onTime, onSave }: DeckOptions) {
  let state = still;
  let media: Media | null = null;
  /** The number of its last source. */
  let load: number | undefined;
  /**
   * "asked": waits for the number of a load. "opening": has a source, and its length is not known.
   * "replaced": what its element says counts no more.
   */
  let stage: "empty" | "asked" | "opening" | "ready" | "replaced" = "empty";
  /** The newest wish. An answer to an older one starts nothing. */
  let wish = 0;
  /** Where it is, or where it will start. */
  let second = 0;
  let length: number | null = null;
  let savedAt = 0;
  /** Whether a file that changed is loaded again without asking: once for each press of Play. */
  let mayRepeat = false;

  function set(change: Partial<DeckState>) {
    const next = { ...state, ...change };
    if (isSame(state, next)) return;
    state = next;
    onChange(state);
  }
  const stop = (failure = state.failure) => set({ isOn: false, isWaiting: false, failure });
  const tell = () => onTime?.(second, length);
  function save() {
    savedAt = Date.now();
    onSave?.(second, length);
  }

  function sound() {
    // Then nothing would tell that it plays.
    if (!element.paused) return set({ isOn: true });
    const mine = wish;
    // After the end it begins again.
    if (stage === "ready" && length !== null && second >= length) {
      second = 0;
      element.currentTime = 0;
      tell();
    }
    set({ isOn: true, isWaiting: true, failure: null });
    element.play().catch((error: unknown) => {
      // Any other reason also comes as an event, or is that something else was chosen.
      if (mine === wish && error instanceof DOMException && error.name === "NotAllowedError") stop();
    });
  }

  /** The address may have changed since the article was shown. */
  const lookAgain = (media: Media) =>
    api.openArticle(media.articleId, false).then((article) => renewed(media, article), () => media);

  /** Gives the element a new source, at the same second. */
  async function start(known: Media, isAgain: boolean, isOn = true) {
    const mine = ++wish;
    stage = "asked";
    element.pause();
    set({ isOn, isWaiting: isOn, failure: null });
    onStart();
    try {
      const fresh = isAgain ? await lookAgain(known) : known;
      if (mine !== wish) return;
      const number = await api.nextMediaLoad();
      if (mine !== wish) return;
      media = fresh;
      load = number;
      stage = "opening";
      element.src = mediaAddress(number, fresh);
      if (state.isOn) sound();
    } catch (error) {
      if (mine === wish) stop(toErrorCode(error));
    }
  }

  async function fail(failed: Media) {
    const mine = wish;
    // It may be closed before it loads again.
    deck.keep();
    const { articleId, item, hash } = failed;
    const code = await api.mediaProblem(articleId, String(item), hash).catch(() => null);
    if (mine !== wish) return;
    if (code === "changed" && mayRepeat) {
      mayRepeat = false;
      return start(failed, true, state.isOn);
    }
    stop(code ?? "unknown");
  }

  const isLive = () => stage === "opening" || stage === "ready";
  const events = {
    durationchange() {
      if (stage !== "ready") return;
      length = element.duration;
      tell();
    },
    loadedmetadata() {
      if (stage !== "opening") return;
      stage = "ready";
      length = element.duration;
      savedAt = Date.now();
      // The file can be shorter now.
      if (second >= length - 1) second = 0;
      if (second > 0) element.currentTime = second;
      tell();
    },
    timeupdate() {
      if (stage !== "ready") return;
      second = element.currentTime;
      tell();
      // The clock can also be set back.
      if (!element.paused && Math.abs(Date.now() - savedAt) >= SAVE_EVERY) save();
    },
    // The controls of a video, the system and headphones can also do these two.
    play() {
      // It can come late, when it is paused again or another deck took over.
      if (element.paused) return;
      if (stage === "replaced" && media) {
        mayRepeat = true;
        void start(media, true);
      } else if (isLive()) set({ isOn: true });
    },
    pause() {
      if (!isLive() || !element.paused) return;
      stop();
      deck.keep();
    },
    playing() {
      if (isLive()) set({ isWaiting: false });
    },
    waiting() {
      if (isLive() && !element.paused) set({ isWaiting: true });
    },
    ended() {
      if (stage !== "ready") return;
      stop();
      save();
    },
    error() {
      if (isLive() && media) void fail(media);
    },
  };
  for (const [name, run] of Object.entries(events)) element.addEventListener(name, run);

  const deck = {
    isOn: () => state.isOn,
    /** Plays another file from a second on. */
    open(next: Media, from: number) {
      media = next;
      second = from;
      length = null;
      mayRepeat = true;
      tell();
      void start(next, false);
    },
    play() {
      if (!media) return;
      mayRepeat = true;
      if (state.failure !== null || stage === "replaced") void start(media, true);
      else if (stage === "asked") set({ isOn: true, isWaiting: true });
      else sound();
    },
    pause() {
      stop();
      if (isLive()) element.pause();
    },
    seek(to: number) {
      if (!media) return;
      second = Math.max(0, length !== null && Number.isFinite(length) ? Math.min(to, length) : to);
      if (stage === "ready") element.currentTime = second;
      tell();
      save();
    },
    skip: (by: number) => deck.seek(second + by),
    /** Another deck plays now. */
    giveWay() {
      if (stage === "empty" || stage === "replaced") return;
      deck.keep();
      wish++;
      stage = "replaced";
      element.pause();
      stop();
    },
    /** Keeps the second, when the page goes. */
    keep() {
      if (stage === "ready") save();
    },
    close() {
      if (stage === "empty") return;
      deck.keep();
      wish++;
      stage = "empty";
      media = null;
      element.pause();
      element.removeAttribute("src");
      element.load();
      if (load !== undefined) void api.closeMedia(load).catch(() => {});
      load = undefined;
      set(still);
    },
    /** For `<video>`, whose element goes away. */
    leave() {
      deck.close();
      for (const [name, run] of Object.entries(events)) element.removeEventListener(name, run);
    },
  };
  return deck;
}

export type Deck = ReturnType<typeof createDeck>;
