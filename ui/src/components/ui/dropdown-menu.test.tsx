import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { SurfaceContext } from "../surface";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger,
} from "./dropdown-menu";

test("a menu and the one inside it have the colours of where they open, and fit in the window", async () => {
  render(
    <SurfaceContext value={{ className: "dark", style: { colorScheme: "dark" } }}>
      <DropdownMenu open>
        <DropdownMenuTrigger />
        <DropdownMenuContent>
          <DropdownMenuSub open>
            <DropdownMenuSubTrigger />
            <DropdownMenuSubContent />
          </DropdownMenuSub>
        </DropdownMenuContent>
      </DropdownMenu>
    </SurfaceContext>,
  );
  const menus = await screen.findAllByRole("menu", { hidden: true });
  expect(menus).toHaveLength(2);
  for (const menu of menus) {
    expect(menu).toHaveClass("dark", "max-w-(--radix-dropdown-menu-content-available-width)");
    expect(menu).toHaveStyle({ colorScheme: "dark" });
  }
});
