import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import type { AttemptResult } from "./chatModel";
import type { RunEvent, RunSnapshot } from "./model";

type RunActivity = { snapshot: RunSnapshot; events: RunEvent[]; results: AttemptResult[] };

export function useRunActivity(runId: string, watch: boolean, version?: string) {
  const [activity, setActivity] = useState<RunActivity | null>(null);
  const [error, setError] = useState<string | null>(null);
  const loaded = useRef<RunActivity | null>(null);
  const pending = useRef<Promise<void> | null>(null);
  const generation = useRef(0);

  useEffect(() => {
    loaded.current = null;
    pending.current = null;
    setActivity(null);
    setError(null);
    return () => { generation.current += 1; };
  }, [runId]);

  const refresh = useCallback((forceSnapshot = true) => {
    if (pending.current) return pending.current;
    const currentGeneration = generation.current;
    const load = async () => {
      try {
        const previous = loaded.current;
        const cursor = previous?.events.at(-1)?.sequence ?? 0;
        const events = await api.events(runId, cursor);
        if (!events.length && previous && !forceSnapshot) return;
        const [snapshot, results] = await Promise.all([api.snapshot(runId), api.attemptResults(runId)]);
        if (currentGeneration !== generation.current) return;
        const next = { snapshot, results, events: [...(previous?.events ?? []), ...events.filter((event) => event.sequence > cursor)] };
        loaded.current = next;
        setActivity(next);
        setError(null);
      } catch (reason) {
        if (currentGeneration === generation.current) setError(String(reason));
      } finally {
        if (currentGeneration === generation.current) pending.current = null;
      }
    };
    pending.current = load();
    return pending.current;
  }, [runId]);

  useEffect(() => {
    // A terminal signal may arrive during another refresh. Read once more after it.
    let stopped = false;
    void (async () => {
      await pending.current;
      if (!stopped) await refresh();
    })();
    return () => { stopped = true; };
  }, [refresh, version]);

  useEffect(() => {
    if (!watch) return;
    const timer = window.setInterval(() => void refresh(false), 1000);
    return () => window.clearInterval(timer);
  }, [refresh, watch]);

  return { activity, error, refresh };
}
