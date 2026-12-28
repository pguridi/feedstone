import { expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { createDeck, type Deck } from "./deck";
import { createPlayer } from "./player";

vi.mock("./deck", async (load) => {
  const real = await load<typeof import("./deck")>();
  return { ...real, createDeck: vi.fn(real.createDeck) };
});

test("a video that is gone is not kept", () => {
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
  const player = createPlayer(createSampleApi([]));
  const media = { articleId: "clip", item: 0, hash: "00000000" };
  const [first, second] = [1, 2].map(() => player.openVideo(document.createElement("video"), media, () => {}));
  const [, gone, stays] = vi.mocked(createDeck).mock.results.map(({ value }) => value as Deck);
  const asked = [vi.spyOn(gone!, "isOn"), vi.spyOn(stays!, "isOn")];
  first!.leave();
  asked.forEach((spy) => spy.mockClear());
  player.pause();
  expect(asked[0]).not.toHaveBeenCalled();
  expect(asked[1]).toHaveBeenCalled();
  second!.leave();
});
