import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type FormEvent } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { FolderOutput, Lock, LockOpen, Save } from "lucide-react";

import { CloudDialog, describeSync } from "./components/CloudDialog";
import { EntryDetail } from "./components/EntryDetail";
import { EntryEditor, type EditorDraft, type EditorState } from "./components/EntryEditor";
import { EntryList, type ListItem } from "./components/EntryList";
import { NewVaultDialog } from "./components/NewVaultDialog";
import { Sidebar, type View } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { TotpGenerator } from "./components/TotpGenerator";
import { UnlockPanel } from "./components/UnlockPanel";
import { Welcome } from "./components/Welcome";
import { Button } from "./components/ui/Button";
import { ConfirmDialog, Dialog } from "./components/ui/Dialog";
import { Field, Input } from "./components/ui/Input";
import { ToastProvider, useToast } from "./components/ui/Toast";
import { useTheme } from "./hooks/useTheme";
import { useVaultStore } from "./hooks/useVaultStore";
import { api, dialogs, isMock } from "./lib/api";
import { errorMessage } from "./lib/errors";
import { isAppError } from "./lib/format";
import type {
  EntryDetail as EntryDetailDto,
  EntryInput,
  GroupDto,
  SearchHit,
  SyncConfigInfo,
  VaultInfo,
  VaultSyncStatus,
} from "./lib/types";

/** Автоблокировка открытых баз при бездействии. */
const IDLE_LOCK_MS = 10 * 60 * 1000;
/** Через сколько секунд очищается буфер обмена после копирования секрета. */
const CLIPBOARD_CLEAR_SECS = 20;

const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

interface ConfirmState {
  title: string;
  description: string;
  confirmLabel: string;
  destructive?: boolean;
  action: () => Promise<void> | void;
}

type GroupDialogState = { mode: "create"; parentId: string } | { mode: "rename"; groupId: string };

function findGroup(group: GroupDto, id: string): GroupDto | null {
  if (group.id === id) return group;
  for (const child of group.children) {
    const found = findGroup(child, id);
    if (found) return found;
  }
  return null;
}

function collectGroupIds(group: GroupDto, id: string, out = new Set<string>()): Set<string> {
  if (group.id === id) {
    out.add(group.id);
    for (const child of group.children) collectGroupIds(child, child.id, out);
    return out;
  }
  for (const child of group.children) collectGroupIds(child, id, out);
  return out;
}

/** Идентификаторы группы корзины и всех её подгрупп. */
function recycleBinIds(group: GroupDto): Set<string> {
  const ids = new Set<string>();
  const collect = (node: GroupDto) => {
    ids.add(node.id);
    for (const child of node.children) collect(child);
  };
  const visit = (node: GroupDto) => {
    if (node.isRecycleBin) collect(node);
    else for (const child of node.children) visit(child);
  };
  visit(group);
  return ids;
}

function byTitle(a: ListItem, b: ListItem): number {
  return (a.entry.title || "").localeCompare(b.entry.title || "", "ru");
}

export default function App() {
  // При блокировке размонтируем всё дерево с секретами до завершения IPC.
  const [session, setSession] = useState(0);
  const [blocking, setBlocking] = useState(false);
  const [failed, setFailed] = useState(false);
  const pending = useRef<EditorDraft | null>(null);
  const seal = useCallback(async (draft: EditorDraft | null) => {
    pending.current = draft;
    setSession((previous) => previous + 1);
    setBlocking(true);
    setFailed(false);
    try {
      await api.idleLock(draft?.state.vaultId, draft ? JSON.stringify(draft) : undefined);
      pending.current = null;
      setBlocking(false);
    } catch {
      setFailed(true);
    }
  }, []);
  if (blocking)
    return (
      <main className="grid h-full place-content-center gap-3 text-center" role="status">
        {failed ? (
          <>
            Не удалось защитить черновик. Доступ к записям приостановлен.
            <Button onClick={() => void seal(pending.current)}>Повторить блокировку</Button>
          </>
        ) : (
          "Блокировка баз…"
        )}
      </main>
    );
  return (
    <ToastProvider key={session}>
      <AppShell onIdle={seal} />
    </ToastProvider>
  );
}

