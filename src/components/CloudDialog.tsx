import { backendMessage } from "../../i18n/messages";
import { locale } from "../../i18n/language";
import { t } from "../i18n";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Cloud, History, Link2, LogOut, Monitor, RefreshCw, Trash2, Unlink } from "lucide-react";

import { api, dialogs } from "../lib/api";
import { PASSMANAGER_CLOUD_URL } from "../lib/cloud";
import { errorMessage } from "../lib/errors";
import { isAppError } from "../lib/format";
import type {
  AccountInfo,
  DeviceInfo,
  RemoteRevision,
  RemoteVault,
  SyncConfigInfo,
  SyncServerConfig,
  VaultInfo,
  VaultSyncStatus,
} from "../lib/types";
import { ConflictReview, type ConflictChoice } from "./ConflictReview";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";
import { useToast } from "./ui/Toast";

interface CloudDialogProps {
  open: boolean;
  onClose: () => void;
  onBusyChange?: (busy: boolean) => void;
  vaults: VaultInfo[];
  config: SyncConfigInfo | null;
  /** Вызывается после каждой операции: приложение перечитывает базы и состояние синхронизации. */
  onChanged: (changed?: string[]) => Promise<void>;
}

const ACTION_LABELS: Record<string, string> = {
  get upToDate() { return t("Синхронизировано"); },
  get pushed() { return t("Изменения отправлены"); },
  get pulled() { return t("Получена новая версия"); },
  get merged() { return t("Конфликт разрешён слиянием"); },
  get keptBoth() { return t("Сохранены обе версии"); },
  get skipped() { return t("Синхронизация отложена"); },
};

function formatSize(bytes: number): string {
  if (bytes < 1024) return t("{0} Б", bytes);
  if (bytes < 1024 * 1024) return t("{0} КБ", (bytes / 1024).toFixed(1));
  return t("{0} МБ", (bytes / (1024 * 1024)).toFixed(1));
}

function formatDate(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString(locale());
}

/** Описание результата синхронизации для показа пользователю. */
export function describeSync(status: VaultSyncStatus): string {
  if (status.lastError) return backendMessage(status.lastError);
  const parts: string[] = [];
  if (status.lastAction) parts.push(ACTION_LABELS[status.lastAction] ?? status.lastAction);
  if (status.merge) {
    const report = status.merge;
    const counts = [
      report.entriesUpdated > 0 ? t("обновлено {0}", report.entriesUpdated) : null,
      report.entriesCreated > 0 ? t("добавлено {0}", report.entriesCreated) : null,
      report.entriesDeleted > 0 ? t("удалено {0}", report.entriesDeleted) : null,
    ].filter(Boolean);
    if (counts.length > 0) parts.push(t("записей: {0}", counts.join(", ")));
  }
  if (status.conflictCopy) parts.push(t("вторая версия сохранена в {0}", status.conflictCopy));
  if (status.lastWarning) parts.push(backendMessage(status.lastWarning));
  return parts.join(" · ");
}

function statusLine(status: VaultSyncStatus): string {
  if (status.lastError) return backendMessage(status.lastError);
  if (status.conflictCopy) return t("Конфликт — выберите основную версию");
  if (status.lastCheckError) return backendMessage(status.lastCheckError);
  if (status.localChanged) return t("Есть неотправленные изменения");
  if (status.remoteRevision != null && status.revision != null && status.remoteRevision > status.revision)
    return t("Доступна ревизия {0}", status.remoteRevision);
  if (status.lastAction) return ACTION_LABELS[status.lastAction] ?? status.lastAction;
  return t("Привязана к облаку");
}

