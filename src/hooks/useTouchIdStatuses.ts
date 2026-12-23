import { useCallback, useEffect, useRef, useState } from "react";

import { api } from "../lib/api";
import type { TouchIdStatus } from "../lib/types";

/** Состояние Touch ID определяется системой, независимо от настроек интерфейса. */
export function useTouchIdStatuses(vaultIds: string[]) {
  const [statuses, setStatuses] = useState<Record<string, TouchIdStatus>>({});
  const latest = useRef(vaultIds);
  latest.current = vaultIds;
  const request = useRef(0);

  const refresh = useCallback(async () => {
    const token = ++request.current;
    const results = await Promise.all(
      latest.current.map(async (id) => {
        try {
          return [id, await api.touchIdStatus(id)] as const;
        } catch {
          return null;
        }
      }),
    );
    if (token === request.current) {
      setStatuses(Object.fromEntries(results.filter((item) => item !== null)));
    }
  }, []);

  useEffect(() => {
    void refresh();
    return () => {
      request.current++;
    };
  }, [vaultIds, refresh]);

  useEffect(() => {
    const onFocus = () => {
      if (latest.current.length && !document.hidden) void refresh();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onFocus);
    };
  }, [refresh]);

  return { statuses, refresh };
}
