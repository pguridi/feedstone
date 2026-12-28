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

test("only the interval that was chosen for this feed is shown", async () => {
  expect(await show({ interval: "h3" })).toHaveTextContent(/^Every 3 hours$/);
  expect(await show({ interval: null }, "h3")).toBeEmptyDOMElement();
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

test.each([
  ["en", "Private: on your own network", "Private feed"],
  ["es", "Privada: está en tu propia red", "Fuente privada"],
  ["pt", "Privada: está na sua própria rede", "Fonte privada"],
])("in %s, each feed that exports leave out says so", async (language, atHome, isPrivate) => {
  await i18n.changeLanguage(language);
  expect(await show({ atHome: true })).toHaveTextContent(new RegExp(`^${atHome}$`));
  expect(await show({ private: true })).toHaveTextContent(new RegExp(`^${isPrivate}$`));
  // It stays out also when it is not marked as private any more.
  expect(await show({ private: true, atHome: true })).toHaveTextContent(new RegExp(`^${atHome}$`));
});

test("a feed that fails and has no site shows its host, unless that is its name", async () => {
  expect(await show({ title: "News", host: "a.example", lastError: "timeout" })).toHaveTextContent(/^a\.example.*took too long/);
  expect(await show({ title: "News", host: "a.example" })).toBeEmptyDOMElement();
  expect(await show({ title: "b.example", host: "b.example", lastError: "timeout" })).not.toHaveTextContent("b.example");
});

test.each([
  ["en", "Not working since November 24, 2019"],
  ["es", "No funciona desde el 24 de noviembre de 2019"],
  ["pt", "Não funciona desde 24 de novembro de 2019"],
])("in %s, a stopped feed says since when, in place of why it fails", async (language, text) => {
  await i18n.changeLanguage(language);
  const stopped = { since: new Date(2019, 10, 24, 12).toISOString(), canLook: true, replacement: null };
  const container = await show({ title: "News", host: "a.example", lastError: "timeout", stopped });
  expect(container).toHaveTextContent(`a.example${text}`);
  expect(container).toHaveTextContent(new RegExp(`${text}$`));
});
