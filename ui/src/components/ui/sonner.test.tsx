import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { toast } from "sonner";
import i18n from "../../i18n";
import { Toaster } from "./sonner";

afterEach(() => i18n.changeLanguage("en"));

test("the labels of a toast are translated", async () => {
  await i18n.changeLanguage("es");
  render(<Toaster closeButton toastOptions={{ duration: 60_000 }} />);
  act(() => void toast("x"));
  expect(await screen.findByRole("button", { name: "Cerrar" })).toBeInTheDocument();
  expect(screen.getByRole("region", { name: /Notificaciones/ })).toBeInTheDocument();
});

test("a description takes the colour of the theme, because that of the library is dark in both", async () => {
  render(<Toaster />);
  toast("Marked as done", { description: "The name of the article" });
  const description = (await screen.findByText("The name of the article")).closest("[data-description]");
  expect(description).toHaveClass("text-muted-foreground!");
});
