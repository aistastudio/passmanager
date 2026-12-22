import { useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import type { SyncConfigInfo, VaultInfo, VaultSyncStatus } from "../lib/types";

const CHECK_INTERVAL_MS = 60_000;

interface Options {
  enabled: boolean;
  config: SyncConfigInfo | null;
  vaults: VaultInfo[];
  paused: boolean;
  onChanged: (changed?: string[]) => Promise<void>;
}

/** Только чистая локальная база может автоматически принять новую ревизию. */
function canReceive(status: VaultSyncStatus, options: Options) {
  const local = options.vaults.find((vault) => vault.id === status.vaultId);
  const known = options.config?.vaults.find((vault) => vault.vaultId === status.vaultId);
  return (
    !!local &&
    !!known &&
    known.remoteId === status.remoteId &&
    status.remoteId !== null &&
    known.revision === status.revision &&
    !local.dirty &&
    !local.missing &&
    !known.localChanged &&
    !known.conflictCopy &&
    !status.localChanged &&
    !status.conflictCopy &&
    !status.lastCheckError &&
    status.revision !== null &&
    status.remoteRevision != null &&
    status.remoteRevision > status.revision
  );
}

/**
 * Запрос списка ревизий не блокирует работу с базой. Перед скачиванием
 * проверяем актуальные состояние окна и привязку. runningRef защищает
 * только ту базу, которая сейчас скачивается и перечитывается.
 */
export function useBackgroundSync(options: Options) {
  const latest = useRef(options);
  latest.current = options;
  const runningRef = useRef<string | null>(null);
  const checkingRef = useRef(false);
  const [checking, setChecking] = useState(false);
  const [running, setRunning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const request = useRef<() => void>(() => undefined);
  const serverUrl = options.config?.serverUrl;
  const userId = options.config?.account?.userId;
  const hasLinks = Boolean(options.config?.vaults.length);

  useEffect(() => {
    let disposed = false;
    const available = () => {
      const current = latest.current;
      return (
        !disposed &&
        current.enabled &&
        !current.paused &&
        current.config?.serverUrl === serverUrl &&
        current.config?.account?.userId === userId
      );
    };

    const check = async () => {
      if (!serverUrl || !userId || !available() || checkingRef.current || !navigator.onLine || document.hidden) return;
      checkingRef.current = true;
      setChecking(true);
      setError(null);
      try {
        const statuses = await api.syncCheckUpdates(serverUrl, userId);
        if (disposed) return;
        const checkError = statuses.find((status) => status.lastCheckError)?.lastCheckError;
        if (checkError) setError(checkError);
        for (const status of statuses) {
          if (
            !available() ||
            !canReceive(status, latest.current) ||
            status.remoteId === null ||
            status.revision === null
          )
            continue;
          runningRef.current = status.vaultId;
          setRunning(status.vaultId);
          // После запуска IPC неизвестный результат может означать, что файл
          // уже заменён. Даже если фон отключили, обновляем снимок до снятия блокировки.
          let changed = [status.vaultId];
          try {
            const result = await api.syncBackground(
              status.vaultId,
              serverUrl,
              userId,
              status.remoteId,
              status.revision,
            );
            if (!result?.lastError && result?.lastAction !== "pulled") changed = [];
          } catch (cause) {
            if (!disposed) setError(errorMessage(cause));
          }
          try {
            await latest.current.onChanged(changed);
          } catch (cause) {
            if (!disposed) setError(errorMessage(cause));
          } finally {
            runningRef.current = null;
            // После смены аккаунта эффект уже перевызван, но состояние блокировки
            // надо снять и в этом случае. При размонтировании React проигнорирует update.
            setRunning(null);
          }
        }
        if (!disposed) await latest.current.onChanged([]);
      } catch (cause) {
        if (!disposed) setError(errorMessage(cause));
      } finally {
        checkingRef.current = false;
        setChecking(false);
      }
    };
    request.current = () => void check();
    if (serverUrl && userId && hasLinks && options.enabled) {
      request.current();
      const trigger = () => request.current();
      window.addEventListener("focus", trigger);
      window.addEventListener("online", trigger);
      document.addEventListener("visibilitychange", trigger);
      const timer = window.setInterval(trigger, CHECK_INTERVAL_MS);
      return () => {
        disposed = true;
        window.clearInterval(timer);
        window.removeEventListener("focus", trigger);
        window.removeEventListener("online", trigger);
        document.removeEventListener("visibilitychange", trigger);
      };
    }
    return () => {
      disposed = true;
      request.current = () => undefined;
    };
  }, [serverUrl, userId, hasLinks, options.enabled]);

  // Пока пользователь редактировал запись, завершать скачивание запрещено.
  // После закрытия формы сразу проверяем актуальность снова.
  useEffect(() => {
    if (!options.paused) request.current();
  }, [options.paused]);

  return { runningRef, running, checking, error };
}
