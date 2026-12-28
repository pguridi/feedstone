import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { FeedInfo, Settings } from "../api";
import { createSampleApi } from "../api/sample";
import { feed } from "../home/testing";
import i18n from "../i18n";
import { SettingsContext } from "../settings/context";
import { FeedDetails } from "./FeedDetails";

afterEach(() => act(() => i18n.changeLanguage("en")));

async function show(changes: Partial<FeedInfo>, interval: Settings["interval"] = "automatic") {
  const settings = { ...(await createSampleApi().settings()), interval };
  const value = { settings, readingFailed: false, change: () => {}, reload: async () => {} };
  const { container } = render(<SettingsContext value={value}><FeedDetails feed={feed(changes)} /></SettingsContext>);
  return container;
}

test("only an interval that somebody chose is shown", async () => {
  expect(await show({ interval: "h3" })).toHaveTextContent(/^Every 3 hours$/);
  expect(await show({ interval: null }, "h3")).toHaveTextContent(/^Every 3 hours$/);
  expect(await show({ interval: "automatic" }, "h3")).toBeEmptyDOMElement();
  expect(await show({ interval: null })).toBeEmptyDOMElement();
});

test("a new choice shows before the store has answered with its minutes", async () => {
  expect(await show({ interval: "h12" })).toHaveTextContent(/^Every 12 hours$/);
});

test.each([
  ["en", /^Every hour.*Paused until Thursday(,| at)? 3:40\sPM, as the site asked$/],
  ["es", /^Cada hora.*En pausa hasta el jueves,? 15:40, como pidió el sitio$/],
  ["pt", /^A cada hora.*Em pausa até quinta-feira,? 15:40, como o site pediu$/],
] as const)("in %s, a paused feed says until when", async (language, text) => {
  await i18n.changeLanguage(language);
  // A Thursday, in the time zone of this computer.
  const pausedUntil = new Date(2026, 0, 1, 15, 40).toISOString();
  expect(await show({ interval: "h1", pausedUntil })).toHaveTextContent(text);
});

test("a pause without a usable time is left out", async () => {
  expect(await show({ interval: "h1", pausedUntil: "soon" })).toHaveTextContent(/^Every hour$/);
});

test("it has the domain and the failure, and never the full address", async () => {
  const container = await show({ site: "https://a.example/feed?token=secret", lastError: "timeout" });
  expect(screen.getByText("a.example")).toBeVisible();
  expect(container).toHaveTextContent(/took too long/);
  expect(container).not.toHaveTextContent("secret");
});
