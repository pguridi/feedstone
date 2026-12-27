import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { afterEach } from "vitest";

// A busy computer can take longer than the default second.
configure({ asyncUtilTimeout: 10_000 });
afterEach(cleanup);
