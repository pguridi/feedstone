import { afterEach, expect, test, vi } from "vitest";
import { sampleArticles, sampleFeeds } from "./sample-articles";
import { smallAddress } from "./small";

afterEach(() => vi.unstubAllGlobals());

test("inside the app a file has its address at Rust", () => {
  vi.stubGlobal("isTauri", true);
  const file = "0123456789abcdef".repeat(4);
  expect(smallAddress(file)).toBe(`feedstone-image://localhost/small/${file}`);
  // Whatever comes, it stays one part of the address.
  expect(smallAddress("../a?b#c")).toBe("feedstone-image://localhost/small/..%2Fa%3Fb%23c");
});

test("in a browser the samples draw themselves, each its own picture, without asking anybody", () => {
  const files = [...sampleFeeds.map(({ icon }) => icon), ...sampleArticles.map(({ thumbnail }) => thumbnail)].filter((file) => file !== null);
  const addresses = files.map(smallAddress);
  expect(new Set(addresses).size).toBe(files.length);
  for (const address of addresses) {
    expect(address).toMatch(/^data:image\/svg\+xml,/);
    const drawing = decodeURIComponent(address.slice(address.indexOf(",") + 1));
    expect(drawing).toMatch(/^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg" .*<\/svg>$/);
    expect(drawing).not.toMatch(/href|url\(|<image|<script|NaN|undefined/);
  }
});
