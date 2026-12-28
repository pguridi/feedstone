import { afterEach, expect, test, vi } from "vitest";
import { domainOf, readTyped } from "./address";

// Only a name is sent to a directory of podcasts, and an address can hold a secret.
test.each([
  "example.com feed?key=SECRET", "example.com /feed?token=abc", "example.com /feed/SECRET", "example.com feed/SECRET",
  "192.168.1.5 /rss?key=abc", "192.168.1.5 rss", "localhost /secret", "localhost 8080 secret", "nas?token=abc",
  "nas token=abc", "my nas/feed/SECRET", "nas /feed", "example .com/SECRET", "https //example.com/x", "key=SECRET",
  "example.com #SECRET", "example.com user:SECRET", "feed 0123456789abcdef0123",
])("%j is an address with a mistake", (text) => {
  expect(readTyped(text)).toEqual({ is: "invalid" });
});

test.each(["Dr. House", "99% Invisible", "AC/DC, the story", "24/7 Wall St", "What If? The podcast", "Node.js Daily", "Tech & Co"])(
  "%j is a name", (text) => {
    expect(readTyped(text)).toEqual({ is: "name", name: text });
  });

// Chromium, which Windows uses, takes a space in a host and writes it as %20.
test.each(["dr.%20house", "dr. house"])("a host like %j is no domain", (hostname) => {
  vi.stubGlobal("URL", class { protocol = "https:"; hostname = hostname; });
  expect(domainOf("https://Dr. House")).toBeNull();
  expect(readTyped("Dr. House")).toEqual({ is: "name", name: "Dr. House" });
});
afterEach(() => vi.unstubAllGlobals());
