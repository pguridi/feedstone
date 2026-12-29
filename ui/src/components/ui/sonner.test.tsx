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

test("a description takes the colour of the theme, because the library is not told which theme it is", async () => {
  render(<Toaster />);
  toast("Marked as done", { description: "The name of the article" });
  expect(await screen.findByText("The name of the article")).toHaveClass("text-muted-foreground!");
});

test("a message grows with the letters that the user chose, also its button", async () => {
  render(<Toaster />);
  toast("It is gone", { action: { label: "Undo", onClick() {} } });
  const button = await screen.findByRole("button", { name: "Undo" });
  expect(button).toHaveClass("text-xs!", "h-6!");
  expect(button.closest("li")).toHaveClass("text-[0.8125rem]!");
});
