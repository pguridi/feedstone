import { screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { sampleApi } from "./api/sample";

test("a chosen theme stays when the system changes after the start", async () => {
  const system = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => system);
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  await sampleApi.saveSettings({ ...(await sampleApi.settings()), theme: "light", language: "es" });
  const root = document.createElement("div");
  root.id = "root";
  document.body.append(root);

  await import("./main");
  await screen.findByRole("heading", { name: "Inicio" });
  system.matches = true;
  system.dispatchEvent(new Event("change"));

  expect(document.documentElement).not.toHaveClass("dark");
});
