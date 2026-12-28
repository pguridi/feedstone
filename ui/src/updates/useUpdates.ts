import { createContext, use, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { UpdateError, UpdateInfo } from "../api";
import { useApi } from "../api/context";

/** How the last thing went that the user asked for. */
type Progress =
  | { is: "idle" | "checking" | "up_to_date" | "restarting" }
  | { is: "failed"; error: UpdateError };

export type Updates = {
  /** Undefined until it is loaded. */
  info?: UpdateInfo;
  progress: Progress;
  check: () => void;
  /** Resolves only when it fails, because otherwise the app ends. */
  restart: () => Promise<void>;
};

/** Knows whether an update is ready, and does what the user asks about it. */
export function useStoredUpdates(): Updates {
  const api = useApi();
  const [info, setInfo] = useState<UpdateInfo>();
  const [progress, setProgress] = useState<Progress>({ is: "idle" });
  const isBusy = useRef(false);

  useEffect(() => {
    // Without an answer there is just nothing to show.
    const load = () => void api.updateInfo().then(setInfo, () => {});
    load();
    return api.onUpdateChanged(load);
  }, [api]);

  /** One request at a time: a second click changes nothing. */
  const run = useCallback(async (is: "checking" | "restarting", work: () => Promise<Progress>) => {
    if (isBusy.current) return;
    isBusy.current = true;
    setProgress({ is });
    setProgress(await work().catch((error: UpdateError): Progress => ({ is: "failed", error })));
    isBusy.current = false;
  }, []);

  const check = useCallback(
    () =>
      void run("checking", async () => {
        const found = await api.checkForUpdates();
        setInfo(found);
        return { is: found.ready ? "idle" : "up_to_date" };
      }),
    [api, run],
  );
  const restart = useCallback(
    () => run("restarting", () => api.restartToUpdate().then(() => ({ is: "idle" }))),
    [api, run],
  );
  useEffect(() => api.onCheckUpdatesChosen(check), [api, check]);

  return useMemo(() => ({ info, progress, check, restart }), [info, progress, check, restart]);
}

export const UpdatesContext = createContext<Updates>({
  progress: { is: "idle" },
  check: () => {},
  restart: async () => {},
});

export const useUpdates = () => use(UpdatesContext);
