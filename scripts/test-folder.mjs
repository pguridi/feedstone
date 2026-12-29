// The folder of a test of the scripts.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Makes a folder that goes with this test, also when it fails. */
export function testFolder(t) {
  const folder = mkdtempSync(join(tmpdir(), "feedstone-"));
  // Again if a process that is ending still writes there.
  t.after(() => rmSync(folder, { recursive: true, force: true, maxRetries: 10 }));
  return folder;
}
