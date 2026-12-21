import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Cloud, History, Link2, LogOut, Monitor, RefreshCw, Trash2, Unlink } from "lucide-react";

import { api, dialogs } from "../lib/api";
import { errorMessage } from "../lib/errors";
import type { DeviceInfo, RemoteRevision, RemoteVault, SyncConfigInfo, VaultInfo, VaultSyncStatus } from "../lib/types";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";
import { useToast } from "./ui/Toast";

interface CloudDialogProps {
  open: boolean;
  onClose: () => void;
  vaults: VaultInfo[];
  config: SyncConfigInfo | null;
  /** Вызывается после каждой операции: приложение перечитывает базы и состояние синхронизации. */
  onChanged: (changed?: string[]) => Promise<void>;
}

const ACTION_LABELS: Record<string, string> = {
  upToDate: "Синхронизировано",
  pushed: "Изменения отправлены",
  pulled: "Получена новая версия",
  merged: "Конфликт разрешён слиянием",
  keptBoth: "Сохранены обе версии",
  skipped: "Есть несохранённые изменения",
};

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} Б`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} КБ`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} МБ`;
}

function formatDate(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString("ru-RU");
}

/** Описание результата синхронизации для показа пользователю. */
export function describeSync(status: VaultSyncStatus): string {
  if (status.lastError) return status.lastError;
  const parts: string[] = [];
  if (status.lastAction) parts.push(ACTION_LABELS[status.lastAction] ?? status.lastAction);
  if (status.merge) {
    const report = status.merge;
    const counts = [
      report.entriesUpdated > 0 ? `обновлено ${report.entriesUpdated}` : null,
      report.entriesCreated > 0 ? `добавлено ${report.entriesCreated}` : null,
      report.entriesDeleted > 0 ? `удалено ${report.entriesDeleted}` : null,
    ].filter(Boolean);
    if (counts.length > 0) parts.push(`записей: ${counts.join(", ")}`);
  }
  if (status.conflictCopy) parts.push(`вторая версия сохранена в ${status.conflictCopy}`);
  if (status.lastWarning) parts.push(status.lastWarning);
  return parts.join(" · ");
}

function statusLine(status: VaultSyncStatus): string {
  if (status.lastError) return status.lastError;
  if (status.conflictCopy) return "Конфликт — выберите основную версию";
  if (status.localChanged) return "Есть неотправленные изменения";
  if (status.lastAction) return ACTION_LABELS[status.lastAction] ?? status.lastAction;
  return "Привязана к облаку";
}

export function CloudDialog({ open, onClose, vaults, config, onChanged }: CloudDialogProps) {
  const toast = useToast();
  const [url, setUrl] = useState("");
  const [editingServer, setEditingServer] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const [mode, setMode] = useState<"login" | "register">("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [pendingEmail, setPendingEmail] = useState<string | null>(null);
  const [code, setCode] = useState("");

  const [remote, setRemote] = useState<RemoteVault[] | null>(null);
  const [confirmation, setConfirmation] = useState<{ text: string; execute: () => void } | null>(null);
  const [attachChoice, setAttachChoice] = useState<Record<string, string>>({});
  const [historyFor, setHistoryFor] = useState<string | null>(null);
  const [history, setHistory] = useState<RemoteRevision[]>([]);
  const [confirmUnlink, setConfirmUnlink] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const [devices, setDevices] = useState<DeviceInfo[] | null>(null);
  const [renameId, setRenameId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");

  const connected = Boolean(config?.serverUrl);
  const account = config?.account ?? null;
  const linked = config?.vaults ?? [];
  const linkedIds = new Set(linked.map((status) => status.vaultId));
  const unlinked = vaults.filter((vault) => !linkedIds.has(vault.id));

  const localName = useCallback(
    (vaultId: string) => vaults.find((vault) => vault.id === vaultId)?.name ?? vaultId,
    [vaults],
  );

  const loadRemote = useCallback(async () => {
    try {
      setRemote(await api.syncRemoteVaults());
    } catch {
      // Список баз в облаке не критичен: остальные действия работают без него.
      setRemote(null);
    }
  }, []);

  const loadDevices = useCallback(async () => {
    try {
      setDevices(await api.syncDevices());
    } catch {
      setDevices(null);
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    setFormError(null);
    setHistoryFor(null);
    setAttachChoice({});
    setConfirmation(null);
    setConfirmUnlink(null);
    setConfirmDelete(false);
    setRemote(null);
    setDevices(null);
    setPendingEmail(null);
    setCode("");
    setPassword("");
    setEditingServer(!connected);
    if (config?.serverUrl) setUrl(config.serverUrl);
    if (account) {
      void loadRemote();
      void loadDevices();
    }
  }, [open, connected, account?.userId, config?.serverUrl, loadRemote, loadDevices]);

  const run = useCallback(
    async (key: string, action: () => Promise<void | string[]>) => {
      if (busy) return;
      setBusy(key);
      try {
        const changed = await action();
        if (!key.startsWith("history:") && key !== "resend") await onChanged(changed || []);
      } catch (cause) {
        toast.push({ variant: "error", title: "Не удалось выполнить", description: errorMessage(cause) });
        // Состояние могло измениться до ошибки — перечитываем.
        await onChanged(["*"]).catch(() => undefined);
      } finally {
        setBusy(null);
      }
    },
    [busy, onChanged, toast],
  );

  const connect = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    if (!url.trim()) {
      setFormError("Укажите адрес сервера");
      return;
    }
    setBusy("server");
    try {
      await api.syncSetServer(url.trim());
      setEditingServer(false);
      await onChanged();
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const authenticate = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    if (!email.trim() || !password) {
      setFormError("Укажите почту и пароль");
      return;
    }
    setBusy("auth");
    try {
      const result =
        mode === "register"
          ? await api.syncRegister(email.trim(), password)
          : await api.syncLogin(email.trim(), password);
      setPassword("");
      if (result.status === "verification_required") {
        setPendingEmail(result.email);
        return;
      }
      setPendingEmail(null);
      await onChanged();
      await loadRemote();
      await loadDevices();
      toast.push({ variant: "success", title: mode === "register" ? "Аккаунт создан" : "Вы вошли" });
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const verify = async (event: FormEvent) => {
    event.preventDefault();
    if (!pendingEmail || !code.trim()) return;
    setBusy("verify");
    setFormError(null);
    try {
      await api.syncVerifyEmail(pendingEmail, code.trim());
      setPendingEmail(null);
      setCode("");
      setMode("login");
      setEmail(pendingEmail);
      toast.push({ variant: "success", title: "Почта подтверждена", description: "Теперь войдите с паролем." });
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const logout = () =>
    run("logout", async () => {
      await api.syncLogout();
      setDevices(null);
      setRemote(null);
      toast.push({ variant: "info", title: "Вы вышли из аккаунта" });
    });

  const deleteAccount = () =>
    run("delete-account", async () => {
      await api.syncDeleteAccount();
      setConfirmDelete(false);
      setDevices(null);
      setRemote(null);
      toast.push({ variant: "info", title: "Аккаунт удалён", description: "Все данные в облаке удалены." });
    });

  const renameDevice = (id: string) =>
    run(`rename:${id}`, async () => {
      await api.syncRenameDevice(id, renameValue);
      setRenameId(null);
      await loadDevices();
    });

  const revokeDevice = (id: string) =>
    run(`revoke:${id}`, async () => {
      await api.syncRevokeDevice(id);
      await loadDevices();
      toast.push({ variant: "info", title: "Устройство отозвано" });
    });

  const revokeOthers = () =>
    run("revoke-others", async () => {
      await api.syncRevokeOthers();
      await loadDevices();
      toast.push({ variant: "info", title: "Остальные устройства отозваны" });
    });

  const syncOne = (vaultId: string) =>
    run(`sync:${vaultId}`, async () => {
      const status = await api.syncNow(vaultId);
      toast.push({
        variant: status.lastError
          ? "error"
          : status.lastAction === "keptBoth" || status.lastAction === "skipped"
            ? "info"
            : "success",
        title: `${localName(vaultId)}: синхронизация`,
        description: describeSync(status),
      });
      return status.lastAction === "pulled" || status.lastAction === "merged" ? [vaultId] : [];
    });

  const syncEverything = () =>
    run("sync-all", async () => {
      const statuses = await api.syncAll();
      const errors = statuses.filter((s) => s.lastError).length;
      const skipped = statuses.filter((s) => !s.lastError && s.lastAction === "skipped").length;
      const conflicts = statuses.filter((s) => !s.lastError && s.lastAction === "keptBoth").length;
      const done = statuses.filter(
        (s) => !s.lastError && ["pulled", "merged", "pushed", "upToDate"].includes(s.lastAction ?? ""),
      ).length;
      toast.push({
        variant: errors ? "error" : done !== statuses.length ? "info" : "success",
        title: `Синхронизировано баз — ${done} из ${statuses.length}`,
        description: `Ошибок — ${errors} · Пропущено — ${skipped} · Конфликтов — ${conflicts}`,
      });
      return statuses.filter((s) => s.lastAction === "pulled" || s.lastAction === "merged").map((s) => s.vaultId);
    });

  const download = (vault: RemoteVault) =>
    run(`download:${vault.id}`, async () => {
      const file = vault.name.replace(/[^a-zа-яё0-9 _.-]/gi, "_").slice(0, 100) || "vault";
      const path = await dialogs.pickSavePath(`${file}.kdbx`, true);
      if (!path) return;
      const status = await api.syncDownload(vault.id, path);
      await loadRemote();
      toast.push({ variant: "success", title: "База скачана", description: path });
      return [status.vaultId];
    });

  const resolve = (vaultId: string, useRemote: boolean) =>
    setConfirmation({
      text: useRemote
        ? `Заменить файл ${vaultId} облачной версией? Локальная копия останется рядом.`
        : `Сделать файл ${vaultId} основной версией для всех устройств? Это заменит текущую облачную версию.`,
      execute: () =>
        void run("resolve", async () => {
          const result = await api.syncResolve(vaultId, useRemote);
          toast.push({ variant: "info", title: describeSync(result) });
          return [vaultId];
        }),
    });

  const link = (vaultId: string) =>
    run(`link:${vaultId}`, async () => {
      await api.syncLink(vaultId);
      await loadRemote();
      toast.push({ variant: "success", title: `${localName(vaultId)}: привязана к облаку` });
    });

  const attach = (vaultId: string, remoteId: string) =>
    run(`attach:${remoteId}`, async () => {
      await api.syncAttach(vaultId, remoteId);
      await loadRemote();
      toast.push({
        variant: "success",
        title: `${localName(vaultId)}: подключена к базе из облака`,
        description: "Если файлы различались, прежняя версия сохранена рядом.",
      });
      return [vaultId];
    });

  const unlink = (vaultId: string, deleteRemote: boolean) =>
    run(`unlink:${vaultId}`, async () => {
      await api.syncUnlink(vaultId, deleteRemote);
      setConfirmUnlink(null);
      await loadRemote();
      toast.push({
        variant: "info",
        title: deleteRemote ? "База удалена из облака" : "База отвязана от облака",
        description: "Локальный файл остался на месте.",
      });
    });

  const openHistory = (vaultId: string) =>
    run(`history:${vaultId}`, async () => {
      setHistory(await api.syncRevisions(vaultId));
      setHistoryFor(vaultId);
    });

  const restore = (vaultId: string, revision: number) =>
    run(`restore:${vaultId}:${revision}`, async () => {
      const status = await api.syncRestore(vaultId, revision);
      setHistory(await api.syncRevisions(vaultId));
      toast.push({ variant: "info", title: `Ревизия ${revision}`, description: describeSync(status) });
      return [vaultId];
    });

  const error = formError ? (
    <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
      {formError}
    </p>
  ) : null;

  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="lg"
      title="Облачная синхронизация"
      description={
        connected
          ? `Сервер: ${config?.serverUrl}`
          : "Укажите адрес сервера. Сервер хранит только зашифрованные файлы и не знает паролей."
      }
      footer={
        account && !editingServer && !confirmation ? (
          <>
            <Button variant="ghost" onClick={onClose}>
              Закрыть
            </Button>
            <Button
              variant="primary"
              onClick={() => void syncEverything()}
              disabled={busy !== null || linked.length === 0}
              aria-busy={busy === "sync-all"}
            >
              <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
              {busy === "sync-all" ? "Синхронизируем…" : "Синхронизировать все"}
            </Button>
          </>
        ) : undefined
      }
    >
      {confirmation ? (
        <div role="alert" className="space-y-3 break-words">
          <p>{confirmation.text}</p>
          <Button onClick={() => setConfirmation(null)}>Отмена</Button>
          <Button
            variant="destructive"
            onClick={() => {
              setConfirmation(null);
              confirmation.execute();
            }}
          >
            Подтвердить замену
          </Button>
        </div>
      ) : editingServer || !connected ? (
        <form onSubmit={(event) => void connect(event)} className="space-y-4" noValidate>
          {error}
          <Field label="Адрес сервера" htmlFor="cloud-url" hint="Например, http://localhost:8787">
            <Input
              id="cloud-url"
              value={url}
              onChange={(event) => setUrl(event.target.value)}
              data-autofocus
              spellCheck={false}
              placeholder="https://sync.example.com"
            />
          </Field>
          <div className="flex gap-2">
            <Button type="submit" variant="primary" disabled={busy !== null} aria-busy={busy === "server"}>
              {busy === "server" ? "Проверяем…" : "Подключиться"}
            </Button>
            {connected ? (
              <Button variant="ghost" onClick={() => setEditingServer(false)} disabled={busy !== null}>
                Отмена
              </Button>
            ) : null}
          </div>
        </form>
      ) : !account ? (
        pendingEmail ? (
          <form onSubmit={(event) => void verify(event)} className="space-y-4" noValidate>
            {error}
            <p className="text-sm text-muted-foreground">
              Введите код из письма для <span className="font-medium text-foreground">{pendingEmail}</span>. Если письма
              нет, запросите новый код.
            </p>
            <Field label="Код из письма" htmlFor="cloud-code">
              <Input
                id="cloud-code"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                data-autofocus
                inputMode="numeric"
                autoComplete="one-time-code"
                spellCheck={false}
              />
            </Field>
            <div className="flex gap-2">
              <Button type="submit" variant="primary" disabled={busy !== null} aria-busy={busy === "verify"}>
                {busy === "verify" ? "Проверяем…" : "Подтвердить"}
              </Button>
              <Button
                variant="ghost"
                onClick={() => void run("resend", async () => void (await api.syncResendCode(pendingEmail)))}
                disabled={busy !== null}
              >
                Отправить ещё раз
              </Button>
            </div>
          </form>
        ) : (
          <form onSubmit={(event) => void authenticate(event)} className="space-y-4" noValidate>
            {error}
            <div className="flex gap-1 rounded-md bg-secondary p-1" role="tablist" aria-label="Вход или регистрация">
              {(["login", "register"] as const).map((value) => (
                <button
                  key={value}
                  type="button"
                  role="tab"
                  aria-selected={mode === value}
                  onClick={() => setMode(value)}
                  className={`flex-1 rounded-sm px-3 py-1.5 text-xs font-medium transition-colors ${
                    mode === value
                      ? "bg-background text-foreground shadow-sm"
                      : "text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {value === "login" ? "Вход" : "Регистрация"}
                </button>
              ))}
            </div>
            <Field label="Почта" htmlFor="cloud-email">
              <Input
                id="cloud-email"
                type="email"
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                data-autofocus
                autoComplete="username"
                spellCheck={false}
              />
            </Field>
            <Field
              label="Пароль аккаунта"
              htmlFor="cloud-password"
              hint="Пароль не отправляется на сервер: вход выполняется по протоколу OPAQUE."
            >
              <Input
                id="cloud-password"
                type="password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                autoComplete={mode === "register" ? "new-password" : "current-password"}
                spellCheck={false}
              />
            </Field>
            <div className="flex gap-2">
              <Button type="submit" variant="primary" disabled={busy !== null} aria-busy={busy === "auth"}>
                {busy === "auth" ? "Выполняем…" : mode === "register" ? "Создать аккаунт" : "Войти"}
              </Button>
              <Button variant="ghost" onClick={() => setEditingServer(true)} disabled={busy !== null}>
                Изменить сервер
              </Button>
            </div>
          </form>
        )
      ) : (
        <div className="space-y-5">
          <section className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-2">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm font-medium">{account.email}</p>
              <p className="text-xs text-muted-foreground">Аккаунт облачной синхронизации</p>
            </div>
            <Button size="sm" variant="ghost" onClick={logout} disabled={busy !== null} aria-busy={busy === "logout"}>
              <LogOut className="h-3.5 w-3.5" aria-hidden="true" />
              Выйти
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setConfirmDelete(true)} disabled={busy !== null}>
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              Удалить аккаунт
            </Button>
            {confirmDelete ? (
              <div className="flex w-full flex-wrap items-center gap-2 rounded-md bg-destructive/10 px-2 py-1.5">
                <span className="min-w-0 flex-1 text-xs">
                  Удалить аккаунт и все базы в облаке? Локальные файлы останутся на диске.
                </span>
                <Button size="sm" variant="ghost" onClick={() => setConfirmDelete(false)} disabled={busy !== null}>
                  Отмена
                </Button>
                <Button
                  size="sm"
                  variant="destructive"
                  onClick={deleteAccount}
                  disabled={busy !== null}
                  aria-busy={busy === "delete-account"}
                >
                  Удалить
                </Button>
              </div>
            ) : null}
          </section>

          <section className="space-y-2">
            <div className="flex items-center justify-between">
              <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">Устройства</h3>
              <Button
                size="sm"
                variant="ghost"
                onClick={revokeOthers}
                disabled={busy !== null}
                aria-busy={busy === "revoke-others"}
              >
                Отозвать остальные
              </Button>
            </div>
            {devices === null ? (
              <p className="text-xs text-muted-foreground">Список устройств недоступен.</p>
            ) : (
              <ul className="space-y-1">
                {devices.map((device) => (
                  <li
                    key={device.id}
                    className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-2"
                  >
                    <Monitor className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                    <div className="min-w-0 flex-1">
                      {renameId === device.id ? (
                        <Input
                          value={renameValue}
                          onChange={(event) => setRenameValue(event.target.value)}
                          aria-label="Название устройства"
                          data-autofocus
                          spellCheck={false}
                        />
                      ) : (
                        <p className="truncate text-sm">
                          {device.name}
                          {device.current ? (
                            <span className="ml-2 text-xs text-muted-foreground">это устройство</span>
                          ) : null}
                          {device.revoked ? <span className="ml-2 text-xs text-destructive">отозвано</span> : null}
                        </p>
                      )}
                      <p className="text-xs text-muted-foreground">
                        {device.platform || "неизвестная платформа"} · был в сети {formatDate(device.lastSeenAt)}
                      </p>
                    </div>
                    {renameId === device.id ? (
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => void renameDevice(device.id)}
                        disabled={busy !== null}
                      >
                        Сохранить
                      </Button>
                    ) : (
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          setRenameId(device.id);
                          setRenameValue(device.name);
                        }}
                        disabled={busy !== null || device.revoked}
                      >
                        Переименовать
                      </Button>
                    )}
                    {!device.current && !device.revoked ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => void revokeDevice(device.id)}
                        disabled={busy !== null}
                      >
                        Отозвать
                      </Button>
                    ) : null}
                  </li>
                ))}
              </ul>
            )}
          </section>

          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
              Привязанные базы
            </h3>
            {linked.length === 0 ? (
              <p className="text-xs text-muted-foreground">Ни одна база пока не привязана к облаку.</p>
            ) : (
              <ul className="space-y-2">
                {linked.map((status) => (
                  <li key={status.vaultId} className="rounded-md border border-border px-3 py-2">
                    <div className="flex items-center gap-2">
                      <Cloud className="h-4 w-4 shrink-0 text-primary" aria-hidden="true" />
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-sm font-medium">{localName(status.vaultId)}</p>
                        <p
                          className={`truncate text-xs ${status.lastError ? "text-destructive" : "text-muted-foreground"}`}
                          title={statusLine(status)}
                        >
                          {statusLine(status)}
                          {status.revision !== null ? ` · ревизия ${status.revision}` : ""}
                        </p>
                      </div>
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => void syncOne(status.vaultId)}
                        disabled={busy !== null}
                        aria-busy={busy === `sync:${status.vaultId}`}
                      >
                        <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                        Синхронизировать
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => void openHistory(status.vaultId)}
                        disabled={busy !== null}
                        aria-label={`История ревизий базы «${localName(status.vaultId)}»`}
                        title="История ревизий"
                      >
                        <History className="h-3.5 w-3.5" aria-hidden="true" />
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => setConfirmUnlink(status.vaultId)}
                        disabled={busy !== null}
                        aria-label={`Отвязать «${localName(status.vaultId)}»`}
                        title="Отвязать от облака"
                      >
                        <Unlink className="h-3.5 w-3.5" aria-hidden="true" />
                      </Button>
                    </div>

                    {status.conflictCopy && (
                      <div className="mt-2 space-y-2 break-words text-xs">
                        <p>Синхронизация приостановлена. Копия облачной версии — {status.conflictCopy}</p>
                        <Button size="sm" disabled={!!busy} onClick={() => resolve(status.vaultId, true)}>
                          Выбрать облачную
                        </Button>
                        <Button size="sm" disabled={!!busy} onClick={() => resolve(status.vaultId, false)}>
                          Выбрать локальную
                        </Button>
                      </div>
                    )}
                    {status.lastWarning ? (
                      <p className="mt-1 text-xs text-warning" title={status.lastWarning}>
                        {status.lastWarning}
                      </p>
                    ) : null}

                    {confirmUnlink === status.vaultId ? (
                      <div className="mt-2 flex flex-wrap items-center gap-2 rounded-md bg-destructive/10 px-2 py-1.5">
                        <span className="min-w-0 flex-1 text-xs">
                          Удалить базу из облака? Локальный файл в любом случае останется на диске.
                        </span>
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => setConfirmUnlink(null)}
                          disabled={busy !== null}
                        >
                          Отмена
                        </Button>
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => void unlink(status.vaultId, false)}
                          disabled={busy !== null}
                        >
                          Только отвязать
                        </Button>
                        <Button
                          size="sm"
                          variant="destructive"
                          onClick={() => void unlink(status.vaultId, true)}
                          disabled={busy !== null}
                        >
                          Удалить из облака
                        </Button>
                      </div>
                    ) : null}

                    {historyFor === status.vaultId ? (
                      <ul className="mt-2 space-y-1 border-t border-border pt-2">
                        {history.map((revision) => (
                          <li key={revision.revision} className="flex items-center gap-2 text-xs">
                            <span className="font-mono tabular-nums">#{revision.revision}</span>
                            <span className="min-w-0 flex-1 truncate text-muted-foreground">
                              {formatDate(revision.createdAt)} · {revision.deviceId || "устройство"} ·{" "}
                              {formatSize(revision.size)}
                              {revision.restoredFrom !== null ? ` · восстановлена из #${revision.restoredFrom}` : ""}
                            </span>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() =>
                                setConfirmation({
                                  text: `Восстановить ревизию ${revision.revision} базы «${localName(status.vaultId)}» на сервере и на устройстве?`,
                                  execute: () => void restore(status.vaultId, revision.revision),
                                })
                              }
                              disabled={busy !== null}
                              aria-busy={busy === `restore:${status.vaultId}:${revision.revision}`}
                            >
                              Восстановить
                            </Button>
                          </li>
                        ))}
                      </ul>
                    ) : null}
                  </li>
                ))}
              </ul>
            )}
          </section>

          {unlinked.length > 0 ? (
            <section className="space-y-2">
              <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                Базы в приложении
              </h3>
              <ul className="space-y-1">
                {unlinked.map((vault) => (
                  <li key={vault.id} className="flex items-center gap-2 rounded-md border border-border px-3 py-2">
                    <span className="min-w-0 flex-1 truncate text-sm">{vault.name}</span>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => void link(vault.id)}
                      disabled={busy !== null || vault.dirty}
                      aria-busy={busy === `link:${vault.id}`}
                    >
                      <Link2 className="h-3.5 w-3.5" aria-hidden="true" />
                      Привязать
                    </Button>
                  </li>
                ))}
              </ul>
              <p className="text-xs text-muted-foreground">Текущий файл базы станет первой ревизией в облаке.</p>
            </section>
          ) : null}

          {remote && remote.length > 0 ? (
            <section className="space-y-2">
              <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                Базы в облаке
              </h3>
              <ul className="space-y-1">
                {remote.map((vault) => (
                  <li
                    key={vault.id}
                    className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-2"
                  >
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-sm">{vault.name || "Без названия"}</p>
                      <p className="text-xs text-muted-foreground">
                        ревизия {vault.revision} · {formatSize(vault.size)}
                      </p>
                    </div>
                    <Button size="sm" variant="primary" disabled={!!busy} onClick={() => void download(vault)}>
                      Скачать в новый файл
                    </Button>
                    {unlinked.length > 0 && (
                      <>
                        <select
                          aria-label={`Локальная база для подключения к «${vault.name || vault.id}»`}
                          value={attachChoice[vault.id] ?? ""}
                          onChange={(event) => {
                            const path = event.currentTarget.value;
                            setAttachChoice((current) => ({ ...current, [vault.id]: path }));
                          }}
                          disabled={!!busy}
                          className="h-8 max-w-full rounded-md border border-input bg-background px-2 text-xs"
                        >
                          <option value="">Выбрать файл для замены…</option>
                          {unlinked.map((local) => (
                            <option key={local.id} value={local.id} disabled={local.dirty}>
                              {local.path}
                              {local.dirty ? " (есть изменения)" : ""}
                            </option>
                          ))}
                        </select>
                        <Button
                          size="sm"
                          variant="destructive"
                          disabled={
                            !!busy || !unlinked.some((local) => local.id === attachChoice[vault.id] && !local.dirty)
                          }
                          onClick={() =>
                            setConfirmation({
                              text: `Заменить файл ${attachChoice[vault.id]} версией «${vault.name}» из облака? Прежняя версия сохранится рядом.`,
                              execute: () => void attach(attachChoice[vault.id], vault.id),
                            })
                          }
                        >
                          Заменить файл…
                        </Button>
                      </>
                    )}
                  </li>
                ))}
              </ul>
              <p className="text-xs text-muted-foreground">
                При скачивании выберите новое имя. Замена существующего файла требует отдельного подтверждения.
              </p>
            </section>
          ) : null}
        </div>
      )}
    </Dialog>
  );
}
