import { useCallback, useState } from "react";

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

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      const list = await api.listVaults();
      setVaults(list);
      const loaded = await Promise.all(
        list
          .filter((vault) => !vault.locked)
          .map(async (vault) => {
            try {
              return [vault.id, await api.vaultSnapshot(vault.id)] as const;
            } catch {
              return null;
            }
          }),
      );
      setSnapshots(Object.fromEntries(loaded.filter((item) => item !== null)));
    } finally {
      setLoading(false);
    }
  }, []);

  const reload = useCallback(
    async (id: string) => {
      applySnapshot(await api.vaultSnapshot(id));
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
    async (id: string, password: string) => {
      applySnapshot(await api.unlockVault(id, password));
    },
    [applySnapshot],
  );

  const lock = useCallback(
    async (id: string) => {
      setVaultInfo(await api.lockVault(id));
    },
    [setVaultInfo],
  );

  const lockAll = useCallback(async () => {
    setVaults(await api.lockAllVaults());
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
