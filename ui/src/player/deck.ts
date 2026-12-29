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
  /** The same in between, often, for when the app ends before the next `onSave`. */
  onNote?: (second: number, length: number | null) => void;
};

/** In milliseconds: how often the second is kept while it plays. */
const SAVE_EVERY = 10_000;

/** In seconds: the element is where a jump goes when it is not further away than this. */
const NEAR = 2;

/** In milliseconds: how long it may be elsewhere after a jump before that is taken as the place. */
const PATIENCE = 3_000;

/**
 * One `<audio>` or `<video>` with what it plays. Rust reads for one source at a time, so a deck can be
 * replaced by another one: it then keeps its file and its second, and loads anew when it is wanted again.
 */
export function createDeck(element: HTMLMediaElement, { api, onChange, onStart, onTime, onSave, onNote }: DeckOptions) {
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
  /** Where it is, or where it will be after a jump. */
  let second = 0;
  /**
   * The jump to `second`, until the element is there. A player can lose one without a word, for example
   * while nothing is seekable, and then says 0: see also https://bugs.webkit.org/show_bug.cgi?id=201216.
   */
  let jump: { isRepeated: boolean; elsewhereSince: number | null } | null = null;
  /** Where the user stopped. The player may not get there, so nothing before it is saved until they jump. */
  let stoppedAt: number | null = null;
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
  function save(isNote = false) {
    if (!isNote) savedAt = Date.now();
    if (stoppedAt !== null && second < stoppedAt) return;
    // While it jumps, this second is only where it should go.
    if (!jump) stoppedAt = null;
    (isNote ? onNote : onSave)?.(second, length);
  }

  function goTo(to: number, isRepeated = false) {
    second = to;
    jump = { isRepeated, elsewhereSince: null };
    element.currentTime = to;
  }
  /** At a higher speed it can be further on before it says so. */
  const isNear = () =>
    element.currentTime >= second - NEAR && element.currentTime <= second + NEAR * Math.max(1, element.playbackRate);
  function canReach(to: number) {
    const { seekable } = element;
    for (let i = 0; i < seekable.length; i++) {
      if (seekable.start(i) - NEAR <= to && to <= seekable.end(i) + NEAR) return true;
    }
    return false;
  }
  /** Whether the element says where the user is. Asks once more for a jump that ended elsewhere. */
  function hasArrived() {
    if (!jump) return true;
    if (element.seeking) return false;
    if (!isNear()) {
      if (!jump.isRepeated && canReach(second)) {
        goTo(second, true);
        return false;
      }
      jump.elsewhereSince ??= Date.now();
      if (Math.abs(Date.now() - jump.elsewhereSince) < PATIENCE) return false;
    }
    jump = null;
    return true;
  }

  function sound() {
    // Then nothing would tell that it plays.
    if (!element.paused) return set({ isOn: true });
    const mine = wish;
    // After the end it begins again.
    if (stage === "ready" && length !== null && second >= length) {
      stoppedAt = null;
      goTo(0);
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
      if (stoppedAt !== null && stoppedAt >= length - 1) stoppedAt = null;
      jump = null;
      if (second > 0) {
        // A live stream has no such place. After another load, an older one can still hold.
        if (Number.isFinite(length)) stoppedAt ??= second;
        goTo(second);
      }
      tell();
    },
    timeupdate() {
      if (stage !== "ready" || !hasArrived()) return;
      second = element.currentTime;
      tell();
      // The clock can also be set back.
      if (!element.paused) save(Math.abs(Date.now() - savedAt) < SAVE_EVERY);
    },
    seeking() {
      // The controls of a video have jumped, and that counts more than ours. When the player cannot reach
      // the place of ours, it is ours that goes elsewhere.
      if (!element.controls || !element.seeking || (jump && (isNear() || !canReach(second)))) return;
      jump = null;
      stoppedAt = null;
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
      stoppedAt = null;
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
      stoppedAt = null;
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
      stoppedAt = null;
      second = Math.max(0, length !== null && Number.isFinite(length) ? Math.min(to, length) : to);
      if (stage === "ready") goTo(second);
      tell();
      save();
    },
    skip(by: number) {
      const isOnTheWay = jump !== null && stoppedAt !== null;
      deck.seek(second + by);
      // It has not been where the user stopped, so this only moves that place.
      if (isOnTheWay) stoppedAt = second;
    },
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
