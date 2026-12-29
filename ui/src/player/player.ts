import type { Api } from "@/api";
import { createStore } from "@/hooks/createStore";
import { isSame } from "@/hooks/isSame";
import { createDeck, type Deck, type DeckOptions, type DeckState } from "./deck";
import type { Media, Track } from "./tracks";

/** `track` is null while there is no bar. */
export type PlayerState = DeckState & {
  track: Track | null;
  /** Whether the last thing that played was this, and not a video that is still there. Without a track it says nothing. */
  isNewest: boolean;
};

/** In whole seconds. `length` is null while nobody knows it, or when it has none. */
export type PlayerTime = { second: number; length: number | null };

/** An episode that ends in less than this, in seconds, counts as heard. */
const REST = 30;

const isSameTrack = (a: Media, b: Media) =>
  a.articleId === b.articleId && (a.item === "episode" || b.item === "episode" ? a.item === b.item : a.hash === b.hash);

/** Tells Rust whether something plays: one call at a time, so that the newest state is the last one. */
function createReport(api: Api) {
  let told: boolean | undefined;
  let wanted = false;
  let isTelling = false;
  return async (isPlaying: boolean) => {
    wanted = isPlaying;
    if (isTelling) return;
    isTelling = true;
    while (told !== wanted) {
      told = wanted;
      await api.setPlaying(told).catch(() => {});
    }
    isTelling = false;
  };
}

type Place = Parameters<Api["savePosition"]>;

/**
 * Tells Rust the places one after the other, because it works on several at once, and an older one could end
 * as the last. While one is on its way, a newer place takes the turn of the notes and saves that it replaces.
 * One that never gets an answer stops all after it: with a time limit its late answer could overtake a newer one.
 */
function createPlaces(api: Api) {
  let waiting: { isNote: boolean; place: Place }[] = [];
  let isSending = false;
  return async (isNote: boolean, place: Place) => {
    waiting = waiting.filter((other) => !other.isNote && (isNote || other.place[0] !== place[0]));
    waiting.push({ isNote, place });
    if (isSending) return;
    isSending = true;
    for (let next; (next = waiting.shift()); ) {
      const sent = next.isNote ? api.notePosition(...next.place) : api.savePosition(...next.place);
      // The next place comes soon, and a message about each failure would only disturb.
      await sent.catch(() => {});
    }
    isSending = false;
  };
}

/**
 * Everything that plays in the app: one `<audio>` for the bar, and the videos of the open article.
 * It stands outside React, so that a second that goes by renders only what shows it.
 */
export function createPlayer(api: Api) {
  const audio = document.createElement("audio");
  audio.disableRemotePlayback = true;
  const state = createStore<PlayerState>({ track: null, isOn: false, isWaiting: false, failure: null, isNewest: false });
  const time = createStore<PlayerTime>({ second: 0, length: null });
  /** The speed that was chosen here. It holds also when it cannot be stored. */
  const chosenSpeed = createStore<number | null>(null);
  /** How far each episode was heard since the app started. The article on the screen may be older. */
  const heard = createStore<ReadonlyMap<string, number>>(new Map());
  const decks = new Set<Deck>();
  /** The one that started last. The media keys belong to it. */
  let newest: Deck | null = null;
  const setNewest = (next: Deck) => {
    newest = next;
    change({ isNewest: next === deck });
  };
  const tell = createReport(api);
  /** Tells whether anything plays. At the start this also replaces what was true before the page was loaded anew. */
  const report = () => void tell([...decks].some((deck) => deck.isOn()));

  function addDeck(element: HTMLMediaElement, options: Omit<DeckOptions, "api" | "onStart">) {
    const added: Deck = createDeck(element, {
      ...options,
      api,
      onChange: (next) => {
        options.onChange(next);
        report();
      },
      onStart: () => {
        for (const other of decks) if (other !== added) other.giveWay();
        setNewest(added);
      },
    });
    decks.add(added);
    return added;
  }

  const change = (values: Partial<PlayerState>) => {
    if (!isSame(state.get(), values)) state.set({ ...state.get(), ...values });
  };
  /** Where to go on with the episode in the bar. Null for other sounds, which have no place. */
  const placeOf = (second: number, length: number | null): Place | null => {
    const { track } = state.get();
    if (track?.item !== "episode") return null;
    return [track.articleId, length !== null && length - second < REST ? 0 : Math.floor(second)];
  };
  let noted: ReturnType<typeof placeOf> = null;
  const tellPlace = createPlaces(api);
  const deck = addDeck(audio, {
    onChange: change,
    onTime: (second, length) => {
      const next = { second: Math.floor(second), length: length && Number.isFinite(length) ? Math.floor(length) : null };
      if (!isSame(time.get(), next)) time.set(next);
    },
    onSave: (second, length) => {
      const place = placeOf(second, length);
      if (!place) return;
      heard.set(new Map(heard.get()).set(...place));
      void tellPlace(false, place);
    },
    onNote: (second, length) => {
      const place = placeOf(second, length);
      if (!place || (noted && isSame(noted, place))) return;
      noted = place;
      void tellPlace(true, place);
    },
  });

  const isCurrent = (media: Media) => {
    const { track } = state.get();
    return track !== null && isSameTrack(track, media);
  };

  return {
    state,
    time,
    heard,
    chosenSpeed,
    isCurrent,
    /** Plays from a second on. What is in the bar already goes on where it is. */
    play(track: Track, from: number) {
      if (isCurrent(track)) return deck.play();
      // Before the track changes, because it keeps the second of the old one.
      deck.giveWay();
      change({ track });
      deck.open(track, from);
    },
    toggle() {
      if (state.get().isOn) deck.pause();
      else deck.play();
    },
    resume: deck.play,
    pause: () => decks.forEach((each) => each.isOn() && each.pause()),
    seek: deck.seek,
    skip: deck.skip,
    keep: deck.keep,
    close() {
      deck.close();
      change({ track: null });
    },
    setSpeed(speed: number) {
      // A new source starts with the default one.
      audio.defaultPlaybackRate = speed;
      audio.playbackRate = speed;
    },
    report,
    /** Plays a video in its own element, until `leave`. */
    openVideo(element: HTMLVideoElement, media: Media, onChange: (state: DeckState) => void) {
      const video = addDeck(element, { onChange });
      video.open(media, 0);
      return {
        retry: video.play,
        leave: () => {
          video.leave();
          decks.delete(video);
          // The media keys go back to the bar. Nothing starts by itself.
          if (newest === video) setNewest(deck);
        },
      };
    },
  };
}

export type Player = ReturnType<typeof createPlayer>;
