import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Cloud, History, Link2, RefreshCw, Unlink } from "lucide-react";

import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import type { RemoteRevision, RemoteVault, SyncConfigInfo, VaultInfo, VaultSyncStatus } from "../lib/types";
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
  onChanged: () => Promise<void>;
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
  if (status.localChanged) return "Есть неотправленные изменения";
  if (status.lastAction) return ACTION_LABELS[status.lastAction] ?? status.lastAction;
  return "Привязана к облаку";
}

export function CloudDialog({ open, onClose, vaults, config, onChanged }: CloudDialogProps) {
  const toast = useToast();
  const [url, setUrl] = useState("");
  const [token, setToken] = useState("");
  const [editingServer, setEditingServer] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [remote, setRemote] = useState<RemoteVault[] | null>(null);
  const [attachChoice, setAttachChoice] = useState<Record<string, string>>({});
  const [historyFor, setHistoryFor] = useState<string | null>(null);
  const [history, setHistory] = useState<RemoteRevision[]>([]);
  const [confirmUnlink, setConfirmUnlink] = useState<string | null>(null);

  const connected = Boolean(config?.serverUrl && config.hasToken);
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

  useEffect(() => {
    if (!open) return;
    setFormError(null);
    setHistoryFor(null);
    setConfirmUnlink(null);
    setRemote(null);
    setToken("");
    setEditingServer(!connected);
    if (config?.serverUrl) setUrl(config.serverUrl);
    if (connected) void loadRemote();
  }, [open, connected, config?.serverUrl, loadRemote]);

  const run = useCallback(
    async (key: string, action: () => Promise<void>) => {
      if (busy) return;
      setBusy(key);
      try {
        await action();
        await onChanged();
      } catch (cause) {
        toast.push({ variant: "error", title: "Не удалось выполнить", description: errorMessage(cause) });
        // Состояние могло измениться до ошибки — перечитываем.
        await onChanged().catch(() => undefined);
      } finally {
        setBusy(null);
      }
    },
    [busy, onChanged, toast],
  );

  const connect = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    if (!url.trim() || !token.trim()) {
      setFormError("Укажите адрес сервера и токен");
      return;
    }
    setBusy("server");
    try {
      await api.syncSetServer(url.trim(), token.trim());
      setToken("");
      setEditingServer(false);
      await onChanged();
      await loadRemote();
      toast.push({ variant: "success", title: "Сервер подключён" });
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const syncOne = (vaultId: string) =>
    run(`sync:${vaultId}`, async () => {
      const status = await api.syncNow(vaultId);
      toast.push({
        variant: status.lastAction === "keptBoth" ? "info" : "success",
        title: `${localName(vaultId)}: синхронизация`,
        description: describeSync(status),
      });
    });

  const syncEverything = () =>
    run("sync-all", async () => {
      const statuses = await api.syncAll();
      const changed = statuses.filter((status) => status.lastAction !== "upToDate");
      toast.push({
        variant: "success",
        title: changed.length === 0 ? "Все базы синхронизированы" : `Синхронизировано баз: ${changed.length}`,
        description: changed.length === 1 ? describeSync(changed[0]) : undefined,
      });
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
        description: "Локальный файл заменён версией из облака, прежний файл сохранён рядом.",
      });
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
      toast.push({
        variant: "success",
        title: `Восстановлена ревизия ${revision}`,
        description: describeSync(status),
      });
    });

  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="lg"
      title="Облачная синхронизация"
      description={
        connected
          ? `Сервер: ${config?.serverUrl}`
          : "Укажите адрес сервера и токен доступа. Сервер хранит только зашифрованные файлы."
      }
      footer={
        connected && !editingServer ? (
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
      {editingServer || !connected ? (
        <form id="cloud-server-form" onSubmit={(event) => void connect(event)} className="space-y-4" noValidate>
          {formError ? (
            <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
              {formError}
            </p>
          ) : null}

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

          <Field
            label="Токен доступа"
            htmlFor="cloud-token"
            hint="На этом этапе — общий токен сервера (переменная SHARED_TOKEN)."
          >
            <Input
              id="cloud-token"
              type="password"
              value={token}
              onChange={(event) => setToken(event.target.value)}
              autoComplete="off"
              spellCheck={false}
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
      ) : (
        <div className="space-y-5">
          <section className="space-y-2">
            <div className="flex items-center justify-between">
              <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                Привязанные базы
              </h3>
              <Button variant="ghost" size="sm" onClick={() => setEditingServer(true)} disabled={busy !== null}>
                Изменить сервер
              </Button>
            </div>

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
                        <Button size="sm" variant="ghost" onClick={() => setConfirmUnlink(null)} disabled={busy !== null}>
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
                              onClick={() => void restore(status.vaultId, revision.revision)}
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
                      disabled={busy !== null}
                      aria-busy={busy === `link:${vault.id}`}
                    >
                      <Link2 className="h-3.5 w-3.5" aria-hidden="true" />
                      Привязать
                    </Button>
                  </li>
                ))}
              </ul>
              <p className="text-xs text-muted-foreground">
                Текущий файл базы станет первой ревизией в облаке.
              </p>
            </section>
          ) : null}

          {remote && remote.length > 0 ? (
            <section className="space-y-2">
              <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                Базы в облаке
              </h3>
              <ul className="space-y-1">
                {remote.map((vault) => (
                  <li key={vault.id} className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-2">
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-sm">{vault.name || "Без названия"}</p>
                      <p className="text-xs text-muted-foreground">
                        ревизия {vault.revision} · {formatSize(vault.size)}
                      </p>
                    </div>
                    <select
                      aria-label={`Локальная база для подключения к «${vault.name || vault.id}»`}
                      value={attachChoice[vault.id] ?? unlinked[0]?.id ?? ""}
                      onChange={(event) =>
                        setAttachChoice((current) => ({ ...current, [vault.id]: event.target.value }))
                      }
                      disabled={busy !== null || unlinked.length === 0}
                      className="h-8 rounded-md border border-input bg-background px-2 text-xs text-foreground"
                    >
                      {unlinked.map((local) => (
                        <option key={local.id} value={local.id}>
                          {local.name}
                        </option>
                      ))}
                    </select>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() =>
                        void attach(attachChoice[vault.id] ?? unlinked[0]?.id ?? "", vault.id)
                      }
                      disabled={busy !== null || unlinked.length === 0}
                      aria-busy={busy === `attach:${vault.id}`}
                    >
                      Подключить
                    </Button>
                  </li>
                ))}
              </ul>
              <p className="text-xs text-muted-foreground">
                Локальный файл будет заменён версией из облака, а прежний файл сохранится рядом с пометкой «backup».
              </p>
            </section>
          ) : null}
        </div>
      )}
    </Dialog>
  );
}
