import { browserAccess } from "./lib/browser";
import { biometricLabel, isWindows } from "./lib/biometrics";
import { backendMessage } from "../i18n/messages";
import { getLanguage } from "../i18n/language";
import { useLanguage } from "../i18n/LanguageSelect";
import { t } from "./i18n";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type FormEvent } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { FolderOutput, Lock, LockOpen, Save } from "lucide-react";

import { CloudDialog, describeSync } from "./components/CloudDialog";
import { useFirstRun } from "./hooks/useFirstRun";
import { BrowserSetup, BrowserRequestBanner, BrowserRequestDialog, useBrowserRequest } from "./components/BrowserAccess";
import { EntryDetail } from "./components/EntryDetail";
import { draftChanged, EntryEditor, type EditorDraft, type EditorState } from "./components/EntryEditor";
import { EntryList, type ListItem } from "./components/EntryList";
import { PreferencesDialog, loadSettings, type TouchIdChange } from "./components/Preferences";
import { applyBulk } from "./lib/bulk";
import { VaultActions } from "./components/VaultActions";
import { NewVaultDialog } from "./components/NewVaultDialog";
import { Sidebar, type View } from "./components/Sidebar";
import { useBackgroundSync } from "./hooks/useBackgroundSync";
import { RestoreDialog, parentOf, type DeletedItem, type UndoDeletion } from "./components/Trash";
import { Toolbar } from "./components/Toolbar";
import { TotpGenerator } from "./components/TotpGenerator";
import { UnlockPanel } from "./components/UnlockPanel";
import { Welcome } from "./components/Welcome";
import { Button } from "./components/ui/Button";
import { ConfirmDialog, Dialog } from "./components/ui/Dialog";
import { Field, Input } from "./components/ui/Input";
import { ToastProvider, useToast } from "./components/ui/Toast";
import { PasswordReport } from "./components/PasswordReport";
import { useRecentEntries } from "./hooks/useRecentEntries";
import { useTheme } from "./hooks/useTheme";
import { useTouchIdStatuses } from "./hooks/useTouchIdStatuses";
import { useVaultStore } from "./hooks/useVaultStore";
import { api, dialogs, isMock, type OsEditorHandoff, type OsSessionStatus } from "./lib/api";
import { readDevice } from "./lib/device";
import { errorMessage, touchIdUnlockMessage } from "./lib/errors";
import { isAppError } from "./lib/format";
import type {
  EntryDetail as EntryDetailDto,
  EntryInput,
  GroupDto,
  SearchFilters,
  QuickField,
  SearchHit,
  SyncConfigInfo,
  VaultInfo,
  VaultSyncStatus,
} from "./lib/types";

const EDITOR_CHECKPOINT_MS = 300;

type EditorRecovery = {
  id: string;
  session: string;
  text?: string;
};

type LockDraft = { vaultId: string | null; draft: EditorDraft | null; handoff?: OsEditorHandoff };
type CaptureLockDraft = () => LockDraft;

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

function changedAccounts(previous: EntryDetailDto, next: EntryDetailDto) {
  if (previous.kind !== next.kind) return true;
  if (next.kind !== "server") return false;
  const before = readDevice(previous.username, "", previous.customFields).accounts;
  const after = readDevice(next.username, "", next.customFields).accounts;
  return (
    before.length !== after.length ||
    before.some((account, i) => {
      const current = after[i];
      return (
        account.id !== current.id ||
        account.username !== current.username ||
        account.address !== current.address ||
        account.protocol !== current.protocol ||
        account.port !== current.port
      );
    })
  );
}

function byTitle(a: ListItem, b: ListItem): number {
  const language = getLanguage();
  return (a.entry.title || "").localeCompare(b.entry.title || "", language);
}