export function CloudDialog({ open, onClose, vaults, config, onChanged, onBusyChange }: CloudDialogProps) {
  const toast = useToast();
  const [url, setUrl] = useState("");
  const [serverKind, setServerKind] = useState<"default" | "custom">(PASSMANAGER_CLOUD_URL ? "default" : "custom");
  const [serverConfig, setServerConfig] = useState<SyncServerConfig | null>(null);
  const [serverConfigError, setServerConfigError] = useState<string | null>(null);
  const [tab, setTab] = useState<"vaults" | "devices" | "account">("vaults");
  const [editingServer, setEditingServer] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => {
    onBusyChange?.(busy !== null);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);

  const [mode, setMode] = useState<"login" | "register">("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [pendingEmail, setPendingEmail] = useState<string | null>(null);
  const [code, setCode] = useState("");

  const [keychainLocked, setKeychainLocked] = useState(false);
  const [remote, setRemote] = useState<RemoteVault[] | null>(null);
  const [remoteError, setRemoteError] = useState<string | null>(null);
  const remoteRequest = useRef(0);
  const [confirmation, setConfirmation] = useState<{ text: string; execute: () => void; label?: string } | null>(null);
  const [attachChoice, setAttachChoice] = useState<Record<string, string>>({});
  const [reviewId, setReviewId] = useState<string | null>(null);
  const [historyFor, setHistoryFor] = useState<string | null>(null);
  const [history, setHistory] = useState<RemoteRevision[]>([]);
  const [confirmUnlink, setConfirmUnlink] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const [devices, setDevices] = useState<DeviceInfo[] | null>(null);
  const [devicesError, setDevicesError] = useState<string | null>(null);
  const devicesRequest = useRef(0);
  const [accountInfo, setAccountInfo] = useState<AccountInfo | null>(null);
  const [accountError, setAccountError] = useState<string | null>(null);
  const accountRequest = useRef(0);
  const [renameId, setRenameId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");

  const connected = Boolean(config?.serverUrl);
  const account = config?.account ?? null;
  const linked = config?.vaults ?? [];
  const review = linked.find((status) => status.vaultId === reviewId && status.conflictCopy);
  const linkedIds = new Set(linked.map((status) => status.vaultId));
  const unlinked = vaults.filter((vault) => !linkedIds.has(vault.id));

  const localName = useCallback(
    (vaultId: string) => vaults.find((vault) => vault.id === vaultId)?.name ?? vaultId,
    [vaults],
  );

  const loadRemote = useCallback(async () => {
    const request = ++remoteRequest.current;
    setRemote(null);
    setRemoteError(null);
    try {
      const result = await api.syncRemoteVaults();
      if (request === remoteRequest.current) setRemote(result);
    } catch (cause) {
      if (request !== remoteRequest.current) return;
      if (isAppError(cause) && cause.code === "keyring_locked") setKeychainLocked(true);
      setRemoteError(errorMessage(cause));
    }
  }, []);

  const loadDevices = useCallback(async () => {
    const request = ++devicesRequest.current;
    setDevices(null);
    setDevicesError(null);
    try {
      const result = await api.syncDevices();
      if (request === devicesRequest.current) setDevices(result);
    } catch (cause) {
      if (request !== devicesRequest.current) return;
      if (isAppError(cause) && cause.code === "keyring_locked") setKeychainLocked(true);
      setDevicesError(errorMessage(cause));
    }
  }, []);

  const loadAccount = useCallback(async () => {
    const request = ++accountRequest.current;
    setAccountInfo(null);
    setAccountError(null);
    try {
      const result = await api.syncAccount();
      if (request === accountRequest.current) setAccountInfo(result);
    } catch (cause) {
      if (request !== accountRequest.current) return;
      if (isAppError(cause) && cause.code === "keyring_locked") setKeychainLocked(true);
      setAccountError(errorMessage(cause));
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    setFormError(null);
    setKeychainLocked(false);
    setReviewId(null);
    setHistoryFor(null);
    setAttachChoice({});
    setConfirmation(null);
    setConfirmUnlink(null);
    setConfirmDelete(false);
    setRemote(null);
    setRemoteError(null);
    setDevices(null);
    setDevicesError(null);
    setAccountInfo(null);
    setAccountError(null);
    setPendingEmail(null);
    setCode("");
    setPassword("");
    setConfirmPassword("");
    setEditingServer(!connected);
    setServerKind(
      PASSMANAGER_CLOUD_URL && (!config?.serverUrl || config.serverUrl === PASSMANAGER_CLOUD_URL)
        ? "default"
        : "custom",
    );
    if (config?.serverUrl) setUrl(config.serverUrl);
    setTab("vaults");
    if (account) {
      void loadRemote();
      void loadDevices();
    }
    return () => {
      remoteRequest.current++;
      devicesRequest.current++;
      accountRequest.current++;
    };
  }, [open, connected, account?.userId, config?.serverUrl, loadRemote, loadDevices]);

  useEffect(() => {
    if (open && account && tab === "account") void loadAccount();
  }, [open, account?.userId, tab, loadAccount]);

  useEffect(() => {
    let cancelled = false;
    setServerConfig(null);
    setServerConfigError(null);
    if (!open || !connected || account) return;
    void api
      .syncServerConfig()
      .then((settings) => {
        if (cancelled) return;
        setServerConfig(settings);
        if (settings.registration !== "open") setMode("login");
      })
      .catch((cause) => {
        if (!cancelled) setServerConfigError(errorMessage(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [open, connected, config?.serverUrl, account?.userId]);

  const run = useCallback(
    async (key: string, action: () => Promise<void | string[]>) => {
      if (busy) return;
      setBusy(key);
      try {
        const changed = await action();
        if (!key.startsWith("history:") && key !== "resend") await onChanged(changed || []);
      } catch (cause) {
        toast.push({ variant: "error", title: t("Не удалось выполнить"), description: errorMessage(cause) });
        // Состояние могло измениться до ошибки — перечитываем.
        await onChanged(["*"]).catch(() => undefined);
      } finally {
        setBusy(null);
      }
    },
    [busy, onChanged, toast],
  );

  const unlockKeychain = async () => {
    if (busy || !account || !config?.serverUrl) return;
    setBusy("keychain");
    try {
      await api.syncUnlock(config.serverUrl, account.userId);
      setKeychainLocked(false);
      await Promise.all([loadRemote(), loadDevices(), tab === "account" && loadAccount()]);
    } catch (cause) {
      toast.push({ variant: "error", title: t("Синхронизация приостановлена"), description: errorMessage(cause) });
    } finally {
      setBusy(null);
    }
  };

  const connectTo = async (address: string) => {
    setBusy("server");
    try {
      await api.syncSetServer(address);
      setEditingServer(false);
      await onChanged();
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const connect = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setFormError(null);
    const address = (serverKind === "default" ? (PASSMANAGER_CLOUD_URL ?? "") : url).trim().replace(/\/+$/, "");
    if (!address) {
      setFormError(t("Укажите адрес сервера"));
      return;
    }
    if (account && address !== config?.serverUrl) {
      setConfirmation({
        text: t("Сменить сервер? Текущий аккаунт будет отключён. Локальные файлы и привязки к прежнему серверу сохранятся."),
        label: t("Сменить сервер"),
        execute: () => void connectTo(address),
      });
      return;
    }
    await connectTo(address);
  };

  const authenticate = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setFormError(null);
    if (!email.trim() || !password) {
      setFormError(t("Укажите почту и пароль"));
      return;
    }
    if (mode === "register") {
      if (serverConfig && serverConfig.registration !== "open") {
        setFormError(t("Регистрация на сервере закрыта"));
        return;
      }
      if (password.length < 12) {
        setFormError(t("Пароль аккаунта должен содержать не менее 12 символов"));
        return;
      }
      if (password !== confirmPassword) {
        setFormError(t("Пароли не совпадают"));
        return;
      }
    }
    setBusy("auth");
    try {
      const result =
        mode === "register"
          ? await api.syncRegister(email.trim(), password)
          : await api.syncLogin(email.trim(), password);
      setPassword("");
      setConfirmPassword("");
      if (result.status === "verification_required") {
        setPendingEmail(result.email);
        return;
      }
      setPendingEmail(null);
      await onChanged();
      toast.push({ variant: "success", title: mode === "register" ? t("Аккаунт создан") : t("Вы вошли") });
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const verify = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !pendingEmail) return;
    if (!/^\d{6}$/.test(code.trim())) {
      setFormError(t("Введите шестизначный код из письма"));
      return;
    }
    setBusy("verify");
    setFormError(null);
    try {
      await api.syncVerifyEmail(pendingEmail, code.trim());
      setPendingEmail(null);
      setCode("");
      setMode("login");
      setEmail(pendingEmail);
      toast.push({ variant: "success", title: t("Почта подтверждена"), description: t("Теперь войдите с паролем.") });
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setBusy(null);
    }
  };

  const logout = () =>
    run("logout", async () => {
      await api.syncLogout();
      devicesRequest.current++;
      remoteRequest.current++;
      accountRequest.current++;
      setDevices(null);
      setRemote(null);
      setAccountInfo(null);
      toast.push({ variant: "info", title: t("Вы вышли из аккаунта") });
    });

  const deleteAccount = () =>
    run("delete-account", async () => {
      await api.syncDeleteAccount();
      setConfirmDelete(false);
      devicesRequest.current++;
      remoteRequest.current++;
      accountRequest.current++;
      setDevices(null);
      setRemote(null);
      setAccountInfo(null);
      toast.push({ variant: "info", title: t("Аккаунт удалён"), description: t("Все данные в облаке удалены.") });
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
      toast.push({ variant: "info", title: t("Устройство отозвано") });
    });

  const revokeOthers = () =>
    run("revoke-others", async () => {
      await api.syncRevokeOthers();
      await loadDevices();
      toast.push({ variant: "info", title: t("Остальные устройства отозваны") });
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
        title: t("{0}: синхронизация", localName(vaultId)),
        description: describeSync(status),
      });
      return status.lastError || status.lastAction === "pulled" || status.lastAction === "merged" ? [vaultId] : [];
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
        title: t("Синхронизировано баз — {0} из {1}", done, statuses.length),
        description: t("Ошибок — {0} · Пропущено — {1} · Конфликтов — {2}", errors, skipped, conflicts),
      });
      return statuses
        .filter((s) => s.lastError || s.lastAction === "pulled" || s.lastAction === "merged")
        .map((s) => s.vaultId);
    });

  const download = (vault: RemoteVault) =>
    run(`download:${vault.id}`, async () => {
      const file = vault.name.replace(/[^a-zа-яё0-9 _.-]/gi, "_").slice(0, 100) || "vault";
      const path = await dialogs.pickSavePath(`${file}.kdbx`, true);
      if (!path) return;
      const status = await api.syncDownload(vault.id, path);
      await loadRemote();
      toast.push({ variant: "success", title: t("База скачана"), description: path });
      return [status.vaultId];
    });

  const resolve = (vaultId: string, choice: ConflictChoice, token: string) =>
    run("resolve", async () => {
      try {
        if (choice === "both") {
          const linkedCopy = await api.syncKeepBoth(vaultId, token);
          toast.push({
            variant: "success",
            title: t("Обе базы сохранены"),
            description: t("К облаку подключена отдельная копия."),
          });
          return [vaultId, linkedCopy.vaultId];
        }
        const result = await api.syncResolve(vaultId, choice === "remote", token);
        toast.push({ variant: result.lastError ? "error" : "info", title: describeSync(result) });
        return [vaultId];
      } finally {
        setReviewId(null);
      }
    });

  const link = (vaultId: string) =>
    run(`link:${vaultId}`, async () => {
      await api.syncLink(vaultId);
      await loadRemote();
      toast.push({ variant: "success", title: t("{0}: привязана к облаку", localName(vaultId)) });
    });

  const attach = (vaultId: string, remoteId: string) =>
    run(`attach:${remoteId}`, async () => {
      await api.syncAttach(vaultId, remoteId);
      await loadRemote();
      toast.push({
        variant: "success",
        title: t("{0}: подключена к базе из облака", localName(vaultId)),
        description: t("Если файлы различались, прежняя версия сохранена рядом."),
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
        title: deleteRemote ? t("База удалена из облака") : t("База отвязана от облака"),
        description: t("Локальный файл остался на месте."),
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
      toast.push({ variant: "info", title: t("Ревизия {0}", revision), description: describeSync(status) });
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
      onClose={() => {
        if (!busy) onClose();
      }}
      size="lg"
      title={t("Облачная синхронизация")}
      description={
        connected
          ? t("Сервер: {0}", config?.serverUrl ?? "")
          : t("Укажите адрес сервера. Сервер хранит только зашифрованные файлы и не знает паролей.")
      }
      footer={
        account && !editingServer && !confirmation && !review ? (
          <>
            <Button variant="ghost" onClick={onClose} disabled={busy !== null}>
              {t("Закрыть")}
            </Button>
            <Button
              variant="primary"
              onClick={() => void syncEverything()}
              disabled={keychainLocked || busy !== null || linked.length === 0 || tab !== "vaults"}
              aria-busy={busy === "sync-all"}
            >
              <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
              {busy === "sync-all" ? t("Синхронизируем…") : t("Синхронизировать все")}
            </Button>
          </>
        ) : undefined
      }
    >
      {account && keychainLocked && !editingServer && (
        <div className="mb-3 space-y-2 rounded-md border border-border p-3 text-sm" role="status">
          <p>{t("Синхронизация приостановлена. macOS может отдельно запросить доступ к токену и ключу облака.")}</p>
          <Button size="sm" variant="primary" disabled={busy !== null} onClick={() => void unlockKeychain()}>
            {busy === "keychain" ? t("Запрашиваем доступ…") : t("Разрешить доступ к связке ключей")}
          </Button>
        </div>
      )}
      {review && account && connected && !editingServer ? (
        <ConflictReview
          key={JSON.stringify([
            config?.serverUrl,
            account.userId,
            review.vaultId,
            review.remoteId,
            review.revision,
            review.conflictCopy,
          ])}
          status={review}
          name={localName(review.vaultId)}
          devices={devices}
          busy={busy !== null}
          onBack={() => setReviewId(null)}
          onChoose={(choice, token) => void resolve(review.vaultId, choice, token)}
        />
      ) : confirmation ? (
        <div role="alert" className="space-y-3 break-words">
          <p>{confirmation.text}</p>
          <Button onClick={() => setConfirmation(null)}>{t("Отмена")}</Button>
          <Button
            variant="destructive"
            onClick={() => {
              setConfirmation(null);
              confirmation.execute();
            }}
          >
            {confirmation.label ?? t("Подтвердить замену")}
          </Button>
        </div>
      ) : editingServer || !connected ? (
        <form onSubmit={(event) => void connect(event)} className="space-y-4" noValidate>
          {error}
          {PASSMANAGER_CLOUD_URL && (
            <fieldset className="space-y-2">
              <legend className="text-sm font-medium">{t("Где синхронизировать базы")}</legend>
              <label className="flex items-center gap-2 text-sm">
                <input
                  type="radio"
                  name="cloud-server"
                  checked={serverKind === "default"}
                  onChange={() => {
                    setServerKind("default");
                    setFormError(null);
                  }}
                  disabled={busy !== null}
                />
                {t("Облако Passmanager")}
              </label>
              <label className="flex items-center gap-2 text-sm">
                <input
                  type="radio"
                  name="cloud-server"
                  checked={serverKind === "custom"}
                  onChange={() => {
                    setServerKind("custom");
                    setFormError(null);
                  }}
                  disabled={busy !== null}
                />
                {t("Собственный сервер")}
              </label>
            </fieldset>
          )}
          {serverKind === "custom" && (
            <Field label={t("Адрес сервера")} htmlFor="cloud-url" hint={t("HTTPS или локальный HTTP")}>
              <Input
                id="cloud-url"
                value={url}
                onChange={(event) => setUrl(event.target.value)}
                data-autofocus
                spellCheck={false}
                disabled={busy !== null}
                placeholder="https://sync.example.com"
              />
            </Field>
          )}
          <div className="flex gap-2">
            <Button type="submit" variant="primary" disabled={busy !== null} aria-busy={busy === "server"}>
              {busy === "server" ? t("Проверяем…") : t("Подключиться")}
            </Button>
            {connected ? (
              <Button variant="ghost" onClick={() => setEditingServer(false)} disabled={busy !== null}>
                {t("Отмена")}
              </Button>
            ) : null}
          </div>
        </form>
      ) : !account ? (
        pendingEmail ? (
          <form onSubmit={(event) => void verify(event)} className="space-y-4" noValidate>
            {error}
            <p className="text-sm text-muted-foreground">
              {t("Введите код из письма для")} <span className="font-medium text-foreground">{pendingEmail}</span>{t(". Если письма нет, запросите новый код.")}
            </p>
            <Field label={t("Код из письма")} htmlFor="cloud-code">
              <Input
                id="cloud-code"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                data-autofocus
                inputMode="numeric"
                maxLength={6}
                disabled={busy !== null}
                autoComplete="one-time-code"
                spellCheck={false}
              />
            </Field>
            <div className="flex gap-2">
              <Button type="submit" variant="primary" disabled={busy !== null} aria-busy={busy === "verify"}>
                {busy === "verify" ? t("Проверяем…") : t("Подтвердить")}
              </Button>
              <Button
                variant="ghost"
                onClick={() =>
                  void run("resend", async () => {
                    await api.syncResendCode(pendingEmail);
                    setCode("");
                    toast.push({ variant: "info", title: t("Новый код отправлен") });
                  })
                }
                disabled={busy !== null}
              >
                {t("Отправить ещё раз")}
              </Button>
            </div>
          </form>
        ) : (
          <form onSubmit={(event) => void authenticate(event)} className="space-y-4" noValidate>
            {error}
            {serverConfigError && (
              <p role="status" className="text-xs text-warning">
                {t("Не удалось загрузить настройки сервера.")} {serverConfigError}
              </p>
            )}
            {serverConfig?.maintenance && (
              <p role="status" className="text-xs text-warning">
                {t("Сервер на обслуживании.")}
              </p>
            )}
            {serverConfig && serverConfig.registration !== "open" && (
              <p className="text-xs text-muted-foreground">{t("Регистрация на сервере закрыта.")}</p>
            )}
            <div className="flex gap-1 rounded-md bg-secondary p-1" role="tablist" aria-label={t("Вход или регистрация")}>
              {(["login", "register"] as const).map((value) => (
                <button
                  key={value}
                  type="button"
                  role="tab"
                  aria-selected={mode === value}
                  disabled={
                    busy !== null || (value === "register" && !!serverConfig && serverConfig.registration !== "open")
                  }
                  onClick={() => {
                    setMode(value);
                    setPassword("");
                    setConfirmPassword("");
                    setFormError(null);
                  }}
                  className={`flex-1 rounded-sm px-3 py-1.5 text-xs font-medium transition-colors ${
                    mode === value
                      ? "bg-background text-foreground shadow-sm"
                      : "text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {value === "login" ? t("Вход") : t("Регистрация")}
                </button>
              ))}
            </div>
            <Field label={t("Почта")} htmlFor="cloud-email">
              <Input
                id="cloud-email"
                type="email"
                disabled={busy !== null}
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                data-autofocus
                autoComplete="username"
                spellCheck={false}
              />
            </Field>
            <Field
              label={t("Пароль аккаунта")}
              htmlFor="cloud-password"
              hint={t("Пароль не отправляется на сервер: вход выполняется по протоколу OPAQUE.")}
            >
              <Input
                id="cloud-password"
                type="password"
                disabled={busy !== null}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                autoComplete={mode === "register" ? "new-password" : "current-password"}
                spellCheck={false}
              />
            </Field>
            {mode === "register" && (
              <Field label={t("Повторите пароль")} htmlFor="cloud-confirm-password" hint={t("Не менее 12 символов")}>
                <Input
                  id="cloud-confirm-password"
                  type="password"
                  autoComplete="new-password"
                  value={confirmPassword}
                  onChange={(event) => setConfirmPassword(event.target.value)}
                  disabled={busy !== null}
                />
              </Field>
            )}
            <div className="flex gap-2">
              <Button
                type="submit"
                variant="primary"
                disabled={busy !== null || !!serverConfig?.maintenance}
                aria-busy={busy === "auth"}
              >
                {busy === "auth" ? t("Выполняем…") : mode === "register" ? t("Создать аккаунт") : t("Войти")}
              </Button>
              <Button variant="ghost" onClick={() => setEditingServer(true)} disabled={busy !== null}>
                {t("Изменить сервер")}
              </Button>
            </div>
          </form>
        )
      ) : (
        <div className="space-y-5">
          <div className="grid grid-cols-3 gap-1 rounded-md bg-secondary p-1" role="group" aria-label={t("Разделы облака")}>
            {(
              [
                ["vaults", t("Базы")],
                ["devices", t("Устройства")],
                ["account", t("Аккаунт")],
              ] as const
            ).map(([value, label]) => (
              <button
                key={value}
                type="button"
                aria-pressed={tab === value}
                disabled={busy !== null}
                onClick={() => setTab(value)}
                className={`rounded-sm px-3 py-2 text-sm font-medium ${tab === value ? "bg-background shadow-sm" : "text-muted-foreground"}`}
              >
                {label}
              </button>
            ))}
          </div>
          {tab === "account" && (
            <>
              <section className="space-y-2 rounded-md border border-border px-3 py-3">
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium">{account.email}</p>
                  <p className="text-xs text-muted-foreground">{t("Аккаунт облачной синхронизации")}</p>
                </div>
                {accountInfo ? (
                  <dl className="grid grid-cols-2 gap-3 text-xs">
                    <div>
                      <dt className="text-muted-foreground">{t("Базы")}</dt>
                      <dd>
                        {accountInfo.vaults} / {accountInfo.quotas.maxVaults || t("без лимита")}
                      </dd>
                    </div>
                    <div>
                      <dt className="text-muted-foreground">{t("Устройства")}</dt>
                      <dd>
                        {accountInfo.devices} / {accountInfo.quotas.maxDevices || t("без лимита")}
                      </dd>
                    </div>
                    <div>
                      <dt className="text-muted-foreground">{t("Облако")}</dt>
                      <dd>{formatSize(accountInfo.bytes)}</dd>
                    </div>
                    <div>
                      <dt className="text-muted-foreground">{t("Тариф")}</dt>
                      <dd>{accountInfo.plan}</dd>
                    </div>
                  </dl>
                ) : keychainLocked ? null : accountError ? (
                  <div role="alert" className="space-y-2 text-xs">
                    <p>{t("Не удалось получить сведения об аккаунте.")} {accountError}</p>
                    <Button size="sm" onClick={() => void loadAccount()}>
                      {t("Повторить")}
                    </Button>
                  </div>
                ) : (
                  <p role="status" className="text-xs text-muted-foreground">
                    {t("Загружаем сведения об аккаунте…")}
                  </p>
                )}
                <div className="flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={logout}
                    disabled={busy !== null}
                    aria-busy={busy === "logout"}
                  >
                    <LogOut className="h-3.5 w-3.5" aria-hidden="true" />
                    {t("Выйти")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setEditingServer(true)} disabled={busy !== null}>
                    {t("Изменить сервер")}
                  </Button>
                </div>
              </section>
              <section className="space-y-2 border-t border-border pt-3">
                <h3 className="text-xs font-medium text-destructive">{t("Удаление аккаунта")}</h3>
                <p className="text-xs text-muted-foreground">{t("Уничтожает все облачные базы и настройки аккаунта.")}</p>
                <Button size="sm" variant="ghost" onClick={() => setConfirmDelete(true)} disabled={busy !== null}>
                  <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("Удалить аккаунт")}
                </Button>
                {confirmDelete ? (
                  <div className="flex w-full flex-wrap items-center gap-2 rounded-md bg-destructive/10 px-2 py-1.5">
                    <span className="min-w-0 flex-1 text-xs">
                      {t("Удалить аккаунт и все базы в облаке? Локальные файлы останутся на диске.")}
                    </span>
                    <Button size="sm" variant="ghost" onClick={() => setConfirmDelete(false)} disabled={busy !== null}>
                      {t("Отмена")}
                    </Button>
                    <Button
                      size="sm"
                      variant="destructive"
                      onClick={deleteAccount}
                      disabled={busy !== null}
                      aria-busy={busy === "delete-account"}
                    >
                      {t("Удалить")}
                    </Button>
                  </div>
                ) : null}
              </section>
            </>
          )}

          {tab === "devices" && (
            <section className="space-y-2">
              <div className="flex items-center justify-between">
                <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">{t("Устройства")}</h3>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() =>
                    setConfirmation({
                      text: t("Отозвать все остальные устройства? Они потеряют доступ к синхронизации, но локальные копии баз сохранятся."),
                      label: t("Отозвать устройства"),
                      execute: () => void revokeOthers(),
                    })
                  }
                  disabled={busy !== null}
                  aria-busy={busy === "revoke-others"}
                >
                  {t("Отозвать остальные")}
                </Button>
              </div>
              {keychainLocked ? null : devicesError ? (
                <div role="alert" className="space-y-2 text-xs">
                  <p>{t("Не удалось получить список устройств.")} {devicesError}</p>
                  <Button size="sm" onClick={() => void loadDevices()}>
                    {t("Повторить")}
                  </Button>
                </div>
              ) : devices === null ? (
                <p role="status" className="text-xs text-muted-foreground">
                  {t("Загружаем устройства…")}
                </p>
              ) : devices.length === 0 ? (
                <p className="text-xs text-muted-foreground">{t("Нет устройств.")}</p>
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
                            aria-label={t("Название устройства")}
                            data-autofocus
                            spellCheck={false}
                          />
                        ) : (
                          <p className="truncate text-sm">
                            {device.name}
                            {device.current ? (
                              <span className="ml-2 text-xs text-muted-foreground">{t("это устройство")}</span>
                            ) : null}
                            {device.revoked ? <span className="ml-2 text-xs text-destructive">{t("отозвано")}</span> : null}
                          </p>
                        )}
                        <p className="text-xs text-muted-foreground">
                          {device.platform || t("неизвестная платформа")} {t("· был в сети")} {formatDate(device.lastSeenAt)}
                        </p>
                      </div>
                      {renameId === device.id ? (
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => void renameDevice(device.id)}
                          disabled={busy !== null}
                        >
                          {t("Сохранить")}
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
                          {t("Переименовать")}
                        </Button>
                      )}
                      {!device.current && !device.revoked ? (
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() =>
                            setConfirmation({
                              text: t("Отозвать устройство «{0}»? Доступ к синхронизации будет закрыт, локальные копии сохранятся.", device.name),
                              label: t("Отозвать устройство"),
                              execute: () => void revokeDevice(device.id),
                            })
                          }
                          disabled={busy !== null}
                        >
                          {t("Отозвать")}
                        </Button>
                      ) : null}
                    </li>
                  ))}
                </ul>
              )}
            </section>
          )}

          {tab === "vaults" && (
            <>
              <section className="space-y-2">
                <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                  {t("Привязанные базы")}
                </h3>
                {linked.length === 0 ? (
                  <p className="text-xs text-muted-foreground">{t("Ни одна база пока не привязана к облаку.")}</p>
                ) : (
                  <ul className="space-y-2">
                    {linked.map((status) => (
                      <li key={status.vaultId} className="rounded-md border border-border px-3 py-2">
                        <div className="flex items-center gap-2">
                          <Cloud className="h-4 w-4 shrink-0 text-primary" aria-hidden="true" />
                          <div className="min-w-0 flex-1">
                            <p className="truncate text-sm font-medium">{localName(status.vaultId)}</p>
                            <p
                              className={`truncate text-xs ${status.lastError || status.lastCheckError ? "text-destructive" : "text-muted-foreground"}`}
                              title={statusLine(status)}
                            >
                              {statusLine(status)}
                              {status.revision !== null ? t(" · ревизия {0}", status.revision) : ""}
                            </p>
                            {status.lastCheckedAt && (
                              <p className="text-xs text-muted-foreground">
                                {t("Проверено")} {formatDate(status.lastCheckedAt)}
                              </p>
                            )}
                            {status.lastError && status.lastCheckError && (
                              <p className="text-xs text-destructive" role="status">
                                {backendMessage(status.lastCheckError)}
                              </p>
                            )}
                          </div>
                          <Button
                            size="sm"
                            variant="secondary"
                            onClick={() => void syncOne(status.vaultId)}
                            disabled={busy !== null || !!status.conflictCopy}
                            aria-busy={busy === `sync:${status.vaultId}`}
                          >
                            <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                            {status.lastError ? t("Повторить синхронизацию") : t("Синхронизировать")}
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => void openHistory(status.vaultId)}
                            disabled={busy !== null}
                            aria-label={t("История ревизий базы «{0}»", localName(status.vaultId))}
                            title={t("История ревизий")}
                          >
                            <History className="h-3.5 w-3.5" aria-hidden="true" />
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setConfirmUnlink(status.vaultId)}
                            disabled={busy !== null}
                            aria-label={t("Отвязать «{0}»", localName(status.vaultId))}
                            title={t("Отвязать от облака")}
                          >
                            <Unlink className="h-3.5 w-3.5" aria-hidden="true" />
                          </Button>
                        </div>

                        {status.conflictCopy && (
                          <div className="mt-2 space-y-2 break-words text-xs">
                            <p>{t("Синхронизация приостановлена. Копия облачной версии —")} {status.conflictCopy}</p>
                            <Button size="sm" disabled={!!busy} onClick={() => setReviewId(status.vaultId)}>
                              {t("Сравнить версии")}
                            </Button>
                          </div>
                        )}
                        {status.lastWarning ? (
                          <p className="mt-1 text-xs text-warning" title={backendMessage(status.lastWarning)}>
                            {backendMessage(status.lastWarning)}
                          </p>
                        ) : null}

                        {confirmUnlink === status.vaultId ? (
                          <div className="mt-2 flex flex-wrap items-center gap-2 rounded-md bg-destructive/10 px-2 py-1.5">
                            <span className="min-w-0 flex-1 text-xs">
                              {t("Удалить базу из облака? Локальный файл в любом случае останется на диске.")}
                            </span>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setConfirmUnlink(null)}
                              disabled={busy !== null}
                            >
                              {t("Отмена")}
                            </Button>
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => void unlink(status.vaultId, false)}
                              disabled={busy !== null}
                            >
                              {t("Только отвязать")}
                            </Button>
                            <Button
                              size="sm"
                              variant="destructive"
                              onClick={() => void unlink(status.vaultId, true)}
                              disabled={busy !== null}
                            >
                              {t("Удалить из облака")}
                            </Button>
                          </div>
                        ) : null}

                        {historyFor === status.vaultId ? (
                          <ul className="mt-2 space-y-1 border-t border-border pt-2">
                            {history.map((revision) => (
                              <li key={revision.revision} className="flex items-center gap-2 text-xs">
                                <span className="font-mono tabular-nums">#{revision.revision}</span>
                                <span className="min-w-0 flex-1 truncate text-muted-foreground">
                                  {formatDate(revision.createdAt)} · {revision.deviceId || t("устройство")} ·{" "}
                                  {formatSize(revision.size)}
                                  {revision.restoredFrom !== null
                                    ? t(" · восстановлена из #{0}", revision.restoredFrom)
                                    : ""}
                                </span>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onClick={() =>
                                    setConfirmation({
                                      text: t("Восстановить ревизию {0} базы «{1}» на сервере и на устройстве?", revision.revision, localName(status.vaultId)),
                                      execute: () => void restore(status.vaultId, revision.revision),
                                    })
                                  }
                                  disabled={busy !== null}
                                  aria-busy={busy === `restore:${status.vaultId}:${revision.revision}`}
                                >
                                  {t("Восстановить")}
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
                    {t("Базы в приложении")}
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
                          {t("Привязать")}
                        </Button>
                      </li>
                    ))}
                  </ul>
                  <p className="text-xs text-muted-foreground">{t("Текущий файл базы станет первой ревизией в облаке.")}</p>
                </section>
              ) : null}

              <section className="space-y-2">
                <div className="flex items-center justify-between">
                  <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                    {t("Базы в облаке")}
                  </h3>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => void loadRemote()}
                    disabled={keychainLocked || busy !== null || (remote === null && !remoteError)}
                  >
                    <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                    {remoteError && !keychainLocked ? t("Повторить") : t("Обновить список")}
                  </Button>
                </div>
                {keychainLocked ? null : remoteError ? (
                  <p role="alert" className="text-xs text-destructive">
                    {t("Не удалось загрузить список облачных баз.")} {remoteError}
                  </p>
                ) : remote === null ? (
                  <p role="status" className="text-xs text-muted-foreground">
                    {t("Загружаем список облачных баз…")}
                  </p>
                ) : remote.length === 0 ? (
                  <p className="text-xs text-muted-foreground">{t("Нет новых баз для подключения.")}</p>
                ) : (
                  <>
                    <ul className="space-y-1">
                      {remote.map((vault) => (
                        <li
                          key={vault.id}
                          className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-2"
                        >
                          <div className="min-w-0 flex-1">
                            <p className="truncate text-sm">{vault.name || t("Без названия")}</p>
                            <p className="text-xs text-muted-foreground">
                              {t("ревизия")} {vault.revision} · {formatSize(vault.size)}
                            </p>
                          </div>
                          <Button size="sm" variant="primary" disabled={!!busy} onClick={() => void download(vault)}>
                            {t("Скачать в новый файл")}
                          </Button>
                          {unlinked.length > 0 && (
                            <>
                              <select
                                aria-label={t("Локальная база для подключения к «{0}»", vault.name || vault.id)}
                                value={attachChoice[vault.id] ?? ""}
                                onChange={(event) => {
                                  const path = event.currentTarget.value;
                                  setAttachChoice((current) => ({ ...current, [vault.id]: path }));
                                }}
                                disabled={!!busy}
                                className="h-8 max-w-full rounded-md border border-input bg-background px-2 text-xs"
                              >
                                <option value="">{t("Выбрать файл для замены…")}</option>
                                {unlinked.map((local) => (
                                  <option key={local.id} value={local.id} disabled={local.dirty}>
                                    {local.path}
                                    {local.dirty ? t(" (есть изменения)") : ""}
                                  </option>
                                ))}
                              </select>
                              <Button
                                size="sm"
                                variant="destructive"
                                disabled={
                                  !!busy ||
                                  !unlinked.some((local) => local.id === attachChoice[vault.id] && !local.dirty)
                                }
                                onClick={() =>
                                  setConfirmation({
                                    text: t("Заменить файл {0} версией «{1}» из облака? Прежняя версия сохранится рядом.", attachChoice[vault.id], vault.name),
                                    execute: () => void attach(attachChoice[vault.id], vault.id),
                                  })
                                }
                              >
                                {t("Заменить файл…")}
                              </Button>
                            </>
                          )}
                        </li>
                      ))}
                    </ul>
                    <p className="text-xs text-muted-foreground">
                      {t("При скачивании выберите новое имя. Замена существующего файла требует отдельного подтверждения.")}
                    </p>
                  </>
                )}
              </section>
            </>
          )}
        </div>
      )}
    </Dialog>
  );
}
