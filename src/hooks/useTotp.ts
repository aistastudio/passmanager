import { backendMessage } from "../../i18n/messages";
import { t } from "../i18n";
import { useEffect, useState } from "react";

import { api } from "../lib/api";
import type { TotpCode } from "../lib/types";

/**
 * Раз в секунду запрашиваем текущий код и время жизни для выбранного доступа.
 */
export function useTotp(vaultId: string | null, entryId: string | null, enabled: boolean, accessId?: string) {
  const [code, setCode] = useState<TotpCode | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setCode(null);
    setError(null);
    if (!vaultId || !entryId || !enabled) return;

    let cancelled = false;
    const load = async () => {
      try {
        const next = await api.totpCode(vaultId, entryId, accessId);
        if (!cancelled) {
          setCode(next);
          setError(null);
        }
      } catch (cause) {
        if (!cancelled) {
          setCode(null);
          setError(cause instanceof Error ? backendMessage(cause.message) : t("Не удалось получить код"));
        }
      }
    };

    void load();
    const timer = window.setInterval(() => void load(), 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [vaultId, entryId, enabled, accessId]);

  return { code, error };
}
