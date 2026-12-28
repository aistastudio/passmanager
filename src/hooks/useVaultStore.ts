import { useCallback, useRef, useState } from "react";

import { api } from "../lib/api";
import type { VaultInfo, VaultSnapshot } from "../lib/types";

/**
 * Хранилище списка баз и их снимков (дерево групп + сводки записей).
 * Все мутации проходят через API и заканчиваются обновлением снимка.
 */
export function useVaultStore() {
  const [vaults, setVaults] = useState<VaultInfo[]>([]);
  const [snapshots, setSnapshots] = useState<Record<string, VaultSnapshot>>({});
  const [loading, setLoading] = useState(true);
  const epoch = useRef(0);

  const applySnapshot = useCallback((snapshot: VaultSnapshot) => {
    setSnapshots((current) => ({ ...current, [snapshot.vault.id]: snapshot }));
    setVaults((current) => {
      const exists = current.some((vault) => vault.id === snapshot.vault.id);
      return exists
        ? current.map((vault) => (vault.id === snapshot.vault.id ? snapshot.vault : vault))
        : [...current, snapshot.vault];
    });
  }, []);

  const setVaultInfo = useCallback((info: VaultInfo) => {
    setVaults((current) => {
      const exists = current.some((vault) => vault.id === info.id);
      return exists ? current.map((vault) => (vault.id === info.id ? info : vault)) : [...current, info];
    });
    if (info.locked) {
      setSnapshots((current) => {
        if (!(info.id in current)) return current;
        const next = { ...current };
        delete next[info.id];
        return next;
      });
    }
  }, []);

  const refresh = useCallback(async (changed?: string[], silent = false) => {
    const current = ++epoch.current;
    if (!silent) setLoading(true);
    try {
      const list = await api.listVaults();
      if (current !== epoch.current) return;
      setVaults(list);
      const loaded = await Promise.all(
        list
          .filter((vault) => !vault.locked && (!changed || changed.includes(vault.id)))
          .map(async (vault) => {
            try {
              return [vault.id, await api.vaultSnapshot(vault.id)] as const;
            } catch {
              return null;
            }
          }),
      );
      if (current !== epoch.current) return;
      const fresh = Object.fromEntries(loaded.filter((item) => item !== null));
      setSnapshots((previous) => {
        if (!changed) return fresh;
        const result = { ...fresh };
        for (const vault of list) {
          if (!vault.locked && !changed.includes(vault.id) && previous[vault.id]) result[vault.id] = previous[vault.id];
        }
        return result;
      });
      return fresh;
    } catch (cause) {
      // После замены KDBX нельзя показывать снимок предыдущей ревизии.
      if (current === epoch.current) {
        setSnapshots((previous) => {
          if (!changed) return {};
          const next = { ...previous };
          for (const id of changed) delete next[id];
          return next;
        });
      }
      throw cause;
    } finally {
      if (current === epoch.current) setLoading(false);
    }
  }, []);

  const reload = useCallback(
    async (id: string) => {
      const start = epoch.current;
      const snap = await api.vaultSnapshot(id);
      if (start === epoch.current) applySnapshot(snap);
    },
    [applySnapshot],
  );

  const addVaults = useCallback(async (paths: string[]): Promise<VaultInfo[]> => {
    const added: VaultInfo[] = [];
    for (const path of paths) {
      added.push(await api.addVault(path));
    }
    setVaults((current) => {
      const next = [...current];
      for (const info of added) {
        const index = next.findIndex((vault) => vault.id === info.id);
        if (index === -1) next.push(info);
        else next[index] = info;
      }
      return next;
    });
    return added;
  }, []);

  const removeVault = useCallback(async (id: string) => {
    setVaults(await api.removeVault(id));
    setSnapshots((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
  }, []);

  const unlock = useCallback(
    async (id: string, method: { password: string; keyFile?: string; osEpoch: number } | { epoch: string }, canApply: () => boolean) => {
      let opened: VaultSnapshot;
      if ("epoch" in method) {
        opened = await api.unlockVaultTouchId(id, method.epoch);
      } else {
        const { keyFile, osEpoch } = method;
        opened = osEpoch
          ? await api.unlockVault(id, method.password, keyFile, osEpoch)
          : keyFile ? await api.unlockVault(id, method.password, keyFile) : await api.unlockVault(id, method.password);
      }
      const { editorDraft, ...snapshot } = opened;
      if (canApply()) {
        epoch.current++;
        setLoading(false);
        applySnapshot(snapshot);
      }
      return editorDraft;
    },
    [applySnapshot],
  );

  const lock = useCallback(
    async (id: string, discardChanges = false) => {
      const info = await api.lockVault(id, discardChanges);
      epoch.current++;
      setLoading(false);
      setVaultInfo(info);
    },
    [setVaultInfo],
  );

  const lockAll = useCallback(async (discardChanges = false) => {
    setVaults(await api.lockAllVaults(discardChanges));
    epoch.current++;
    setLoading(false);
    setSnapshots({});
  }, []);

  return {
    vaults,
    snapshots,
    loading,
    refresh,
    reload,
    applySnapshot,
    setVaultInfo,
    addVaults,
    removeVault,
    unlock,
    lock,
    lockAll,
  };
}
