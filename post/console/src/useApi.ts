import { useCallback, useEffect, useState } from "react";

export type Loaded<T> = {
  data?: T;
  error?: Error;
  loading: boolean;
  reload: () => void;
};

// useApi loads once on mount and again on reload(). Small on purpose: a data
// library can come when there is enough data to need one.
export function useApi<T>(load: () => Promise<T>): Loaded<T> {
  const [state, setState] = useState<{ data?: T; error?: Error; loading: boolean }>({
    loading: true,
  });
  const [tick, setTick] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: load is defined inline by callers; tick drives reloads
  useEffect(() => {
    let live = true;
    setState((s) => ({ ...s, loading: true }));
    load().then(
      (data) => live && setState({ data, loading: false }),
      (error: Error) => live && setState({ error, loading: false }),
    );
    return () => {
      live = false;
    };
  }, [tick]);
  const reload = useCallback(() => setTick((t) => t + 1), []);
  return { ...state, reload };
}
