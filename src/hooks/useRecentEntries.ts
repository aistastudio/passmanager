import { useCallback, useEffect, useState } from "react";
import type { VaultSnapshot } from "../lib/types";

interface RecentEntry {
  vaultId: string;
  entryId: string;
}

// Номера доступов могут измениться при редактировании. Запоминаем только UUID записи
// и базу текущего сеанса, названия всегда берём из открытого снимка.
export function useRecentEntries(snapshots: Record<string, VaultSnapshot>, viewing: boolean) {
  const [recent, setRecent] = useState<RecentEntry[]>([]);
  // При навигации по разделу не перемещаем строку под курсором.
  const [order, setOrder] = useState<RecentEntry[]>([]);
  useEffect(() => {
    if (!viewing) setOrder(recent);
    else setOrder((previous) => previous.filter((row) => snapshots[row.vaultId]));
  }, [recent, viewing, snapshots]);
  useEffect(() => {
    setRecent((previous) => {
      const remaining = previous.filter(({ vaultId, entryId }) =>
        snapshots[vaultId]?.entries.some((entry) => entry.id === entryId),
      );
      return remaining.length === previous.length ? previous : remaining;
    });
  }, [snapshots]);
  const remember = useCallback((vaultId: string, entryId: string) => {
    setRecent((previous) => {
      if (previous[0]?.vaultId === vaultId && previous[0]?.entryId === entryId) return previous;
      return [
        { vaultId, entryId },
        ...previous.filter((item) => item.vaultId !== vaultId || item.entryId !== entryId),
      ].slice(0, 20);
    });
  }, []);
  return { recent: viewing ? order : recent, remember };
}