function AppShell({ onIdle }: { onIdle: (draft: EditorDraft | null) => void }) {
  const draftRef = useRef<EditorDraft | null>(null);
  const [restored, setRestored] = useState<EditorDraft | null>(null);
  const {
    vaults,
    snapshots,
    loading,
    refresh,
    reload,
    applySnapshot,
    setVaultInfo,
    removeVault,
    unlock,
    lock,
    lockAll,
  } = useVaultStore();
  const toast = useToast();
  const { theme, cycle } = useTheme();
  const searchRef = useRef<HTMLInputElement>(null);
  const initialized = useRef(false);

  const [view, setView] = useState<View>({ kind: "welcome" });
  const [groupId, setGroupId] = useState<string | null>(null);
  const [selection, setSelection] = useState<{ vaultId: string; entryId: string } | null>(null);
  const [detail, setDetail] = useState<EntryDetailDto | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [searching, setSearching] = useState(false);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [groupDialog, setGroupDialog] = useState<GroupDialogState | null>(null);
  const [groupName, setGroupName] = useState("");
  const [confirm, setConfirm] = useState<ConfirmState | null>(null);
  const [confirmBusy, setConfirmBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [totpOpen, setTotpOpen] = useState(false);
  const [newVaultOpen, setNewVaultOpen] = useState(false);

  const notifyError = useCallback(
    (title: string, cause: unknown) => {
      toast.push({ variant: "error", title, description: errorMessage(cause) });
    },
    [toast],
  );

  // --- Облачная синхронизация -----------------------------------------------

  const [syncConfig, setSyncConfig] = useState<SyncConfigInfo | null>(null);
  const [cloudOpen, setCloudOpen] = useState(false);

  const syncRequest = useRef(0);
  const refreshSync = useCallback(async () => {
    const request = ++syncRequest.current;
    try {
      const config = await api.syncConfig();
      if (request === syncRequest.current) setSyncConfig(config);
    } catch {
      // Состояние синхронизации не мешает работе с базами.
    }
  }, []);

  useEffect(() => {
    void refreshSync();
  }, [refreshSync]);

  /** Перечитывает базы и состояние синхронизации после операций с облаком. */
  const afterSyncChange = useCallback(
    async (changed: string[] = []) => {
      if (changed.length) {
        setSelection((current) =>
          current && (changed.includes("*") || changed.includes(current.vaultId)) ? null : current,
        );
        await refresh(changed.includes("*") ? undefined : changed);
        if (changed.length === 1 && changed[0] !== "*") {
          setView((current) => (current.kind === "welcome" ? { kind: "vault", id: changed[0] } : current));
        }
      }
      await refreshSync();
    },
    [refresh, refreshSync],
  );

  const syncByVault = useMemo(() => {
    const map: Record<string, VaultSyncStatus> = {};
    for (const status of syncConfig?.vaults ?? []) map[status.vaultId] = status;
    return map;
  }, [syncConfig]);

  const linkedVaults = useMemo(() => new Set(Object.keys(syncByVault)), [syncByVault]);

  const syncVault = useCallback(
    async (id: string) => {
      try {
        const status = await api.syncNow(id);
        await afterSyncChange(status.lastAction === "pulled" || status.lastAction === "merged" ? [id] : []);
        toast.push({
          variant: status.lastAction === "keptBoth" || status.lastAction === "skipped" ? "info" : "success",
          title: "Синхронизация",
          description: describeSync(status),
        });
      } catch (cause) {
        await afterSyncChange().catch(() => undefined);
        notifyError("Не удалось синхронизировать базу", cause);
      }
    },
    [afterSyncChange, toast, notifyError],
  );

  // --- Загрузка и выбор базы -------------------------------------------------

  useEffect(() => {
    void (async () => {
      try {
        await refresh();
      } catch (cause) {
        notifyError("Не удалось загрузить список баз", cause);
      }
    })();
  }, [refresh, notifyError]);

  useEffect(() => {
    if (initialized.current || loading) return;
    initialized.current = true;
    if (vaults.length === 0) setView({ kind: "welcome" });
    else if (vaults.some((vault) => !vault.locked)) setView({ kind: "all" });
    else setView({ kind: "vault", id: vaults[0].id });
  }, [loading, vaults]);

  useEffect(() => {
    if (view.kind !== "vault") return;
    if (vaults.some((vault) => vault.id === view.id)) return;
    setView(vaults.length > 0 ? { kind: "all" } : { kind: "welcome" });
    setGroupId(null);
  }, [view, vaults]);

  useEffect(() => {
    if (!selection) return;
    const vault = vaults.find((item) => item.id === selection.vaultId);
    if (!vault || vault.locked) {
      setSelection(null);
      setDetail(null);
    }
  }, [vaults, selection]);

  const activeVault: VaultInfo | undefined =
    view.kind === "vault" ? vaults.find((vault) => vault.id === view.id) : undefined;
  const activeSnapshot = view.kind === "vault" ? snapshots[view.id] : undefined;
  const anyUnlocked = vaults.some((vault) => !vault.locked);
  const anyDirty = vaults.some((vault) => !vault.locked && vault.dirty);

  const clearSelection = useCallback(() => {
    setSelection(null);
    setDetail(null);
    setDetailLoading(false);
  }, []);

  const selectVault = useCallback((id: string) => {
    clearSelection();
    setView({ kind: "vault", id });
    setGroupId(null);
    setQuery("");
  }, []);

  const selectAll = useCallback(() => {
    clearSelection();
    setView({ kind: "all" });
    setGroupId(null);
    setQuery("");
  }, []);

  // --- Поиск по всем открытым базам -------------------------------------------

  useEffect(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      setHits([]);
      setSearching(false);
      return;
    }

    let stale = false;
    setHits([]);
    setSearching(true);
    const timer = window.setTimeout(() => {
      void (async () => {
        try {
          const found = await api.searchEntries(trimmed);
          if (!stale) setHits(found);
        } catch (cause) {
          if (!stale) notifyError("Поиск не удался", cause);
        } finally {
          if (!stale) setSearching(false);
        }
      })();
    }, 150);

    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [query, notifyError, snapshots]);

  // --- Список записей ----------------------------------------------------------

  const items = useMemo<ListItem[]>(() => {
    if (query.trim()) {
      return hits
        .filter((hit) => {
          const snapshot = snapshots[hit.vaultId];
          return snapshot?.entries.some((entry) => entry.id === hit.entry.id);
        })
        .map((hit) => ({ vaultId: hit.vaultId, vaultName: hit.vaultName, entry: hit.entry }));
    }
    if (view.kind === "vault") {
      const snapshot = snapshots[view.id];
      if (!snapshot) return [];
      const ids = groupId ? collectGroupIds(snapshot.root, groupId) : null;
      const bin = recycleBinIds(snapshot.root);
      return snapshot.entries
        .filter((entry) => (ids ? ids.has(entry.groupId) : !bin.has(entry.groupId)))
        .map((entry) => ({ vaultId: view.id, vaultName: snapshot.vault.name, entry }))
        .sort(byTitle);
    }
    if (view.kind === "all") {
      return Object.values(snapshots)
        .flatMap((snapshot) => {
          const bin = recycleBinIds(snapshot.root);
          return snapshot.entries
            .filter((entry) => !bin.has(entry.groupId))
            .map((entry) => ({
              vaultId: snapshot.vault.id,
              vaultName: snapshot.vault.name,
              entry,
            }));
        })
        .sort(byTitle);
    }
    return [];
  }, [query, hits, view, snapshots, groupId]);

  const scopeTitle = useMemo(() => {
    if (query.trim()) return hits.length >= 300 ? "Первые 300 совпадений" : "Результаты поиска";
    if (view.kind === "all") return "Все базы";
    if (view.kind === "vault") {
      if (!activeSnapshot) return "База";
      if (!groupId) return activeSnapshot.vault.name;
      return findGroup(activeSnapshot.root, groupId)?.name ?? activeSnapshot.vault.name;
    }
    return "";
  }, [query, hits.length, view, activeSnapshot, groupId]);

  const selectEntry = useCallback((item: ListItem) => {
    setDetail(null);
    setSelection({ vaultId: item.vaultId, entryId: item.entry.id });
  }, []);

  useEffect(() => {
    if (!selection) {
      setDetail(null);
      setDetailLoading(false);
      return;
    }

    let cancelled = false;
    setDetailLoading(true);
    void (async () => {
      try {
        const next = await api.entryDetail(selection.vaultId, selection.entryId);
        if (!cancelled) setDetail(next);
      } catch (cause) {
        if (!cancelled) {
          setDetail(null);
          notifyError("Не удалось загрузить запись", cause);
        }
      } finally {
        if (!cancelled) setDetailLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [selection, notifyError]);

  useEffect(() => {
    if (isMock) return;
    let unlisten: (() => void) | undefined;

    void listen("close-requested", () => {
      setConfirm({
        title: "Закрыть приложение?",
        description: "В открытых базах есть несохранённые изменения. При закрытии они будут потеряны.",
        confirmLabel: "Закрыть без сохранения",
        destructive: true,
        action: () => api.quit(),
      });
    })
      .then((stop) => {
        unlisten = stop;
      })
      .catch(() => {
        // Событие не доставлено — окно просто закроется как обычно.
      });

    return () => unlisten?.();
  }, []);

  // --- Базы --------------------------------------------------------------------

  const addPaths = useCallback(
    async (paths: string[]) => {
      const added: VaultInfo[] = [];
      for (const path of paths) {
        try {
          added.push(await api.addVault(path));
        } catch (cause) {
          notifyError(`Не удалось добавить ${path.split("/").pop() ?? path}`, cause);
        }
      }
      if (added.length === 0) return;

      await refresh();
      selectVault(added[0].id);
      toast.push({
        variant: "success",
        title: added.length === 1 ? "База добавлена" : `Добавлено баз: ${added.length}`,
      });
    },
    [refresh, selectVault, toast, notifyError],
  );

  const addVaults = useCallback(async () => {
    try {
      await addPaths(await dialogs.pickVaultFiles());
    } catch (cause) {
      notifyError("Не удалось выбрать файл", cause);
    }
  }, [addPaths, notifyError]);

  useEffect(() => {
    if (isMock) return;
    let unlisten: (() => void) | undefined;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type !== "drop") return;
        const paths = event.payload.paths.filter((path) => path.toLowerCase().endsWith(".kdbx"));
        if (paths.length > 0) void addPaths(paths);
      })
      .then((stop) => {
        unlisten = stop;
      })
      .catch(() => {
        // Перетаскивание не поддерживается — ничего не делаем.
      });

    return () => unlisten?.();
  }, [addPaths]);

  const createVault = useCallback(
    async (name: string, password: string): Promise<string | null> => {
      try {
        const path = await dialogs.pickSavePath(`${name}.kdbx`, true);
        // Пользователь передумал выбирать файл — диалог остаётся открытым.
        if (!path) return null;

        const snapshot = await api.createVault(path, password, name);
        applySnapshot(snapshot);
        setView({ kind: "vault", id: snapshot.vault.id });
        setGroupId(null);
        setSelection(null);
        setDetail(null);
        setQuery("");
        setNewVaultOpen(false);
        toast.push({ variant: "success", title: "База создана", description: snapshot.vault.format ?? undefined });
        return null;
      } catch (cause) {
        return errorMessage(cause);
      }
    },
    [applySnapshot, toast],
  );

  const unlockVault = useCallback(
    async (id: string, password: string): Promise<string | null> => {
      try {
        const serialized = await unlock(id, password);
        clearSelection();
        setQuery("");
        if (serialized) {
          const draft: EditorDraft = JSON.parse(serialized);
          setRestored(draft);
          setEditor(draft.state);
        }
        setView({ kind: "vault", id });
        setGroupId(null);
        toast.push({ variant: "success", title: "База открыта" });
        return null;
      } catch (cause) {
        return errorMessage(cause);
      }
    },
    [unlock, toast],
  );

  const doLock = useCallback(
    async (id: string) => {
      try {
        await lock(id);
        setQuery("");
        clearSelection();
        toast.push({ variant: "info", title: "База заблокирована" });
      } catch (cause) {
        notifyError("Не удалось заблокировать базу", cause);
      }
    },
    [lock, toast, notifyError],
  );

  const requestLock = useCallback(
    (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked) return;
      if (!vault.dirty) {
        void doLock(id);
        return;
      }
      setConfirm({
        title: "Заблокировать базу?",
        description: `В базе «${vault.name}» есть несохранённые изменения. При блокировке они будут потеряны.`,
        confirmLabel: "Заблокировать",
        destructive: true,
        action: () => doLock(id),
      });
    },
    [vaults, doLock],
  );

  const doLockAll = useCallback(async () => {
    try {
      await lockAll();
      setHits([]);
      setQuery("");
      setSelection(null);
      setDetail(null);
      toast.push({ variant: "info", title: "Все базы заблокированы" });
    } catch (cause) {
      notifyError("Не удалось заблокировать базы", cause);
    }
  }, [lockAll, toast, notifyError]);

  const requestLockAll = useCallback(() => {
    if (!anyUnlocked) return;
    if (!anyDirty) {
      void doLockAll();
      return;
    }
    setConfirm({
      title: "Заблокировать все базы?",
      description: "В некоторых базах есть несохранённые изменения. При блокировке они будут потеряны.",
      confirmLabel: "Заблокировать все",
      destructive: true,
      action: doLockAll,
    });
  }, [anyUnlocked, anyDirty, doLockAll]);

  const save = useCallback(
    async (id: string, allowUpgrade = false) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked || saving) return;

      setSaving(true);
      try {
        setVaultInfo(await api.saveVault(id, allowUpgrade));
        // Привязанная база отправляет изменения сразу после сохранения.
        if (linkedVaults.has(id)) void syncVault(id);
        toast.push({
          variant: "success",
          title: "База сохранена",
          description: allowUpgrade ? "Формат обновлён до KDBX 4.1." : undefined,
        });
      } catch (cause) {
        if (isAppError(cause) && cause.code === "upgrade_required") {
          setConfirm({
            title: "Обновить формат базы?",
            description:
              "База сохранена в формате KDBX 4.0. Чтобы записать изменения, приложение обновит её до KDBX 4.1. " +
              "Новый файл открывается в KeePass 2.57+ и KeePassXC 2.7.7+, более старые версии его не прочитают.",
            confirmLabel: "Обновить и сохранить",
            action: () => save(id, true),
          });
        } else if (isAppError(cause) && cause.code === "read_only") {
          toast.push({ variant: "error", title: "База доступна только для чтения", description: cause.message });
        } else {
          notifyError("Не удалось сохранить базу", cause);
        }
      } finally {
        setSaving(false);
      }
    },
    [vaults, saving, setVaultInfo, toast, notifyError, linkedVaults, syncVault],
  );

  const saveAs = useCallback(
    async (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked) return;

      try {
        // По умолчанию копия предлагается рядом с исходным файлом.
        const dir = vault.path.slice(0, vault.path.lastIndexOf("/") + 1);
        const path = await dialogs.pickSavePath(`${dir}${vault.name}-copy.kdbx`, true);
        if (!path) return;
        const info = await api.saveVaultAs(id, path);
        await refresh();
        setView({ kind: "vault", id: info.id });
        setGroupId(null);
        setSelection(null);
        toast.push({
          variant: "success",
          title: "Копия сохранена",
          description: info.format ? `Формат: ${info.format}` : undefined,
        });
      } catch (cause) {
        notifyError("Не удалось сохранить копию", cause);
      }
    },
    [vaults, refresh, toast, notifyError],
  );

  const requestRemoveVault = useCallback(
    (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault) return;
      setConfirm({
        title: `Убрать «${vault.name}» из списка?`,
        description:
          vault.locked && vault.dirty
            ? "При удалении из списка зашифрованный черновик будет потерян. Сначала разблокируйте базу и сохраните её."
            : vault.locked
              ? "Файл базы остаётся на диске — он просто исчезнет из списка."
              : "База открыта: она будет заблокирована, несохранённые изменения потеряются. Файл базы остаётся на диске.",
        confirmLabel: "Убрать",
        destructive: true,
        action: async () => {
          await removeVault(id);
          if (vaults.length === 1 || (view.kind === "vault" && view.id === id)) {
            clearSelection();
            setQuery("");
            setView(vaults.length === 1 ? { kind: "welcome" } : { kind: "all" });
            setGroupId(null);
          }
        },
      });
    },
    [vaults, removeVault, view, clearSelection],
  );

  // --- Записи ------------------------------------------------------------------

  const canCreate = view.kind === "vault" && activeSnapshot !== undefined;

  const openCreate = useCallback(() => {
    if (view.kind !== "vault") return;
    const snapshot = snapshots[view.id];
    if (!snapshot) return;

    const group = groupId ? findGroup(snapshot.root, groupId) : null;
    const target = group && !group.isRecycleBin ? group.id : snapshot.root.id;
    setEditor({ mode: "create", vaultId: view.id, groupId: target });
  }, [view, snapshots, groupId]);

  const openEdit = useCallback(() => {
    if (!selection || !detail) return;
    setEditor({ mode: "edit", vaultId: selection.vaultId, entry: detail });
  }, [selection, detail]);

  const submitEditor = useCallback(
    async (input: EntryInput, groupId: string): Promise<string | null> => {
      if (!editor) return null;
      const { vaultId } = editor;

      try {
        let entryId: string;
        if (editor.mode === "create") {
          entryId = (await api.createEntry(vaultId, groupId, input)).id;
          toast.push({ variant: "success", title: "Запись создана" });
        } else {
          entryId = editor.entry.id;
          await api.updateEntry(vaultId, entryId, input, groupId !== editor.entry.groupId ? groupId : undefined);
          toast.push({ variant: "success", title: "Запись обновлена" });
        }

        setRestored(null);
        selectVault(vaultId);
        setGroupId(groupId);
        await reload(vaultId);
        setSelection({ vaultId, entryId });
        setDetail(await api.entryDetail(vaultId, entryId));
        setEditor(null);
        return null;
      } catch (cause) {
        return errorMessage(cause);
      }
    },
    [editor, reload, toast],
  );

  const requestDeleteEntry = useCallback(() => {
    if (!selection || !detail) return;
    const snapshot = snapshots[selection.vaultId];
    const permanent = detail.inRecycleBin || !snapshot?.recycleBinEnabled;

    setConfirm({
      title: permanent ? "Удалить запись навсегда?" : "Удалить запись?",
      description: permanent
        ? `Запись «${detail.title}» и её вложения будут удалены без возможности восстановления.`
        : `Запись «${detail.title}» переместится в корзину базы.`,
      confirmLabel: permanent ? "Удалить навсегда" : "В корзину",
      destructive: true,
      action: async () => {
        await api.deleteEntry(selection.vaultId, selection.entryId);
        await reload(selection.vaultId);
        setSelection(null);
        setDetail(null);
        toast.push({ variant: "info", title: permanent ? "Запись удалена" : "Запись перемещена в корзину" });
      },
    });
  }, [selection, detail, snapshots, reload, toast]);

  const restoreHistory = useCallback(
    async (index: number) => {
      if (!selection) return;
      try {
        setDetail(await api.restoreEntry(selection.vaultId, selection.entryId, index));
        await reload(selection.vaultId);
        toast.push({ variant: "success", title: "Версия восстановлена" });
      } catch (cause) {
        notifyError("Не удалось восстановить версию", cause);
      }
    },
    [selection, reload, toast, notifyError],
  );

  const addAttachment = useCallback(async () => {
    if (!selection) return;
    try {
      const path = await dialogs.pickFile();
      if (!path) return;
      setDetail(await api.addAttachment(selection.vaultId, selection.entryId, path));
      await reload(selection.vaultId);
      toast.push({ variant: "success", title: "Файл добавлен" });
    } catch (cause) {
      notifyError("Не удалось добавить файл", cause);
    }
  }, [selection, reload, toast, notifyError]);

  const exportAttachment = useCallback(
    async (name: string) => {
      if (!selection) return;
      try {
        const path = await dialogs.pickSavePath(name);
        if (!path) return;
        await api.exportAttachment(selection.vaultId, selection.entryId, name, path);
        toast.push({ variant: "success", title: "Файл сохранён на диск" });
      } catch (cause) {
        notifyError("Не удалось сохранить файл", cause);
      }
    },
    [selection, toast, notifyError],
  );

  const removeAttachment = useCallback(
    (name: string) => {
      if (!selection) return;
      setConfirm({
        title: `Удалить вложение «${name}»?`,
        description: "Файл будет удалён из базы без возможности восстановления.",
        confirmLabel: "Удалить",
        destructive: true,
        action: async () => {
          setDetail(await api.removeAttachment(selection.vaultId, selection.entryId, name));
          await reload(selection.vaultId);
          toast.push({ variant: "info", title: "Вложение удалено" });
        },
      });
    },
    [selection, reload, toast],
  );

  const copy = useCallback(
    async (value: string, label: string, secret: boolean) => {
      if (!value) return;
      try {
        await api.copySecret(value, secret ? CLIPBOARD_CLEAR_SECS : 0);
        toast.push({
          variant: "success",
          title: "Скопировано в буфер",
          description: secret ? `${label} · буфер очистится через ${CLIPBOARD_CLEAR_SECS} с` : label,
        });
      } catch (cause) {
        notifyError("Не удалось скопировать", cause);
      }
    },
    [toast, notifyError],
  );

  const openUrl = useCallback(
    async (url: string) => {
      try {
        await api.openUrl(url);
      } catch (cause) {
        notifyError("Не удалось открыть ссылку", cause);
      }
    },
    [notifyError],
  );

  // --- Группы ------------------------------------------------------------------

  const submitGroup = useCallback(
    async (event: FormEvent) => {
      event.preventDefault();
      if (!groupDialog || view.kind !== "vault") return;
      const name = groupName.trim();
      if (!name) return;

      try {
        const snapshot =
          groupDialog.mode === "create"
            ? await api.createGroup(view.id, groupDialog.parentId, name)
            : await api.renameGroup(view.id, groupDialog.groupId, name);
        applySnapshot(snapshot);
        setGroupDialog(null);
        toast.push({
          variant: "success",
          title: groupDialog.mode === "create" ? "Группа создана" : "Группа переименована",
        });
      } catch (cause) {
        notifyError("Не удалось сохранить группу", cause);
      }
    },
    [groupDialog, groupName, view, applySnapshot, toast, notifyError],
  );

  const requestDeleteGroup = useCallback(
    (id: string, name: string) => {
      if (view.kind !== "vault") return;
      const permanent = !activeSnapshot?.recycleBinEnabled || recycleBinIds(activeSnapshot.root).has(id);
      const count = activeSnapshot ? (findGroup(activeSnapshot.root, id)?.entryCount ?? 0) : 0;
      setConfirm({
        title: permanent ? `Удалить группу «${name}» навсегда?` : `Удалить группу «${name}»?`,
        description: permanent
          ? `Группа и все вложенные группы будут удалены безвозвратно. Записей внутри — ${count}.`
          : `Группа и все записи в ней переместятся в корзину. Записей внутри — ${count}.`,
        confirmLabel: permanent ? "Удалить навсегда" : "В корзину",
        destructive: true,
        action: async () => {
          applySnapshot(await api.deleteGroup(view.id, id));
          setGroupId(null);
          clearSelection();
          toast.push({ variant: "info", title: "Группа удалена" });
        },
      });
    },
    [view, activeSnapshot, clearSelection, applySnapshot, toast],
  );

  // --- Подтверждения -----------------------------------------------------------

  const runConfirm = useCallback(async () => {
    if (!confirm) return;
    setConfirmBusy(true);
    try {
      await confirm.action();
      setConfirm(null);
    } catch (cause) {
      notifyError(confirm.title, cause);
    } finally {
      setConfirmBusy(false);
    }
  }, [confirm, notifyError]);

  // --- Горячие клавиши и автоблокировка -----------------------------------------

  const saveTarget = selection ? vaults.find((v) => v.id === selection.vaultId) : activeVault;
  const modalOpen =
    editor !== null || confirm !== null || groupDialog !== null || totpOpen || newVaultOpen || cloudOpen;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (modalOpen) return;
      if (!event.metaKey && !event.ctrlKey) return;

      const key = event.key.toLowerCase();
      if (key === "f") {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      } else if (key === "n") {
        event.preventDefault();
        if (canCreate) openCreate();
      } else if (key === "s") {
        event.preventDefault();
        if (saveTarget && !saveTarget.locked) {
          void (saveTarget.canSave ? save(saveTarget.id) : saveAs(saveTarget.id));
        }
      } else if (key === "l") {
        event.preventDefault();
        if (event.shiftKey) requestLockAll();
        else if (activeVault && !activeVault.locked) requestLock(activeVault.id);
      } else if (key === "o") {
        event.preventDefault();
        void addVaults();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modalOpen, canCreate, openCreate, activeVault, saveTarget, save, saveAs, requestLock, requestLockAll, addVaults]);

  const needsIdleLock = anyUnlocked || totpOpen || newVaultOpen || cloudOpen;
  useEffect(() => {
    if (!needsIdleLock) return;
    let deadline = Date.now() + IDLE_LOCK_MS;
    let expired = false;
    const expire = () => {
      if (expired) return;
      expired = true;
      onIdle(draftRef.current);
    };
    let timer = window.setTimeout(expire, IDLE_LOCK_MS);
    const check = () => {
      if (Date.now() >= deadline) expire();
    };
    const reset = () => {
      check();
      if (expired) return;
      deadline = Date.now() + IDLE_LOCK_MS;
      window.clearTimeout(timer);
      timer = window.setTimeout(expire, IDLE_LOCK_MS);
    };
    const events = ["mousemove", "mousedown", "keydown", "wheel", "touchstart"] as const;
    for (const event of events) window.addEventListener(event, reset, { passive: true, capture: true });
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.clearTimeout(timer);
      for (const event of events) window.removeEventListener(event, reset, true);
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [needsIdleLock, onIdle]);

  // --- Отрисовка ---------------------------------------------------------------

  const showList = view.kind === "all" || (view.kind === "vault" && activeVault !== undefined && !activeVault.locked);
  const isSearching = query.trim().length > 0;

  const emptyTitle = isSearching ? "Ничего не найдено" : "Записей пока нет";
  const emptyDescription = isSearching
    ? "Попробуйте другой запрос или разблокируйте больше баз — поиск идёт только по открытым."
    : "Создайте первую запись — она появится здесь.";

  const selectedVaultName = selection ? (snapshots[selection.vaultId]?.vault.name ?? "") : "";

  return (
    <div className="flex h-full flex-col" style={{ "--titlebar-inset": isMac ? "78px" : "0px" } as CSSProperties}>
      <Toolbar
        query={query}
        onQueryChange={(value) => {
          clearSelection();
          setQuery(value);
        }}
        searchRef={searchRef}
        searching={searching}
        onAddVaults={() => void addVaults()}
        onCreateVault={() => setNewVaultOpen(true)}
        onOpenTotp={() => setTotpOpen(true)}
        onOpenCloud={() => setCloudOpen(true)}
        onLockAll={requestLockAll}
        canLockAll={anyUnlocked}
        theme={theme}
        onCycleTheme={cycle}
      />

      <div className="flex min-h-0 flex-1">
        <Sidebar
          vaults={vaults}
          snapshots={snapshots}
          sync={syncByVault}
          view={view}
          groupId={groupId}
          onSelectAll={selectAll}
          onSelectVault={selectVault}
          onSelectGroup={(id) => {
            clearSelection();
            setQuery("");
            setGroupId(id);
          }}
          onRemoveVault={requestRemoveVault}
          onCreateGroup={(parentId) => {
            setGroupName("");
            setGroupDialog({ mode: "create", parentId });
          }}
          onRenameGroup={(id, name) => {
            setGroupName(name);
            setGroupDialog({ mode: "rename", groupId: id });
          }}
          onDeleteGroup={requestDeleteGroup}
        />

        <main className="flex min-w-0 flex-1 flex-col">
          {vaults
            .filter((v) => v.dirty && v.id !== activeVault?.id)
            .map((v) => (
              <div
                key={v.id}
                className="flex items-center justify-between gap-2 border-b border-border bg-warning/10 px-3 py-1 text-xs"
              >
                <span className="truncate">
                  {v.name} · {v.locked ? "черновик до выхода из приложения" : "изменения не сохранены на диск"}
                </span>
                <Button
                  size="sm"
                  disabled={saving}
                  onClick={() => (v.locked ? selectVault(v.id) : void (v.canSave ? save(v.id) : saveAs(v.id)))}
                >
                  {v.locked ? "Разблокировать" : v.canSave ? "Сохранить базу" : "Сохранить копию"}
                </Button>
              </div>
            ))}
          {activeVault && !activeVault.locked ? (
            <div className="flex h-11 shrink-0 items-center gap-2 border-b border-border bg-background px-3">
              <LockOpen className="h-4 w-4 shrink-0 text-primary" aria-hidden="true" />
              <span className="min-w-0 truncate text-sm font-medium">{activeVault.name}</span>
              {activeVault.format ? (
                <span className="shrink-0 rounded-sm bg-secondary px-1.5 py-0.5 font-mono text-[11px] text-secondary-foreground">
                  {activeVault.format}
                </span>
              ) : null}
              {!activeVault.canSave ? (
                <span
                  className="shrink-0 rounded-sm bg-warning/15 px-1.5 py-0.5 text-[11px] font-medium"
                  title="Формат KDBX 3.x не поддерживает сохранение. Сделайте копию в KDBX 4.1."
                >
                  Только чтение
                </span>
              ) : null}
              {activeVault.dirty ? <span className="shrink-0 text-xs text-warning">● не сохранено</span> : null}

              <div className="ml-auto flex shrink-0 items-center gap-1">
                {activeVault.canSave ? (
                  <Button
                    variant={activeVault.dirty ? "primary" : "secondary"}
                    size="sm"
                    onClick={() => void save(activeVault.id)}
                    disabled={saving || !activeVault.dirty}
                    aria-busy={saving}
                    title="Сохранить (⌘S)"
                  >
                    <Save className="h-3.5 w-3.5" aria-hidden="true" />
                    {saving ? "Сохраняем…" : "Сохранить"}
                  </Button>
                ) : null}
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void saveAs(activeVault.id)}
                  title="Сохранить копию в новом файле"
                >
                  <FolderOutput className="h-3.5 w-3.5" aria-hidden="true" />
                  {activeVault.canSave ? "Сохранить как…" : "Сохранить как KDBX 4.1…"}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => requestLock(activeVault.id)}
                  title="Заблокировать (⌘L)"
                >
                  <Lock className="h-3.5 w-3.5" aria-hidden="true" />
                  Заблокировать
                </Button>
              </div>
            </div>
          ) : null}

          <div className="flex min-h-0 flex-1">
            {view.kind === "welcome" || vaults.length === 0 ? (
              <Welcome onAddVaults={() => void addVaults()} onCreateVault={() => setNewVaultOpen(true)} />
            ) : activeVault && activeVault.locked ? (
              <UnlockPanel
                key={activeVault.id}
                vault={activeVault}
                onUnlock={(password) => unlockVault(activeVault.id, password)}
                onRemove={() => requestRemoveVault(activeVault.id)}
              />
            ) : !anyUnlocked ? (
              <NoUnlocked vaults={vaults} onSelect={selectVault} />
            ) : showList ? (
              <>
                <EntryList
                  title={scopeTitle}
                  items={items}
                  selected={selection}
                  onSelect={selectEntry}
                  loading={loading || searching}
                  showVault={isSearching || view.kind === "all"}
                  canCreate={canCreate}
                  onCreate={openCreate}
                  emptyTitle={emptyTitle}
                  emptyDescription={emptyDescription}
                />
                <EntryDetail
                  detail={detail}
                  loading={detailLoading}
                  vaultId={selection?.vaultId ?? null}
                  vaultName={selectedVaultName}
                  onEdit={openEdit}
                  onDelete={requestDeleteEntry}
                  onCopy={(value, label, secret) => void copy(value, label, secret)}
                  onOpenUrl={(url) => void openUrl(url)}
                  onAddAttachment={() => void addAttachment()}
                  onExportAttachment={(name) => void exportAttachment(name)}
                  onRemoveAttachment={removeAttachment}
                  onRestore={(index) => void restoreHistory(index)}
                />
              </>
            ) : null}
          </div>
        </main>
      </div>

      {editor && snapshots[editor.vaultId] && (
        <EntryEditor
          draftRef={draftRef}
          restored={restored}
          state={editor}
          groups={editor ? (snapshots[editor.vaultId]?.root ?? null) : null}
          onClose={() => {
            setEditor(null);
            setRestored(null);
          }}
          onSubmit={submitEditor}
        />
      )}

      <NewVaultDialog open={newVaultOpen} onClose={() => setNewVaultOpen(false)} onCreate={createVault} />

      {cloudOpen && (
        <CloudDialog
          open={cloudOpen}
          onClose={() => setCloudOpen(false)}
          vaults={vaults}
          config={syncConfig}
          onChanged={afterSyncChange}
        />
      )}

      <TotpGenerator
        open={totpOpen}
        onClose={() => setTotpOpen(false)}
        onCopy={(value, label, secret) => void copy(value, label, secret)}
      />

      <Dialog
        open={groupDialog !== null}
        onClose={() => setGroupDialog(null)}
        size="sm"
        title={groupDialog?.mode === "rename" ? "Переименовать группу" : "Новая группа"}
        footer={
          <>
            <Button variant="ghost" onClick={() => setGroupDialog(null)}>
              Отмена
            </Button>
            <Button type="submit" form="group-form" variant="primary" disabled={groupName.trim().length === 0}>
              {groupDialog?.mode === "rename" ? "Переименовать" : "Создать"}
            </Button>
          </>
        }
      >
        <form id="group-form" onSubmit={(event) => void submitGroup(event)}>
          <Field label="Название группы" htmlFor="group-name">
            <Input
              id="group-name"
              value={groupName}
              onChange={(event) => setGroupName(event.target.value)}
              data-autofocus
              spellCheck={false}
            />
          </Field>
        </form>
      </Dialog>

      <ConfirmDialog
        open={confirm !== null}
        onClose={() => setConfirm(null)}
        onConfirm={() => void runConfirm()}
        title={confirm?.title ?? ""}
        description={confirm?.description ?? ""}
        confirmLabel={confirm?.confirmLabel ?? "Подтвердить"}
        destructive={confirm?.destructive}
        busy={confirmBusy}
      />
    </div>
  );
}

function NoUnlocked({ vaults, onSelect }: { vaults: VaultInfo[]; onSelect: (id: string) => void }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
      <Lock className="h-9 w-9 text-muted-foreground" aria-hidden="true" />
      <div className="space-y-1">
        <p className="text-sm font-medium">Нет открытых баз</p>
        <p className="max-w-xs text-xs leading-relaxed text-muted-foreground">
          Разблокируйте базу, чтобы просматривать записи и искать по ним.
        </p>
      </div>
      <div className="flex flex-wrap justify-center gap-2">
        {vaults.map((vault) => (
          <Button key={vault.id} variant="secondary" size="sm" onClick={() => onSelect(vault.id)}>
            {vault.name}
          </Button>
        ))}
      </div>
    </div>
  );
}