export default function App() {
  useLanguage();
  // При блокировке размонтируем всё дерево с секретами до завершения IPC.
  const [session, setSession] = useState(0);
  const [resumeVaultId, setResumeVaultId] = useState<string | null>(null);
  const [blocking, setBlocking] = useState(false);
  const [failed, setFailed] = useState(false);
  const pending = useRef<LockDraft | null>(null);
  const [osStatus, setOsStatus] = useState<OsSessionStatus>();
  const lastOsStatus = useRef<OsSessionStatus | undefined>(undefined);
  const osEditor = useRef<OsEditorHandoff | undefined>(undefined);
  const captureLockDraft = useRef<CaptureLockDraft | null>(null);
  const onOsStatus = useCallback(function update(status: OsSessionStatus) {
    const previous = lastOsStatus.current;
    if (previous && status.revision <= previous.revision) return;
    lastOsStatus.current = status;
    setOsStatus(status);
    if (status.epoch > (previous?.epoch ?? 0)) {
      const capture = pending.current ?? captureLockDraft.current?.();
      if (capture) setResumeVaultId(capture.vaultId);
      setSession((value) => value + 1);
      pending.current = null;
      setBlocking(false);
      setFailed(false);
      if (!status.sealed) {
        osEditor.current = capture?.handoff;
        if (!status.failed) void api.osSessionSeal(status.epoch, osEditor.current).then(update).catch(() => undefined);
      }
    }
    if (status.sealed) osEditor.current = undefined;
  }, []);
  useEffect(() => {
    if (isMock) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    const accept = (status: OsSessionStatus) => {
      if (active) onOsStatus(status);
    };
    const check = () => { void api.osSessionStatus().then(accept).catch(() => undefined); };
    check();
    void listen<OsSessionStatus>("os-session-changed", ({ payload }) => accept(payload)).then((stop) => {
      if (!active) return stop();
      unsubscribe = stop;
      check();
    }).catch(() => undefined);
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      active = false;
      unsubscribe?.();
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [onOsStatus]);
  useEffect(() => {
    if (!osStatus?.needsAck) return;
    // Effects run once the old tree has been removed. Keep queued requests
    // fenced until this webview observes the epoch and drops that tree.
    let active = true;
    let timer: number | undefined;
    const acknowledge = () => {
      void api.osSessionStatus(osStatus.epoch).then((status) => {
        if (active) onOsStatus(status);
      }).catch(() => {
        if (active) timer = window.setTimeout(acknowledge, 500);
      });
    };
    acknowledge();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [osStatus, onOsStatus]);
  const seal = useCallback(
    async (
      form: LockDraft,
      submission?: Promise<string | null> | null,
      opening?: Promise<string | undefined> | null,
      creating?: Promise<unknown> | null,
      touchIdActive = false,
    ) => {
      const osEpoch = lastOsStatus.current?.epoch ?? 0;
      setResumeVaultId(form.vaultId);
      pending.current = form;
      setSession((previous) => previous + 1);
      setBlocking(true);
      setFailed(false);
      try {
        // Пока операция выполняется, форма уже скрыта. При неуспехе сохраняем
        // саму форму, при успехе правки уже входят в базу (в памяти или на диске).
        if (touchIdActive) await api.cancelTouchId().catch(() => undefined);
        if (creating) await creating.catch(() => undefined);
        let draft = form.draft;
        const recovered = opening && (await opening.catch(() => undefined));
        if (recovered) draft = JSON.parse(recovered);
        if (submission && !(await submission.catch(() => t("Ошибка применения правок")))) draft = null;
        if (osEpoch !== (lastOsStatus.current?.epoch ?? 0)) return;
        pending.current = { ...form, draft, handoff: draft ? form.handoff : undefined };
        await api.idleLock(draft?.state.vaultId, draft && draftChanged(draft) ? JSON.stringify(draft) : undefined);
        if (osEpoch !== (lastOsStatus.current?.epoch ?? 0)) return;
        pending.current = null;
        setBlocking(false);
      } catch {
        if (osEpoch === (lastOsStatus.current?.epoch ?? 0)) setFailed(true);
      }
    },
    [],
  );
  if (osStatus?.blocked)
    return (
      <main className="grid h-full place-content-center gap-3 text-center" role="status">
        {osStatus.failed ? (
          <>
            {t("Не удалось защитить черновик. Доступ к записям приостановлен.")}
            <Button onClick={() => void api.osSessionSeal(osStatus.epoch, osEditor.current).then(onOsStatus).catch(() => undefined)}>
              {t("Повторить блокировку")}
            </Button>
          </>
        ) : osStatus.sealed ? t("Все базы заблокированы") : t("Блокировка баз…")}
      </main>
    );
  if (blocking)
    return (
      <main className="grid h-full place-content-center gap-3 text-center" role="status">
        {failed ? (
          <>
            {t("Не удалось защитить черновик. Доступ к записям приостановлен.")}
            <Button onClick={() => void seal(pending.current ?? { vaultId: resumeVaultId, draft: null })}>{t("Повторить блокировку")}</Button>
          </>
        ) : (
          t("Блокировка баз…")
        )}
      </main>
    );
  return (
    <ToastProvider key={session}>
      <AppShell initialVaultId={resumeVaultId} onIdle={seal} captureLockDraft={captureLockDraft} osEpoch={osStatus?.epoch ?? 0} monitoringFailed={osStatus?.monitoringFailed} />
    </ToastProvider>
  );
}

function AppShell({
  initialVaultId,
  onIdle,
  captureLockDraft,
  osEpoch,
  monitoringFailed,
}: {
  initialVaultId: string | null;
  captureLockDraft: { current: CaptureLockDraft | null };
  osEpoch: number;
  monitoringFailed?: boolean;
  onIdle: (
    form: LockDraft,
    submission?: Promise<string | null> | null,
    opening?: Promise<string | undefined> | null,
    creating?: Promise<unknown> | null,
    touchIdActive?: boolean,
  ) => void;
}) {
  const language = getLanguage();
  const [settings, setSettings] = useState(loadSettings);
  const [preferencesOpen, setPreferencesOpen] = useState(false);
  const idleLockMs = settings.idleMinutes * 60_000;
  const draftRef = useRef<EditorDraft | null>(null);
  const [unlocking, setUnlocking] = useState(false);
  const unlockRequest = useRef<Promise<string | undefined> | null>(null);
  const biometricUnlock = useRef(false);
  const touchIdRequest = useRef(false);
  const [touchIdBusy, setTouchIdBusy] = useState(false);
  const [restored, setRestored] = useState<EditorDraft | null>(null);
  const {
    vaults,
    snapshots,
    loading,
    refresh,
    reload: reloadSnapshot,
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
  const firstRun = useFirstRun();
  const [initialized, setInitialized] = useState(false);

  const [view, setView] = useState<View>({ kind: "welcome" });
  const [bulkActive, setBulkActive] = useState(false);
  const [actionsId, setActionsId] = useState<string | null>(null);
  const actionsVault = vaults.find((vault) => vault.id === actionsId);
  const [reportOpen, setReportOpen] = useState(false);
  const snapshotsRef = useRef(snapshots);
  snapshotsRef.current = snapshots;
  const [groupId, setGroupId] = useState<string | null>(null);
  const [selection, setSelection] = useState<{ vaultId: string; entryId: string; accessId?: string } | null>(null);
  const [detail, setDetail] = useState<EntryDetailDto | null>(null);
  const detailRef = useRef(detail);
  detailRef.current = detail;
  const detailRequest = useRef(0);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailVersion, setDetailVersion] = useState(0);
  const selectedRef = useRef(selection);
  selectedRef.current = selection;
  const [updatingEntry, setUpdatingEntry] = useState(false);
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<SearchFilters>({});
  const isSearching = !!query.trim() || Object.values(filters).some(Boolean);
  const { recent, remember } = useRecentEntries(snapshots, view.kind === "recent" && !isSearching);
  const resetSearch = useCallback(() => {
    setQuery("");
    setFilters({});
  }, []);
  const [hits, setHits] = useState<SearchHit[]>([]);
  const hitSnapshots = useRef(snapshots);
  const [searching, setSearching] = useState(false);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [editorClosing, setEditorClosing] = useState(false);
  const editorSequence = useRef(0);
  const desiredCheckpoint = useRef<EditorRecovery | null>(null);
  const lastCheckpoint = useRef<EditorRecovery | null>(null);
  const checkpointTimer = useRef<number | null>(null);
  const checkpointRequest = useRef(false);
  const checkpointFailed = useRef(false);
  const [groupDialog, setGroupDialog] = useState<GroupDialogState | null>(null);
  const [groupName, setGroupName] = useState("");
  const [confirm, setConfirm] = useState<ConfirmState | null>(null);
  const [confirmBusy, setConfirmBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const saveQueue = useRef<Promise<void> | null>(null);
  const submissionRef = useRef<Promise<string | null> | null>(null);
  const closeHandler = useRef<() => void>(() => {});
  const checkingClose = useRef(false);
  const closeEpoch = useRef(0);
  const expiredSession = useRef(false);
  const createRequest = useRef<Promise<unknown> | null>(null);
  const [restoring, setRestoring] = useState(false);
  const [groupBusy, setGroupBusy] = useState(false);
  const [cloudBusy, setCloudBusy] = useState(false);
  const changingData =
    updatingEntry || unlocking || touchIdBusy || restoring || groupBusy || saving || confirmBusy || cloudBusy;
  useEffect(() => {
    expiredSession.current = false;
    const invalidate = () => {
      closeEpoch.current++;
    };
    const events = ["keydown", "pointerdown", "input", "submit"] as const;
    for (const event of events) window.addEventListener(event, invalidate, true);
    return () => {
      expiredSession.current = true;
      invalidate();
      for (const event of events) window.removeEventListener(event, invalidate, true);
    };
  }, []);
  const [totpOpen, setTotpOpen] = useState(false);
  const [newVaultOpen, setNewVaultOpen] = useState(false);

  const notifyError = useCallback(
    (title: string, cause: unknown) => {
      toast.push({ variant: "error", title, description: errorMessage(cause) });
    },
    [toast],
  );

  const scheduleCheckpoint = useCallback(function schedule(immediate = false) {
    if (immediate && checkpointTimer.current !== null) {
      window.clearTimeout(checkpointTimer.current);
      checkpointTimer.current = null;
    }
    if (checkpointTimer.current !== null || checkpointRequest.current || expiredSession.current) return;
    const send = () => {
      checkpointTimer.current = null;
      const draft = desiredCheckpoint.current;
      if (!draft || expiredSession.current) return;
      desiredCheckpoint.current = null;
      checkpointRequest.current = true;
      const sequence = ++editorSequence.current;
      void api.checkpointEditor(draft.id, draft.session, sequence, draft.text).then(() => {
        checkpointFailed.current = false;
      }).catch((cause) => {
        if (expiredSession.current || (isAppError(cause) && cause.code === "stale")) return;
        if (!checkpointFailed.current) notifyError(t("Не удалось сохранить черновик редактора"), cause);
        checkpointFailed.current = true;
      }).finally(() => {
        checkpointRequest.current = false;
        if (desiredCheckpoint.current) schedule();
      });
    };
    if (immediate) send();
    else checkpointTimer.current = window.setTimeout(send, EDITOR_CHECKPOINT_MS);
  }, [notifyError]);

  const queueCheckpoint = useCallback((draft: EditorDraft) => {
    const id = draft.state.vaultId;
    const session = snapshotsRef.current[id]?.editorSession;
    if (!session || expiredSession.current || submissionRef.current) return;
    const text = draftChanged(draft) ? JSON.stringify(draft) : undefined;
    const previous = lastCheckpoint.current;
    if (previous?.id === id && previous.session === session ? previous.text === text : text === undefined) return;
    lastCheckpoint.current = { id, session, text };
    desiredCheckpoint.current = lastCheckpoint.current;
    scheduleCheckpoint();
  }, [scheduleCheckpoint]);

  const cancelCheckpoint = useCallback(() => {
    if (checkpointTimer.current !== null) window.clearTimeout(checkpointTimer.current);
    checkpointTimer.current = null;
    desiredCheckpoint.current = null;
    lastCheckpoint.current = null;
  }, []);
  useEffect(() => cancelCheckpoint, [cancelCheckpoint]);
  useEffect(() => {
    if (isMock) return;
    const flush = () => scheduleCheckpoint(true);
    const onVisibility = () => {
      if (document.hidden) flush();
    };
    window.addEventListener("blur", flush);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("blur", flush);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [scheduleCheckpoint]);

  // IPC уже применил изменение. Ошибка чтения снимка не должна допускать
  // повтор мутации (особенно удаления из корзины) или отменять запись на диск.
  const reload = useCallback(
    async (id: string) => {
      try {
        await reloadSnapshot(id);
      } catch (cause) {
        notifyError(t("Не удалось обновить список записей"), cause);
        await refresh([id]).catch(() => undefined);
      }
    },
    [reloadSnapshot, refresh, notifyError],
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

  // При получении новой версии не сбрасываем всю панель. Блокируем действия
  // до чтения свежей записи. Чужой выбор, сделанный за время IPC, не трогаем.
  const afterVaultSync = useCallback(
    async (changed: string[] = []) => {
      if (!changed.length) return refreshSync();
      if (changed.includes("*")) {
        setSelection(null);
        setDetail(null);
        try {
          await refresh();
        } finally {
          await refreshSync();
        }
        return;
      }
      const previous = selectedRef.current;
      const oldDetail = detailRef.current;
      const affected = previous && changed.includes(previous.vaultId) ? previous : null;
      if (affected) detailRequest.current++;
      const clearAffected = () => {
        if (affected && selectedRef.current === affected) {
          setSelection(null);
          setDetail(null);
          setDetailLoading(false);
        }
      };
      try {
        // Например, блокировка другой базы может отменить незавершённое
        // чтение. В этом случае получаем снимок повторно уже с новым списком.
        const fresh = (await refresh(changed, true)) ?? (await refresh(changed, true));
        if (changed.length === 1)
          setView((current) => (current.kind === "welcome" ? { kind: "vault", id: changed[0] } : current));
        if (affected && selectedRef.current === affected) {
          const { vaultId, entryId } = affected;
          const snapshot = fresh?.[vaultId];
          const entry = snapshot?.entries.find((row) => row.id === entryId);
          if (
            !snapshot ||
            !entry ||
            recycleBinIds(snapshot.root).has(entry.groupId) !== Boolean(oldDetail?.inRecycleBin)
          ) {
            clearAffected();
          } else {
            const next = await api.entryDetail(vaultId, entryId);
            if (selectedRef.current === affected) {
              if (next.inRecycleBin !== Boolean(oldDetail?.inRecycleBin)) clearAffected();
              else {
                // Номера пользователей могут смениться при удалении или сортировке.
                // При изменении состава не раскрываем реквизиты под прежним номером.
                if (oldDetail && changedAccounts(oldDetail, next)) {
                  setSelection({ vaultId, entryId, accessId: "" });
                }
                setDetail(next);
                setDetailLoading(false);
              }
            }
          }
        }
      } catch (cause) {
        clearAffected();
        throw cause;
      } finally {
        await refreshSync();
      }
    },
    [refresh, refreshSync],
  );

  const syncByVault = useMemo(() => {
    const map: Record<string, VaultSyncStatus> = {};
    for (const status of syncConfig?.vaults ?? []) map[status.vaultId] = status;
    return map;
  }, [syncConfig]);

  const linkedVaults = useMemo(() => new Set(Object.keys(syncByVault)), [syncByVault]);

  const syncingRef = useRef(new Set<string>());
  const [syncing, setSyncing] = useState<ReadonlySet<string>>(new Set());
  const syncVault = useCallback(
    async (id: string) => {
      if (syncingRef.current.has(id)) return;
      syncingRef.current.add(id);
      setSyncing(new Set(syncingRef.current));
      try {
        const status = await api.syncNow(id);
        await afterVaultSync(
          status.lastError || status.lastAction === "pulled" || status.lastAction === "merged" ? [id] : [],
        );
        toast.push({
          variant: status.lastError
            ? "error"
            : status.lastAction === "keptBoth" || status.lastAction === "skipped"
              ? "info"
              : "success",
          title: t("Синхронизация"),
          description: describeSync(status),
        });
      } catch (cause) {
        await afterVaultSync([id]).catch(() => undefined);
        notifyError(t("Не удалось синхронизировать базу"), cause);
      } finally {
        syncingRef.current.delete(id);
        setSyncing(new Set(syncingRef.current));
      }
    },
    [afterVaultSync, toast, notifyError],
  );

  // --- Загрузка и выбор базы -------------------------------------------------

  useEffect(() => {
    void (async () => {
      try {
        await refresh();
      } catch (cause) {
        notifyError(t("Не удалось загрузить список баз"), cause);
      }
    })();
  }, [refresh, notifyError]);

  useEffect(() => {
    if (initialized || loading) return;
    setInitialized(true);
    // Upgrades with existing vaults must not trigger first-run setup.
    if (firstRun.step === "vault") firstRun.advance(vaults.length > 0 ? "done" : "browser");
    if (initialVaultId && vaults.some((vault) => vault.id === initialVaultId)) {
      setView({ kind: "vault", id: initialVaultId });
    } else if (vaults.length === 0) setView({ kind: "welcome" });
    else if (vaults.some((vault) => !vault.locked)) setView({ kind: "all" });
    else setView({ kind: "vault", id: vaults[0].id });
  }, [initialVaultId, initialized, loading, vaults]);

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
  const touchIdVaults = useMemo(
    () => preferencesOpen ? vaults.map((vault) => vault.id) : activeVault?.locked ? [activeVault.id] : [],
    [preferencesOpen, vaults, activeVault],
  );
  const { statuses: touchIdStatuses, refresh: refreshTouchId } = useTouchIdStatuses(touchIdVaults);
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
    resetSearch();
  }, []);

  const selectAll = useCallback(() => {
    clearSelection();
    setView({ kind: "all" });
    setGroupId(null);
    resetSearch();
  }, []);

  // --- Поиск по всем открытым базам -------------------------------------------

  const searchTags = useMemo(() => {
    const tags = new Map<string, string>();
    for (const snapshot of Object.values(snapshots)) {
      const bin = recycleBinIds(snapshot.root);
      for (const entry of snapshot.entries) {
        if (bin.has(entry.groupId)) continue;
        for (const tag of entry.tags) {
          if (tag.trim()) tags.set(tag.trim().toLowerCase(), tag.trim());
        }
      }
    }
    return [...tags.values()].sort((a, b) => a.localeCompare(b, language));
  }, [snapshots, language]);
  useEffect(() => {
    if (
      (filters.vaultId && !snapshots[filters.vaultId]) ||
      (filters.tag && !searchTags.includes(filters.tag)) ||
      !anyUnlocked
    ) {
      if (isSearching) {
        clearSelection();
        resetSearch();
      }
    }
  }, [snapshots, filters.vaultId, filters.tag, searchTags, isSearching, anyUnlocked, clearSelection, resetSearch]);

  useEffect(() => {
    const trimmed = query.trim();
    if (!isSearching || !anyUnlocked) {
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
          const found = await api.searchEntries(trimmed, filters);
          if (!stale) {
            hitSnapshots.current = snapshots;
            setHits(found);
          }
        } catch (cause) {
          if (!stale) notifyError(t("Поиск не удался"), cause);
        } finally {
          if (!stale) setSearching(false);
        }
      })();
    }, 150);

    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [query, filters, isSearching, anyUnlocked, notifyError, snapshots]);

  // --- Список записей ----------------------------------------------------------

  const items = useMemo<ListItem[]>(() => {
    if (isSearching) {
      const visible = new Map<string, Set<string>>();
      return hits.filter((hit) => {
        const snapshot = snapshots[hit.vaultId];
        if (!snapshot || snapshot !== hitSnapshots.current[hit.vaultId]) return false;
        if (!visible.has(hit.vaultId)) {
          const bin = recycleBinIds(snapshot.root);
          visible.set(
            hit.vaultId,
            new Set(snapshot.entries.filter((entry) => !bin.has(entry.groupId)).map((entry) => entry.id)),
          );
        }
        return visible.get(hit.vaultId)?.has(hit.entry.id);
      });
    }
    if (view.kind === "vault") {
      const snapshot = snapshots[view.id];
      if (!snapshot) return [];
      const ids = groupId ? collectGroupIds(snapshot.root, groupId) : null;
      const bin = recycleBinIds(snapshot.root);
      const insideBin = !!groupId && bin.has(groupId);
      return snapshot.entries
        .filter((entry) => (!ids || ids.has(entry.groupId)) && (insideBin || !bin.has(entry.groupId)))
        .map((entry) => ({ vaultId: view.id, vaultName: snapshot.vault.name, entry }))
        .sort(byTitle);
    }
    if (view.kind === "all" || view.kind === "favorites" || view.kind === "recent") {
      const visible = Object.values(snapshots).flatMap((snapshot) => {
        const bin = recycleBinIds(snapshot.root);
        return snapshot.entries
          .filter((entry) => !bin.has(entry.groupId))
          .map((entry) => ({
            vaultId: snapshot.vault.id,
            vaultName: snapshot.vault.name,
            entry,
          }));
      });
      if (view.kind === "recent") {
        return recent.flatMap(
          ({ vaultId, entryId }) => visible.find((row) => row.vaultId === vaultId && row.entry.id === entryId) ?? [],
        );
      }
      return (view.kind === "favorites" ? visible.filter((row) => row.entry.favorite) : visible).sort(byTitle);
    }
    return [];
  }, [language, isSearching, hits, view, snapshots, groupId, recent]);

  const missingFavorite =
    !!selection &&
    view.kind === "favorites" &&
    !isSearching &&
    !items.some((row) => row.vaultId === selection.vaultId && row.entry.id === selection.entryId);
  useEffect(() => {
    if (missingFavorite) clearSelection();
  }, [missingFavorite, clearSelection]);

  const scopeTitle = useMemo(() => {
    if (isSearching) return hits.length >= 300 ? t("Первые 300 совпадений") : t("Результаты поиска");
    if (view.kind === "all") return t("Все базы");
    if (view.kind === "favorites") return t("Избранное");
    if (view.kind === "recent") return t("Недавние");
    if (view.kind === "vault") {
      if (!activeSnapshot) return t("База");
      if (!groupId) return activeSnapshot.vault.name;
      return findGroup(activeSnapshot.root, groupId)?.name ?? activeSnapshot.vault.name;
    }
    return "";
  }, [language, isSearching, hits.length, view, activeSnapshot, groupId]);

  const selectEntry = useCallback((item: ListItem) => {
    setDetailVersion((v) => v + 1);
    setDetail(null);
    setSelection({ vaultId: item.vaultId, entryId: item.entry.id, accessId: item.access?.id });
  }, []);

  useEffect(() => {
    if (!selection) {
      setDetail(null);
      setDetailLoading(false);
      return;
    }

    const request = ++detailRequest.current;
    let cancelled = false;
    setDetailLoading(true);
    void (async () => {
      try {
        const next = await api.entryDetail(selection.vaultId, selection.entryId);
        if (!cancelled && request === detailRequest.current) {
          setDetail(next);
          if (!next.inRecycleBin) remember(selection.vaultId, selection.entryId);
        }
      } catch (cause) {
        if (!cancelled && request === detailRequest.current) {
          setDetail(null);
          notifyError(t("Не удалось загрузить запись"), cause);
        }
      } finally {
        if (!cancelled && request === detailRequest.current) setDetailLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [selection, notifyError, remember]);

  useEffect(() => {
    if (isMock) return;
    let unlisten: (() => void) | undefined;

    let disposed = false;
    void listen("close-requested", () => closeHandler.current())
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        notifyError(t("Не удалось подключить обработчик закрытия окна"), new Error(t("События Tauri недоступны")));
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // --- Базы --------------------------------------------------------------------

  const addPaths = useCallback(
    async (paths: string[]) => {
      const added: VaultInfo[] = [];
      for (const path of paths) {
        try {
          added.push(await api.addVault(path));
        } catch (cause) {
          notifyError(t("Не удалось добавить {0}", path.split("/").pop() ?? path), cause);
        }
      }
      if (added.length === 0) return;

      await refresh();
      selectVault(added[0].id);
      toast.push({
        variant: "success",
        title: added.length === 1 ? t("База добавлена") : t("Добавлено баз: {0}", added.length),
      });
    },
    [refresh, selectVault, toast, notifyError],
  );

  const addVaults = useCallback(async () => {
    try {
      await addPaths(await dialogs.pickVaultFiles());
    } catch (cause) {
      notifyError(t("Не удалось выбрать файл"), cause);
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
    async (name: string, password: string, keyFile?: string): Promise<string | null> => {
      try {
        const path = await dialogs.pickSavePath(`${name}.kdbx`, true);
        // Пользователь передумал выбирать файл — диалог остаётся открытым.
        if (!path || expiredSession.current) return null;
        const request = osEpoch
          ? api.createVault(path, password, name, keyFile, osEpoch)
          : keyFile ? api.createVault(path, password, name, keyFile) : api.createVault(path, password, name);
        createRequest.current = request;
        const snapshot = await request;
        if (expiredSession.current) return null;
        applySnapshot(snapshot);
        setView({ kind: "vault", id: snapshot.vault.id });
        setGroupId(null);
        setSelection(null);
        setDetail(null);
        resetSearch();
        setNewVaultOpen(false);
        toast.push({ variant: "success", title: t("База создана"), description: snapshot.vault.format ?? undefined });
        return null;
      } catch (cause) {
        return errorMessage(cause);
      } finally {
        createRequest.current = null;
      }
    },
    [applySnapshot, osEpoch, toast],
  );

  const doLock = useCallback(
    async (id: string, discardChanges = false) => {
      try {
        await lock(id, discardChanges);
        if (!selectedRef.current || selectedRef.current.vaultId === id) {
          resetSearch();
          clearSelection();
        }
        toast.push({ variant: "info", title: t("База заблокирована") });
      } catch (cause) {
        notifyError(t("Не удалось заблокировать базу"), cause);
      }
    },
    [lock, toast, notifyError, resetSearch, clearSelection],
  );

  const blockLock = useCallback(() => {
    if (!changingData && !unlockRequest.current && !touchIdRequest.current && !saveQueue.current && !submissionRef.current)
      return false;
    toast.push({ variant: "info", title: t("Дождитесь завершения записи перед блокировкой") });
    return true;
  }, [changingData, toast]);

  const requestLock = useCallback(
    (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked || blockLock()) return;
      if (!vault.dirty) {
        void doLock(id);
        return;
      }
      setConfirm({
        title: t("Заблокировать базу?"),
        description: t("В базе «{0}» есть несохранённые изменения. При блокировке они будут потеряны.", vault.name),
        confirmLabel: t("Заблокировать"),
        destructive: true,
        action: () => doLock(id, true),
      });
    },
    [vaults, doLock, blockLock],
  );

  const doLockAll = useCallback(
    async (discardChanges = false) => {
      try {
        await lockAll(discardChanges);
        setHits([]);
        resetSearch();
        setSelection(null);
        setDetail(null);
        toast.push({ variant: "info", title: t("Все базы заблокированы") });
      } catch (cause) {
        notifyError(t("Не удалось заблокировать базы"), cause);
      }
    },
    [lockAll, toast, notifyError],
  );

  const requestLockAll = useCallback(() => {
    if (!anyUnlocked || blockLock()) return;
    if (!anyDirty) {
      void doLockAll();
      return;
    }
    setConfirm({
      title: t("Заблокировать все базы?"),
      description: t("В некоторых базах есть несохранённые изменения. При блокировке они будут потеряны."),
      confirmLabel: t("Заблокировать все"),
      destructive: true,
      action: () => doLockAll(true),
    });
  }, [anyUnlocked, anyDirty, doLockAll, blockLock]);

  const save = useCallback(
    (id: string, allowUpgrade = false, changeTitle?: string): Promise<void> => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked) return Promise.resolve();
      if (snapshotsRef.current[id]?.recoveryConflict) {
        toast.push({ variant: "info", title: t("Исходный файл изменился или недоступен. Сохраните восстановленные изменения в отдельную копию.") });
        return Promise.resolve();
      }
      setSaving(true);
      const previous = saveQueue.current;
      const task = (async () => {
        if (previous) await previous;
        try {
          const saved = await api.saveVault(id, allowUpgrade);
          setVaultInfo(saved);
          if (saved.dirty) {
            toast.push({
              variant: "info",
              title: changeTitle ?? t("База изменена"),
              description: t("Есть новые правки, которые нужно сохранить."),
            });
            return;
          }
          toast.push({
            variant: "success",
            title: changeTitle ?? t("База сохранена"),
            description: allowUpgrade
              ? t("Сохранено на диск в KDBX 4.1.")
              : changeTitle
                ? t("Сохранено на диск.")
                : undefined,
          });
          // Отправляем только успешно записанное содержимое файла.
          if (linkedVaults.has(id)) void syncVault(id);
        } catch (cause) {
          if (isAppError(cause) && cause.code === "upgrade_required") {
            if (changeTitle)
              toast.push({
                variant: "info",
                title: changeTitle,
                description: t("Изменения в памяти. Для записи необходимо обновить формат базы."),
              });
            setConfirm({
              title: t("Обновить формат базы?"),
              description:
                t("База сохранена в формате KDBX 4.0. Чтобы записать изменения, приложение обновит её до KDBX 4.1. ") +
                t("Новый файл открывается в KeePass 2.57+ и KeePassXC 2.7.7+, более старые версии его не прочитают."),
              confirmLabel: t("Обновить и сохранить"),
              action: () => save(id, true),
            });
          } else {
            toast.push({
              variant: "error",
              title: t("Не удалось сохранить базу"),
              description: t("{0} Изменения остаются в памяти. Повторите сохранение базы или сохраните копию.", errorMessage(cause)),
            });
          }
        }
      })();
      // Несколько подтверждённых действий могут успеть вызвать сохранение подряд.
      // Не теряем запросы на запись и не отправляем файл после неудачной записи.
      saveQueue.current = task;
      void task.finally(() => {
        if (saveQueue.current === task) {
          saveQueue.current = null;
          setSaving(false);
        }
      });
      return task;
    },
    [vaults, setVaultInfo, toast, linkedVaults, syncVault],
  );

  const persistChange = useCallback(
    async (id: string, title: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (settings.autoSave && vault?.canSave && !snapshotsRef.current[id]?.recoveryConflict) {
        await save(id, false, title);
      } else {
        toast.push({
          variant: "info",
          title,
          description: vault?.canSave
            ? t("Изменения в зашифрованном черновике. Сохраните базу на диск.")
            : t("Изменения в зашифрованном черновике. Сохраните копию в формате KDBX 4.1."),
        });
      }
    },
    [settings.autoSave, vaults, save, toast],
  );

  const saveAs = useCallback(
    async (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault || vault.locked) return;

      try {
        // По умолчанию копия предлагается рядом с исходным файлом.
        const stem = vault.path.replace(/\.kdbx$/i, "");
        const path = await dialogs.pickSavePath(`${stem}-copy.kdbx`, true);
        if (!path) return;
        const info = await api.saveVaultAs(id, path);
        await refresh();
        selectVault(info.id);
        toast.push({
          variant: "success",
          title: t("Копия сохранена"),
          description: info.format ? t("Формат: {0}", info.format) : undefined,
        });
      } catch (cause) {
        notifyError(t("Не удалось сохранить копию"), cause);
      }
    },
    [vaults, refresh, toast, notifyError, selectVault],
  );

  const requestRemoveVault = useCallback(
    (id: string) => {
      const vault = vaults.find((item) => item.id === id);
      if (!vault) return;
      const description = vault.locked && vault.dirty
        ? t("При удалении из списка зашифрованный черновик будет потерян. Сначала разблокируйте базу и сохраните её.")
        : vault.locked
          ? t("Файл базы остаётся на диске — он просто исчезнет из списка.")
          : t("База открыта: она будет заблокирована, несохранённые изменения потеряются. Файл базы остаётся на диске.");
      const touchIdNotice =
        touchIdStatuses[id]?.supported || ((isMac || isWindows()) && !isMock) ? biometricLabel(" Если для базы включён Touch ID, он отключится.") : "";
      setConfirm({
        title: t("Убрать «{0}» из списка?", vault.name),
        description: description + touchIdNotice,
        confirmLabel: t("Убрать"),
        destructive: true,
        action: async () => {
          await removeVault(id);
          if (vaults.length === 1 || (view.kind === "vault" && view.id === id)) {
            clearSelection();
            resetSearch();
            setView(vaults.length === 1 ? { kind: "welcome" } : { kind: "all" });
            setGroupId(null);
          }
        },
      });
    },
    [vaults, removeVault, view, clearSelection, touchIdStatuses],
  );

  // --- Записи ------------------------------------------------------------------

  const [recover, setRecover] = useState<DeletedItem | null>(null);
  const [undo, setUndo] = useState<UndoDeletion | null>(null);
  useEffect(() => {
    if (!undo) return;
    const timer = window.setTimeout(() => setUndo(null), 15000);
    return () => window.clearTimeout(timer);
  }, [undo]);
  useEffect(() => {
    if (undo && !snapshots[undo.vaultId]) setUndo(null);
    if (recover && !snapshots[recover.vaultId]) setRecover(null);
  }, [snapshots, undo, recover]);

  const modalOpen = Boolean(
    unlocking ||
      actionsVault ||
      bulkActive ||
      recover ||
      preferencesOpen ||
      reportOpen ||
      editor ||
      confirm ||
      groupDialog ||
      totpOpen ||
      newVaultOpen ||
      cloudOpen,
  );
  const browser = useBrowserRequest(vaults, modalOpen || changingData || loading, () => !expiredSession.current);
  const routedBrowserRequest = useRef<string | null>(null);
  useEffect(() => {
    const { request, targetVault, blocked, loadingChoices } = browser;
    if (!request || blocked || loadingChoices || !targetVault?.locked || routedBrowserRequest.current === request.id) return;
    routedBrowserRequest.current = request.id;
    selectVault(targetVault.id);
  }, [browser.request, browser.targetVault, browser.blocked, browser.loadingChoices, selectVault]);
  const {
    running: backgroundVault,
    runningRef: backgroundRef,
    checking,
    error: checkError,
  } = useBackgroundSync({
    config: syncConfig,
    vaults,
    paused: changingData || syncing.size > 0 || modalOpen || browser.reviewing || loading,
    onChanged: afterVaultSync,
    enabled: settings.backgroundSync,
  });
  const changing = (id: string) => backgroundRef.current === id || syncingRef.current.has(id);
  const mutationBlocked = (id: string) => {
    if (!changing(id)) return false;
    toast.push({ variant: "info", title: t("Дождитесь обновления этой базы") });
    return true;
  };

  // Auto-lock waits for any local write already dispatched before invalidating the session.
  async function vaultOperation(id: string, operation: () => Promise<void>) {
    if (changingData || changing(id) || expiredSession.current || createRequest.current || saveQueue.current) {
      throw new Error(t("Дождитесь завершения текущей операции"));
    }
    setGroupBusy(true);
    const task = operation();
    createRequest.current = task;
    try {
      await task;
    } finally {
      if (createRequest.current === task) createRequest.current = null;
      if (!expiredSession.current) setGroupBusy(false);
    }
  }

  async function unlockVault(id: string, password?: string, keyFile?: string): Promise<string | null> {
    if (expiredSession.current || unlockRequest.current || touchIdRequest.current || editor || changing(id)) {
      return t("Дождитесь завершения текущей операции");
    }
    const withTouchId = password === undefined;
    const status = touchIdStatuses[id];
    if (withTouchId && (!status?.available || !status.supported || !status.enabled)) {
      return biometricLabel("Touch ID недоступен. Введите мастер-пароль.");
    }
    biometricUnlock.current = withTouchId;
    setUnlocking(true);
    try {
      unlockRequest.current = unlock(
        id,
        password === undefined ? { epoch: status.epoch } : { password, keyFile, osEpoch },
        () => !expiredSession.current,
      );
      const serialized = await unlockRequest.current;
      if (expiredSession.current) return null;
      clearSelection();
      resetSearch();
      if (serialized) {
        const draft: EditorDraft = JSON.parse(serialized);
        setRestored(draft);
        setEditor(draft.state);
      }
      setView({ kind: "vault", id });
      setGroupId(null);
      toast.push({ variant: "success", title: t("База открыта") });
      return null;
    } catch (cause) {
      if (!withTouchId || (isAppError(cause) && cause.code === "recovery_failed")) return errorMessage(cause);
      if (!expiredSession.current) void refreshTouchId();
      return touchIdUnlockMessage(cause);
    } finally {
      unlockRequest.current = null;
      biometricUnlock.current = false;
      if (!expiredSession.current) setUnlocking(false);
    }
  }

  async function changeTouchId(id: string, action: TouchIdChange): Promise<string | null> {
    if (expiredSession.current || changingData || touchIdRequest.current || unlockRequest.current || changing(id)) {
      return t("Дождитесь завершения текущей операции");
    }
    const vault = vaults.find((item) => item.id === id);
    const status = touchIdStatuses[id];
    if (!vault || !status?.supported) return biometricLabel("Touch ID недоступен");
    if (action.kind === "enable") {
      if (vault.locked && !action.password) return t("Введите мастер-пароль");
      if (!status.available || vault.missing) return status.reason ? backendMessage(status.reason) : biometricLabel("Touch ID недоступен");
    }
    touchIdRequest.current = true;
    setTouchIdBusy(true);
    try {
      if (action.kind === "disable") await api.disableTouchId(id);
      else await api.enableTouchId(id, vault.locked ? action.password : undefined, status.epoch);
      return null;
    } catch (cause) {
      return isAppError(cause) ? backendMessage(cause.message) : biometricLabel("Не удалось изменить настройку Touch ID");
    } finally {
      if (!expiredSession.current) await refreshTouchId();
      touchIdRequest.current = false;
      if (!expiredSession.current) setTouchIdBusy(false);
    }
  }

  function openCloud() {
    if (backgroundRef.current || syncingRef.current.size) {
      toast.push({ variant: "info", title: t("Завершается синхронизация. Повторите через несколько секунд.") });
      return;
    }
    setCloudOpen(true);
  }

  async function restoreItem(item: DeletedItem, parentId: string) {
    const { vaultId, id, kind } = item;
    if (restoring || mutationBlocked(vaultId)) return;
    setRestoring(true);
    try {
      if (kind === "group") {
        applySnapshot(await api.restoreGroup(vaultId, id, parentId));
      } else {
        const current = await api.entryDetail(vaultId, id);
        if (!current.inRecycleBin) throw new Error(t("Запись уже восстановлена."));
        await api.moveEntry(vaultId, id, parentId);
        await reload(vaultId);
      }
      setRecover(null);
      setUndo(null);
      selectVault(vaultId);
      setGroupId(kind === "group" ? id : parentId === snapshots[vaultId]?.root.id ? null : parentId);
      if (kind === "entry") setSelection({ vaultId, entryId: id });
      await persistChange(vaultId, kind === "group" ? t("Группа восстановлена") : t("Запись восстановлена"));
    } catch (cause) {
      notifyError(t("Не удалось восстановить из корзины"), cause);
    } finally {
      setRestoring(false);
    }
  }
  const inTrash = activeSnapshot && groupId && recycleBinIds(activeSnapshot.root).has(groupId);
  const canCreate =
    !isSearching &&
    !unlocking &&
    !updatingEntry &&
    !restoring &&
    !saving &&
    !inTrash &&
    view.kind === "vault" &&
    activeSnapshot !== undefined &&
    !syncing.has(view.id) &&
    backgroundVault !== view.id;

  const openCreate = useCallback(() => {
    if (view.kind !== "vault") return;
    if (
      unlockRequest.current ||
      touchIdRequest.current ||
      syncingRef.current.has(view.id) ||
      backgroundRef.current === view.id ||
      saveQueue.current
    )
      return;
    const snapshot = snapshots[view.id];
    if (!snapshot) return;

    const group = groupId ? findGroup(snapshot.root, groupId) : null;
    const target = group && !recycleBinIds(snapshot.root).has(group.id) ? group.id : snapshot.root.id;
    setEditor({ mode: "create", vaultId: view.id, groupId: target });
  }, [view, snapshots, groupId]);

  const openEdit = useCallback(
    (accessId?: string) => {
      if (unlockRequest.current || updatingEntry || !selection || !detail || selection.entryId !== detail.id) return;
      if (syncingRef.current.has(selection.vaultId) || backgroundRef.current === selection.vaultId || saveQueue.current)
        return;
      setEditor({ mode: "edit", vaultId: selection.vaultId, entry: detail, accessId });
    },
    [selection, detail, updatingEntry],
  );

  // This association is deliberately absent from serialized editor drafts.
  const browserCreation = useRef<{ id: string; state: EditorState } | null>(null);
  const openBrowserEditor = (id: string, vaultId: string, initialUrl: string) => {
    const snapshot = snapshots[vaultId];
    if (!snapshot || changing(vaultId) || browser.blocked || expiredSession.current || browser.request?.id !== id) return;
    const state: EditorState = { mode: "create", vaultId, groupId: snapshot.root.id, initialUrl };
    browserCreation.current = { id, state };
    browser.closeReview();
    selectVault(vaultId);
    setEditor(state);
  };
  const finishBrowserCreation = useCallback((state: EditorState, entry: string | null) => {
    const target = browserCreation.current;
    if (!target || target.state !== state) return;
    browserCreation.current = null;
    // The Rust handler rechecks expiry, approval, vault and exact origin. A
    // disconnected tab must never invalidate a successful local save.
    void browserAccess.respond(target.id, entry, null, false).catch(() => undefined);
  }, []);

  const closeEditor = useCallback(() => {
    if (!editor || submissionRef.current) return;
    cancelCheckpoint();
    const id = editor.vaultId;
    const session = snapshotsRef.current[id]?.editorSession;
    const close = () => {
      finishBrowserCreation(editor, null);
      setEditor(null);
      setRestored(null);
    };
    if (!session) {
      close();
      return;
    }
    setEditorClosing(true);
    const task = api.checkpointEditor(id, session, ++editorSequence.current).then(() => {
      close();
      return null;
    }).catch((cause) => {
      notifyError(t("Не удалось удалить черновик редактора"), cause);
      return errorMessage(cause);
    });
    submissionRef.current = task;
    void task.then((failure) => {
      submissionRef.current = null;
      setEditorClosing(false);
      if (failure && draftRef.current) queueCheckpoint(draftRef.current);
    });
  }, [editor, cancelCheckpoint, notifyError, queueCheckpoint]);

  const submitEditor = useCallback(
    (input: EntryInput, groupId: string): Promise<string | null> => {
      if (!editor) return Promise.resolve(t("Редактор закрыт"));
      if (submissionRef.current) return submissionRef.current;
      const { vaultId } = editor;
      cancelCheckpoint();
      const session = snapshotsRef.current[vaultId]?.editorSession;
      const checkpoint = session ? [{ session, sequence: ++editorSequence.current }] as const : [] as const;
      // После удаления доступа номера полей KDBX меняются. Переводим id
      // активной строки формы в её номер в записываемой версии базы.
      const draft = draftRef.current;
      const row =
        editor.mode === "edit" && input.kind === "server" && draft
          ? draft.device.accounts.findIndex((user) => user.id === draft.activeAccount)
          : -1;
      const task = (async () => {
        let changed: EntryDetailDto;
        try {
          changed =
            editor.mode === "create"
              ? await api.createEntry(vaultId, groupId, input, ...checkpoint)
              : await api.updateEntry(
                  vaultId,
                  editor.entry.id,
                  input,
                  groupId !== editor.entry.groupId ? groupId : undefined,
                  ...checkpoint,
                );
        } catch (cause) {
          return errorMessage(cause);
        }

        // После применения мутации повторная отправка формы создаст дубликат.
        // Даже при ошибке записи или обновления списка оставляем правки в базе.
        setRestored(null);
        selectVault(vaultId);
        setGroupId(changed.groupId === snapshots[vaultId]?.root.id ? null : changed.groupId);
        setSelection({ vaultId, entryId: changed.id, accessId: row < 0 ? undefined : String(row + 1) });
        setDetailVersion((v) => v + 1);
        setDetail(changed);
        await reload(vaultId);
        await persistChange(vaultId, editor.mode === "create" ? t("Запись создана") : t("Запись обновлена"));
        finishBrowserCreation(editor, expiredSession.current ? null : changed.id);
        setEditor(null);
        return null;
      })();
      submissionRef.current = task;
      void task.then((failure) => {
        if (submissionRef.current === task) submissionRef.current = null;
        if (failure && draftRef.current) queueCheckpoint(draftRef.current);
      });
      return task;
    },
    [editor, snapshots, reload, selectVault, persistChange, cancelCheckpoint, queueCheckpoint],
  );

  const requestDeleteEntry = useCallback(() => {
    if (!selection || !detail || selection.entryId !== detail.id) return;
    const snapshot = snapshots[selection.vaultId];
    const permanent = detail.inRecycleBin || !snapshot?.recycleBinEnabled;

    setConfirm({
      title: permanent ? t("Удалить запись навсегда?") : t("Удалить запись?"),
      description: permanent
        ? t("Запись «{0}» и её вложения будут удалены без возможности восстановления.", detail.title)
        : t("Запись «{0}» переместится в корзину базы.", detail.title),
      confirmLabel: permanent ? t("Удалить навсегда") : t("В корзину"),
      destructive: true,
      action: async () => {
        await api.deleteEntry(selection.vaultId, selection.entryId);
        setConfirm(null);
        clearSelection();
        await reload(selection.vaultId);
        setUndo(
          permanent
            ? null
            : {
                kind: "entry",
                vaultId: selection.vaultId,
                id: selection.entryId,
                name: detail.title,
                parentId: detail.groupId,
              },
        );
        await persistChange(selection.vaultId, permanent ? t("Запись удалена") : t("Запись перемещена в корзину"));
      },
    });
  }, [selection, detail, snapshots, clearSelection, reload, persistChange]);

  const restoreHistory = useCallback(
    async (index: number) => {
      if (!selection || updatingEntry) return;
      setUpdatingEntry(true);
      try {
        const updated = await api.restoreEntry(selection.vaultId, selection.entryId, index);
        if (selectedRef.current === selection) {
          // Номера доступов относятся к одной версии. Старый выбор и код TOTP
          // не должны попасть к другому пользователю после восстановления.
          setDetailVersion((v) => v + 1);
          setSelection({ vaultId: selection.vaultId, entryId: selection.entryId });
          setDetail(updated);
        }
        await reload(selection.vaultId);
        await persistChange(selection.vaultId, t("Версия восстановлена"));
      } catch (cause) {
        notifyError(t("Не удалось восстановить версию"), cause);
      } finally {
        setUpdatingEntry(false);
      }
    },
    [selection, updatingEntry, reload, persistChange, notifyError],
  );

  const addAttachment = useCallback(async () => {
    if (!selection || updatingEntry) return;
    setUpdatingEntry(true);
    try {
      const path = await dialogs.pickFile();
      if (!path || selectedRef.current !== selection) return;
      const updated = await api.addAttachment(selection.vaultId, selection.entryId, path);
      if (selectedRef.current === selection) setDetail(updated);
      await reload(selection.vaultId);
      await persistChange(selection.vaultId, t("Файл добавлен"));
    } catch (cause) {
      notifyError(t("Не удалось добавить файл"), cause);
    } finally {
      setUpdatingEntry(false);
    }
  }, [selection, updatingEntry, reload, persistChange, notifyError]);

  const exportAttachment = useCallback(
    async (name: string) => {
      if (!selection) return;
      try {
        const path = await dialogs.pickSavePath(name);
        if (!path) return;
        await api.exportAttachment(selection.vaultId, selection.entryId, name, path);
        toast.push({ variant: "success", title: t("Файл сохранён на диск") });
      } catch (cause) {
        notifyError(t("Не удалось сохранить файл"), cause);
      }
    },
    [selection, toast, notifyError],
  );

  const removeAttachment = useCallback(
    (name: string) => {
      if (!selection) return;
      setConfirm({
        title: t("Удалить вложение «{0}»?", name),
        description: t("Файл будет удалён из базы без возможности восстановления."),
        confirmLabel: t("Удалить"),
        destructive: true,
        action: async () => {
          const updated = await api.removeAttachment(selection.vaultId, selection.entryId, name);
          if (selectedRef.current === selection) setDetail(updated);
          await reload(selection.vaultId);
          await persistChange(selection.vaultId, t("Вложение удалено"));
        },
      });
    },
    [selection, reload, persistChange],
  );

  async function toggleFavorite() {
    if (!selection || !detail || detail.inRecycleBin || changingData || mutationBlocked(selection.vaultId)) return;
    const { vaultId, entryId } = selection;
    const favorite = !detail.favorite;
    setUpdatingEntry(true);
    try {
      await api.setFavorite(vaultId, entryId, favorite);
      if (selectedRef.current === selection) {
        if (view.kind === "favorites" && !isSearching && !favorite) clearSelection();
        else {
          setDetail({ ...detail, favorite, history: [] });
          try {
            const updated = await api.entryDetail(vaultId, entryId);
            if (selectedRef.current === selection) setDetail(updated);
          } catch (cause) {
            notifyError(t("Не удалось обновить историю записи"), cause);
          }
        }
      }
      await reload(vaultId);
      await persistChange(vaultId, favorite ? t("Добавлено в избранное") : t("Удалено из избранного"));
    } catch (cause) {
      notifyError(t("Не удалось изменить избранное"), cause);
    } finally {
      setUpdatingEntry(false);
    }
  }

  async function quickCopy(item: ListItem, field: QuickField) {
    const { vaultId, entry, access } = item;
    if (
      !isSearching ||
      !items.includes(item) ||
      !snapshots[vaultId] ||
      changing(vaultId) ||
      updatingEntry ||
      (entry.kind === "server" && !access)
    )
      return;
    const label = { username: t("Логин"), password: t("Пароль"), totp: t("Код TOTP") }[field];
    try {
      const timeout = field === "username" ? 0 : settings.clipboardSeconds;
      await api.copyEntryField(vaultId, entry.id, access?.id ?? null, field, timeout, access ?? null);
      if (expiredSession.current || snapshotsRef.current[vaultId] !== snapshots[vaultId]) return;
      remember(vaultId, entry.id);
      toast.push({
        variant: "success",
        title: label + t(" скопирован"),
        description: timeout ? t("Буфер очистится через ") + timeout + t(" с") : undefined,
      });
    } catch (cause) {
      notifyError(t("Не удалось скопировать"), cause);
    }
  }

  const copy = useCallback(
    async (value: string, label: string, secret: boolean) => {
      if (!value) return;
      try {
        await api.copySecret(value, secret ? settings.clipboardSeconds : 0);
        toast.push({
          variant: "success",
          title: t("Скопировано в буфер"),
          description: secret ? t("{0} · буфер очистится через {1} с", label, settings.clipboardSeconds) : label,
        });
      } catch (cause) {
        notifyError(t("Не удалось скопировать"), cause);
      }
    },
    [toast, notifyError, settings.clipboardSeconds],
  );

  const openUrl = useCallback(
    async (url: string) => {
      try {
        await api.openUrl(url);
      } catch (cause) {
        notifyError(t("Не удалось открыть ссылку"), cause);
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
      if (!name || groupBusy) return;
      setGroupBusy(true);
      try {
        const snapshot =
          groupDialog.mode === "create"
            ? await api.createGroup(view.id, groupDialog.parentId, name)
            : await api.renameGroup(view.id, groupDialog.groupId, name);
        applySnapshot(snapshot);
        setGroupDialog(null);
        await persistChange(view.id, groupDialog.mode === "create" ? t("Группа создана") : t("Группа переименована"));
      } catch (cause) {
        notifyError(t("Не удалось сохранить группу"), cause);
      } finally {
        setGroupBusy(false);
      }
    },
    [groupDialog, groupName, groupBusy, view, applySnapshot, persistChange, notifyError],
  );

  const requestDeleteGroup = useCallback(
    (id: string, name: string) => {
      if (view.kind !== "vault") return;
      const permanent = !activeSnapshot?.recycleBinEnabled || recycleBinIds(activeSnapshot.root).has(id);
      const count = activeSnapshot ? (findGroup(activeSnapshot.root, id)?.entryCount ?? 0) : 0;
      setConfirm({
        title: permanent ? t("Удалить группу «{0}» навсегда?", name) : t("Удалить группу «{0}»?", name),
        description: permanent
          ? t("Группа и все вложенные группы будут удалены безвозвратно. Записей внутри — {0}.", count)
          : t("Группа и все записи в ней переместятся в корзину. Записей внутри — {0}.", count),
        confirmLabel: permanent ? t("Удалить навсегда") : t("В корзину"),
        destructive: true,
        action: async () => {
          applySnapshot(await api.deleteGroup(view.id, id));
          setGroupId(null);
          clearSelection();
          const parentId = activeSnapshot && parentOf(activeSnapshot.root, id);
          setUndo(!permanent && parentId ? { kind: "group", vaultId: view.id, id, name, parentId } : null);
          await persistChange(view.id, t("Группа удалена"));
        },
      });
    },
    [view, activeSnapshot, clearSelection, applySnapshot, persistChange],
  );

  // --- Подтверждения -----------------------------------------------------------

  const runConfirm = useCallback(async () => {
    if (!confirm) return;
    setConfirmBusy(true);
    try {
      await confirm.action();
      setConfirm((current) => (current === confirm ? null : current));
    } catch (cause) {
      notifyError(confirm.title, cause);
    } finally {
      setConfirmBusy(false);
    }
  }, [confirm, notifyError]);

  closeHandler.current = () => {
    if (checkingClose.current || expiredSession.current) return;
    if (
      submissionRef.current ||
      saveQueue.current ||
      changingData ||
      loading ||
      unlockRequest.current ||
      touchIdRequest.current ||
      createRequest.current ||
      backgroundRef.current ||
      syncingRef.current.size
    ) {
      toast.push({ variant: "info", title: t("Дождитесь завершения операции перед выходом") });
      return;
    }

    checkingClose.current = true;
    const epoch = closeEpoch.current;
    void (async () => {
      try {
        const dirty = (await api.listVaults()).some((vault) => !vault.locked && vault.dirty);
        if (expiredSession.current || epoch !== closeEpoch.current) return;
        if (submissionRef.current || saveQueue.current || backgroundRef.current || syncingRef.current.size) {
          toast.push({ variant: "info", title: t("Дождитесь завершения сохранения") });
          return;
        }
        if (dirty || draftChanged(draftRef.current)) {
          setConfirm({
            title: t("Закрыть приложение?"),
            description:
              t("Есть несохранённые изменения в редакторе или открытых базах. Вернитесь к работе, чтобы сохранить их, или подтвердите выход с удалением этих черновиков."),
            confirmLabel: t("Закрыть без сохранения"),
            destructive: true,
            action: () => {
              cancelCheckpoint();
              return api.quit(true);
            },
          });
        } else {
          cancelCheckpoint();
          await api.quit();
        }
      } catch (cause) {
        notifyError(t("Не удалось проверить сохранение перед выходом"), cause);
      } finally {
        checkingClose.current = false;
      }
    })();
  };

  // --- Горячие клавиши и автоблокировка -----------------------------------------

  const saveTarget = selection ? vaults.find((v) => v.id === selection.vaultId) : activeVault;
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.metaKey && !event.ctrlKey) return;

      const key = event.key.toLowerCase();
      if (browser.reviewing && ["f", "n", "s", "l", "o"].includes(key)) {
        event.preventDefault();
        return;
      }
      if (modalOpen) return;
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
        else if (saveTarget && !saveTarget.locked) requestLock(saveTarget.id);
      } else if (key === "o") {
        event.preventDefault();
        void addVaults();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modalOpen, browser.reviewing, canCreate, openCreate, activeVault, saveTarget, save, saveAs, requestLock, requestLockAll, addVaults]);

  // Карточка из общего поиска может принадлежать другой базе. Изменение
  // выбора само по себе не должно перезапускать таймер бездействия.
  const idleVaultId = useRef<string | null>(null);
  idleVaultId.current = editor?.vaultId ?? selection?.vaultId ?? activeVault?.id ?? null;
  const captureDraft = useCallback((): LockDraft => {
    expiredSession.current = true;
    const draft = draftRef.current;
    const id = draft?.state.vaultId;
    const session = id ? snapshotsRef.current[id]?.editorSession : undefined;
    const handoff = id && session && draft ? {
      id,
      session,
      // Use the submit sequence so a committed submission wins over its form.
      sequence: submissionRef.current ? editorSequence.current : ++editorSequence.current,
      text: draftChanged(draft) ? JSON.stringify(draft) : undefined,
    } : undefined;
    cancelCheckpoint();
    return { vaultId: idleVaultId.current, draft, handoff };
  }, [cancelCheckpoint]);
  useEffect(() => {
    captureLockDraft.current = captureDraft;
    return () => { captureLockDraft.current = null; };
  }, [captureDraft, captureLockDraft]);
  const needsIdleLock = !!actionsVault || unlocking || touchIdBusy || anyUnlocked || preferencesOpen || totpOpen || newVaultOpen || cloudOpen;
  useEffect(() => {
    if (!needsIdleLock) return;
    let deadline = Date.now() + idleLockMs;
    let expired = false;
    const expire = () => {
      if (expired || expiredSession.current) return;
      expired = true;
      onIdle(
        captureDraft(),
        submissionRef.current,
        unlockRequest.current,
        createRequest.current,
        biometricUnlock.current || touchIdRequest.current,
      );
    };
    let timer = window.setTimeout(expire, idleLockMs);
    const check = () => {
      if (Date.now() >= deadline) expire();
    };
    const reset = () => {
      check();
      if (expired) return;
      deadline = Date.now() + idleLockMs;
      window.clearTimeout(timer);
      timer = window.setTimeout(expire, idleLockMs);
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
  }, [needsIdleLock, onIdle, idleLockMs, captureDraft]);

  // --- Отрисовка ---------------------------------------------------------------

  const showList =
    isSearching ||
    view.kind === "favorites" ||
    view.kind === "recent" ||
    view.kind === "all" ||
    (view.kind === "vault" && activeVault !== undefined && !activeVault.locked);

  const emptyTitle = isSearching
    ? t("Ничего не найдено")
    : view.kind === "favorites"
      ? t("Нет избранных записей")
      : view.kind === "recent"
        ? t("Нет недавних записей")
        : t("Записей пока нет");
  const emptyDescription = isSearching
    ? t("Попробуйте другой запрос или разблокируйте больше баз — поиск идёт только по открытым.")
    : view.kind === "favorites"
      ? t("Нажмите звезду в карточке записи открытой базы.")
      : view.kind === "recent"
        ? t("Здесь появятся последние 20 открытых записей. При блокировке базы её записи исчезнут.")
        : t("Создайте первую запись — она появится здесь.");

  const selectedVaultName = selection ? (snapshots[selection.vaultId]?.vault.name ?? "") : "";

  return (
    <div
      inert={unlocking}
      className="flex h-full flex-col"
      style={{ "--titlebar-inset": isMac ? "78px" : "0px" } as CSSProperties}
    >
      <div className="shrink-0" inert={browser.reviewing}>
        <Toolbar
          filters={filters}
          vaults={vaults}
          tags={searchTags}
          onFiltersChange={(next) => {
            clearSelection();
            setFilters(next);
          }}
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
          onOpenSettings={() => setPreferencesOpen(true)}
          onOpenCloud={openCloud}
          syncStatus={
            !settings.backgroundSync || !syncConfig?.account
              ? null
              : backgroundVault
                ? { kind: "receiving", message: t("Получаем обновление базы…") }
                : checking
                  ? { kind: "checking", message: t("Проверяем облачные версии…") }
                  : checkError
                    ? { kind: "error", message: t("Не удалось проверить облако. ") + backendMessage(checkError) }
                    : null
          }
          onLockAll={requestLockAll}
          canLockAll={anyUnlocked}
          theme={theme}
          onCycleTheme={cycle}
        />

        {monitoringFailed && (
          <p role="alert" className="px-4 py-2 text-sm text-destructive">
            {t("Windows не передаёт все события блокировки или сна. Блокируйте базы вручную перед уходом и перезапустите Passmanager.")}
          </p>
        )}
        {firstRun.step === "browser" && initialized && anyUnlocked && !modalOpen && !browser.request && (
          <BrowserSetup onFinish={() => firstRun.advance("done")} />
        )}
        <BrowserRequestBanner state={browser} />
      </div>

      <div className="flex min-h-0 flex-1" inert={browser.reviewing}>
        {/* Список приходит раньше снимков. Не даём начальному выбору затереть первый клик. */}
        <Sidebar
          vaults={initialized ? vaults : []}
          snapshots={snapshots}
          sync={syncByVault}
          view={view}
          groupId={groupId}
          onSelectAll={selectAll}
          onQuickView={(kind) => {
            clearSelection();
            resetSearch();
            setView({ kind });
            setGroupId(null);
          }}
          reportDisabled={!anyUnlocked || changingData || !!backgroundVault || syncing.size > 0}
          onReport={() => setReportOpen(true)}
          onSelectVault={selectVault}
          onSelectGroup={(id) => {
            clearSelection();
            resetSearch();
            setGroupId(id);
          }}
          onVaultActions={(id) => {
            if (!changingData && !mutationBlocked(id)) setActionsId(id);
          }}
          onCreateGroup={(parentId) => {
            if (activeVault && mutationBlocked(activeVault.id)) return;
            setGroupName("");
            setGroupDialog({ mode: "create", parentId });
          }}
          onRenameGroup={(id, name) => {
            if (activeVault && mutationBlocked(activeVault.id)) return;
            setGroupName(name);
            setGroupDialog({ mode: "rename", groupId: id });
          }}
          onRestoreGroup={(group) => {
            if (activeVault && !mutationBlocked(activeVault.id))
              setRecover({ kind: "group", id: group.id, name: group.name, vaultId: activeVault.id });
          }}
          onDeleteGroup={(id, name) => {
            if (activeVault && !mutationBlocked(activeVault.id)) requestDeleteGroup(id, name);
          }}
        />

        <main className="flex min-w-0 flex-1 flex-col">
          {undo && snapshots[undo.vaultId] && (
            <div
              role="status"
              className="flex items-center justify-between gap-2 border-b border-border bg-muted px-3 py-1 text-sm"
            >
              <span className="truncate">{t("В корзине ·")} {undo.name}</span>
              <Button
                size="sm"
                disabled={restoring || syncing.has(undo.vaultId) || backgroundVault === undo.vaultId || saving}
                onClick={() => void restoreItem(undo, undo.parentId)}
              >
                {t("Отменить удаление")}
              </Button>
            </div>
          )}
          {vaults
            .filter((v) => v.dirty && (isSearching || v.id !== activeVault?.id))
            .map((v) => {
              const canSave = v.canSave && !snapshots[v.id]?.recoveryConflict;
              return <div
                key={v.id}
                className="flex items-center justify-between gap-2 border-b border-border bg-warning/10 px-3 py-1 text-xs"
              >
                <span className="truncate">
                  {v.name} · {v.locked ? t("зашифрованный черновик") : t("изменения не сохранены на диск")}
                </span>
                <Button
                  size="sm"
                  disabled={saving}
                  onClick={() => (v.locked ? selectVault(v.id) : void (canSave ? save(v.id) : saveAs(v.id)))}
                >
                  {v.locked ? t("Разблокировать") : canSave ? t("Сохранить базу") : t("Сохранить копию")}
                </Button>
              </div>;
            })}
          {activeSnapshot?.recoveryConflict && (
            <p role="status" className="border-b border-border bg-warning/10 px-3 py-2 text-xs">
              {t("Исходный файл изменился или недоступен. Сохраните восстановленные изменения в отдельную копию.")}
            </p>
          )}
          {!isSearching && activeVault && !activeVault.locked ? (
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
                  title={t("Формат KDBX 3.x не поддерживает сохранение. Сделайте копию в KDBX 4.1.")}
                >
                  {t("Только чтение")}
                </span>
              ) : null}
              {activeVault.dirty ? (
                <span className="shrink-0 text-xs text-warning" role="status">
                  {t("● Не сохранено на диск")}
                </span>
              ) : (
                <span className="shrink-0 text-xs text-muted-foreground" role="status">
                  {t("На диске сохранено")}
                </span>
              )}

              <div className="ml-auto flex shrink-0 items-center gap-1">
                {activeVault.canSave ? (
                  <Button
                    variant={activeVault.dirty ? "primary" : "secondary"}
                    size="sm"
                    onClick={() => void save(activeVault.id)}
                    disabled={saving || !activeVault.dirty || activeSnapshot?.recoveryConflict}
                    aria-busy={saving}
                    title={isMac ? t("Сохранить (⌘S)") : t("Сохранить (Ctrl+S)")}
                  >
                    <Save className="h-3.5 w-3.5" aria-hidden="true" />
                    {saving ? t("Сохраняем…") : t("Сохранить")}
                  </Button>
                ) : null}
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void saveAs(activeVault.id)}
                  title={t("Сохранить копию в новом файле")}
                >
                  <FolderOutput className="h-3.5 w-3.5" aria-hidden="true" />
                  {activeVault.canSave ? t("Сохранить как…") : t("Сохранить как KDBX 4.1…")}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => requestLock(activeVault.id)}
                  title={t("Заблокировать (⌘L)")}
                >
                  <Lock className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("Заблокировать")}
                </Button>
              </div>
            </div>
          ) : null}

          <div className="flex min-h-0 flex-1">
            {!initialized ? (
              <p role="status" className="m-auto text-sm text-muted-foreground">
                {t("Загружаем базы…")}
              </p>
            ) : view.kind === "welcome" || vaults.length === 0 ? (
              <Welcome
                guide={firstRun.step !== "done"}
                onOpenCloud={openCloud}
                onAddVaults={() => void addVaults()}
                onCreateVault={() => setNewVaultOpen(true)}
              />
            ) : activeVault && activeVault.locked && !(isSearching && anyUnlocked) ? (
              <UnlockPanel
                key={activeVault.id}
                vault={activeVault}
                touchId={touchIdStatuses[activeVault.id]}
                onUnlock={(password, keyFile) => unlockVault(activeVault.id, password, keyFile)}
                onUnlockTouchId={() => unlockVault(activeVault.id)}
                onRemove={() => requestRemoveVault(activeVault.id)}
                onDiscardDraft={() => setConfirm({
                  title: t("Удалить зашифрованный черновик?"),
                  description: t("Несохранённые изменения в черновике будут удалены."),
                  confirmLabel: t("Удалить черновик"),
                  destructive: true,
                  action: async () => { await lock(activeVault.id, true); },
                })}
              />
            ) : !anyUnlocked ? (
              <NoUnlocked vaults={vaults} onSelect={selectVault} />
            ) : showList ? (
              <>
                <EntryList
                  bulk={activeSnapshot && !activeSnapshot.vault.locked && !isSearching && !inTrash ? {
                    scope: JSON.stringify([activeSnapshot.vault.id, groupId, activeSnapshot.editorSession]),
                    source: activeSnapshot,
                    targets: snapshots,
                    disabled: changingData || !!backgroundVault || syncing.size > 0 || loading,
                    onActiveChange: setBulkActive,
                    onApply: async (request) => {
                      const source = request.vaultId;
                      const target = request.action.kind === "copy" ? request.action.targetVaultId : source;
                      if (source !== activeSnapshot.vault.id || !snapshotsRef.current[source] ||
                        !snapshotsRef.current[target] || changing(source) || changing(target)) {
                        throw new Error(t("Дождитесь завершения текущей операции"));
                      }
                      await vaultOperation(target, async () => {
                        const next = await applyBulk(request);
                        if (expiredSession.current) return;
                        applySnapshot(next);
                        if (target === source) {
                          clearSelection();
                          setUndo(null);
                        }
                        if (next.vault.dirty) await persistChange(next.vault.id, t("Изменения применены"));
                      });
                    },
                  } : undefined}
                  isSearch={isSearching}
                  title={scopeTitle}
                  items={items}
                  selected={selection}
                  onSelect={(item) => {
                    if (!mutationBlocked(item.vaultId)) selectEntry(item);
                  }}
                  loading={loading || searching}
                  showVault={isSearching || view.kind !== "vault"}
                  onQuickCopy={quickCopy}
                  quickCopyDisabled={!!backgroundVault || syncing.size > 0 || loading || updatingEntry}
                  canCreate={canCreate}
                  onCreate={openCreate}
                  emptyTitle={emptyTitle}
                  emptyDescription={emptyDescription}
                />
                <EntryDetail
                  key={JSON.stringify([selection?.vaultId, selection?.entryId, selection?.accessId, detailVersion])}
                  accessId={selection?.accessId}
                  syncing={
                    !!selection &&
                    (cloudBusy || backgroundVault === selection.vaultId || syncing.has(selection.vaultId))
                  }
                  favoriteBusy={changingData}
                  onFavorite={() => void toggleFavorite()}
                  detail={missingFavorite ? null : detail}
                  loading={detailLoading}
                  vaultId={selection?.vaultId ?? null}
                  vaultName={selectedVaultName}
                  onEdit={openEdit}
                  onRecover={() => {
                    if (selection && detail?.inRecycleBin)
                      setRecover({
                        kind: "entry",
                        id: selection.entryId,
                        name: detail.title,
                        vaultId: selection.vaultId,
                      });
                  }}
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
          autoSave={settings.autoSave}
          canSave={vaults.find((vault) => vault.id === editor.vaultId)?.canSave ?? false}
          groups={editor ? (snapshots[editor.vaultId]?.root ?? null) : null}
          closing={editorClosing}
          onDraftChange={queueCheckpoint}
          onClose={closeEditor}
          onSubmit={submitEditor}
        />
      )}

      {recover && snapshots[recover.vaultId] && (
        <RestoreDialog
          item={recover}
          root={snapshots[recover.vaultId].root}
          busy={restoring}
          onClose={() => setRecover(null)}
          onRestore={(parent) => void restoreItem(recover, parent)}
        />
      )}
      {preferencesOpen && (
        <PreferencesDialog
          open={!newVaultOpen}
          onCreateVault={() => setNewVaultOpen(true)}
          settings={settings}
          onSave={setSettings}
          onClose={() => setPreferencesOpen(false)}
          vaults={vaults}
          touchIdStatuses={touchIdStatuses}
          touchIdBusy={touchIdBusy}
          onChangeTouchId={changeTouchId}
        />
      )}
      {actionsVault && <VaultActions key={actionsVault.id} vault={actionsVault}
        snapshot={snapshots[actionsVault.id]} sync={syncByVault[actionsVault.id]} onClose={() => setActionsId(null)}
        onRemove={() => { setActionsId(null); requestRemoveVault(actionsVault.id); }}
        onRename={(name) => vaultOperation(actionsVault.id, async () => {
          const snapshot = await api.renameVault(actionsVault.id, name);
          if (expiredSession.current) return;
          applySnapshot(snapshot);
          if (snapshot.vault.dirty) await persistChange(actionsVault.id, t("База переименована"));
        })}
        onChange={(keys) => vaultOperation(actionsVault.id, async () => {
          const id = actionsVault.id;
          const changed = await api.changeVaultCredentials(id, keys).finally(() => {
            if (!expiredSession.current) void refreshTouchId();
          });
          if (expiredSession.current) return;
          setVaultInfo(changed);
          toast.push({ variant: "success", title: t("Ключи базы изменены") });
          if (linkedVaults.has(id)) void syncVault(id);
        })}
      />}
      <NewVaultDialog open={newVaultOpen} onClose={() => setNewVaultOpen(false)} onCreate={createVault} />

      {reportOpen && (
        <PasswordReport
          incomplete={vaults.some((v) => !v.locked && !snapshots[v.id])}
          snapshots={snapshots}
          onClose={() => setReportOpen(false)}
          onSelect={(vaultId, entryId, accessId) => {
            setReportOpen(false);
            selectVault(vaultId);
            setSelection({ vaultId, entryId, accessId });
            setDetailVersion((v) => v + 1);
          }}
        />
      )}
      {cloudOpen && (
        <CloudDialog
          open={cloudOpen}
          onClose={() => setCloudOpen(false)}
          vaults={vaults}
          config={syncConfig}
          onBusyChange={setCloudBusy}
          onChanged={afterVaultSync}
        />
      )}

      <TotpGenerator
        open={totpOpen}
        onClose={() => setTotpOpen(false)}
        onCopy={(value, label, secret) => void copy(value, label, secret)}
      />

      <Dialog
        open={groupDialog !== null}
        onClose={() => {
          if (!groupBusy) setGroupDialog(null);
        }}
        size="sm"
        title={groupDialog?.mode === "rename" ? t("Переименовать группу") : t("Новая группа")}
        footer={
          <>
            <Button variant="ghost" disabled={groupBusy} onClick={() => setGroupDialog(null)}>
              {t("Отмена")}
            </Button>
            <Button
              type="submit"
              form="group-form"
              variant="primary"
              disabled={groupBusy || groupName.trim().length === 0}
            >
              {groupDialog?.mode === "rename" ? t("Переименовать") : t("Создать")}
            </Button>
          </>
        }
      >
        <form id="group-form" onSubmit={(event) => void submitGroup(event)}>
          <Field label={t("Название группы")} htmlFor="group-name">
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
        confirmLabel={confirm?.confirmLabel ?? t("Подтвердить")}
        destructive={confirm?.destructive}
        busy={confirmBusy}
      />
      {browser.reviewing && <BrowserRequestDialog key={browser.request?.id} state={browser} onCreate={openBrowserEditor} />}
    </div>
  );
}

function NoUnlocked({ vaults, onSelect }: { vaults: VaultInfo[]; onSelect: (id: string) => void }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
      <Lock className="h-9 w-9 text-muted-foreground" aria-hidden="true" />
      <div className="space-y-1">
        <p className="text-sm font-medium">{t("Нет открытых баз")}</p>
        <p className="max-w-xs text-xs leading-relaxed text-muted-foreground">
          {t("Разблокируйте базу, чтобы просматривать записи и искать по ним.")}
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
