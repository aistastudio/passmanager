import { useEffect, useState } from "react";

import { api } from "../lib/api";
import type { TotpCode } from "../lib/types";

/**
 * Код TOTP обновляется раз в секунду: секрет остаётся в бэкенде,
 * во фронтенд приходит только текущий код и время жизни.
 */
export function useTotp(vaultId: string | null, entryId: string | null, enabled: boolean) {
  const [code, setCode] = useState<TotpCode | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setCode(null);
    setError(null);
    if (!vaultId || !entryId || !enabled) return;

    let cancelled = false;
    const load = async () => {
      try {
        const next = await api.totpCode(vaultId, entryId);
        if (!cancelled) {
          setCode(next);
          setError(null);
        }
      } catch (cause) {
        if (!cancelled) {
          setCode(null);
          setError(cause instanceof Error ? cause.message : "Не удалось получить код");
        }
      }
    };

    void load();
    const timer = window.setInterval(() => void load(), 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [vaultId, entryId, enabled]);

  return { code, error };
}
