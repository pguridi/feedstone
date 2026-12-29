import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { toast } from "sonner";
import { afterAll, afterEach, vi } from "vitest";

// A busy computer can take longer than the default second.
configure({ asyncUtilTimeout: 10_000 });
afterEach(cleanup);
// A message that closes is removed 200 ms later, also when nothing shows it any more. Without a window by
// then, that is an error of the whole run.
afterAll(async () => {
  if (toast.getHistory().length === 0) return;
  vi.useRealTimers();
  await new Promise((resolve) => setTimeout(resolve, 300));
});
