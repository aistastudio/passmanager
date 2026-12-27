import { biometricLabel, isWindows } from "../lib/biometrics";
import { backendMessage } from "../../i18n/messages";
import { t } from "../i18n";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { api } from "../lib/api";
import { browserAccess } from "../lib/browser";
import type { TouchIdStatus, VaultInfo } from "../lib/types";
import { BrowserPreferences } from "./BrowserAccess";
import { UpdateSettings } from "./UpdateSettings";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

const key = "passmanager.preferences.v1";
const defaults = { autoSave: true, backgroundSync: true, idleMinutes: 10, clipboardSeconds: 20 };
const idle = [1, 3, 5, 10, 15, 30];
const clipboard = [5, 10, 20, 30, 60];
const backups = [1, 3, 5, 10, 20, 50];
export type Preferences = typeof defaults;
export type TouchIdChange = { kind: "disable" } | { kind: "enable"; password?: string };
type ChangeTouchId = (id: string, change: TouchIdChange) => Promise<string | null>;

export function loadSettings(): Preferences {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "{}");
    return {
      autoSave: typeof saved.autoSave === "boolean" ? saved.autoSave : defaults.autoSave,
      backgroundSync: typeof saved.backgroundSync === "boolean" ? saved.backgroundSync : defaults.backgroundSync,
      idleMinutes: idle.includes(saved.idleMinutes) ? saved.idleMinutes : defaults.idleMinutes,
      clipboardSeconds: clipboard.includes(saved.clipboardSeconds) ? saved.clipboardSeconds : defaults.clipboardSeconds,
    };
  } catch {
    return defaults;
  }
}

export function PreferencesDialog({
  open,
  onCreateVault,
  settings,
  onSave,
  onClose,
  vaults,
  touchIdStatuses,
  touchIdBusy,
  onChangeTouchId,
}: {
  open: boolean;
  onCreateVault: () => void;
  settings: Preferences;
  onSave: (settings: Preferences) => void;
  onClose: () => void;
  vaults: VaultInfo[];
  touchIdStatuses: Record<string, TouchIdStatus>;
  touchIdBusy: boolean;
  onChangeTouchId: ChangeTouchId;
}) {
  const [values, set] = useState(settings);
  const [error, setError] = useState("");
  const [backupRetention, setBackupRetention] = useState<number | null>(null);
  const [savedBackupRetention, setSavedBackupRetention] = useState<number | null>(null);
  const [backupLoadFailed, setBackupLoadFailed] = useState(false);
  const [savingBackup, setSavingBackup] = useState(false);
  const busy = touchIdBusy || savingBackup;
  const backupChoices = backupRetention === null || backups.includes(backupRetention)
    ? backups
    : [...backups, backupRetention].sort((a, b) => a - b);

  useEffect(() => {
    let active = true;
    void api.backupRetention().then((retention) => {
      if (!active) return;
      setBackupRetention(retention);
      setSavedBackupRetention(retention);
    }, () => {
      if (active) setBackupLoadFailed(true);
    });
    return () => { active = false; };
  }, []);

  async function save() {
    setError("");
    if (backupRetention !== null && backupRetention !== savedBackupRetention) {
      setSavingBackup(true);
      try {
        await api.setBackupRetention(backupRetention);
        setSavedBackupRetention(backupRetention);
      } catch {
        setError(t("Не удалось сохранить настройки резервных копий."));
        return;
      } finally {
        setSavingBackup(false);
      }
    }
    try {
      localStorage.setItem(key, JSON.stringify(values));
    } catch {
      setError(t("Не удалось записать настройки на этом компьютере."));
      return;
    }
    onSave(values);
    onClose();
  }
  return (
    <Dialog
      open={open}
      title={t("Настройки")}
      description={t("Для всех баз на этом компьютере")}
      onClose={onClose}
      busy={busy}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("Отмена")}
          </Button>
          <Button variant="primary" onClick={() => void save()} disabled={busy}>
            {t("Применить")}
          </Button>
        </>
      }
    >
      <div className="space-y-5 text-sm">
        <section className="space-y-2 border-b border-border pb-4" aria-labelledby="master-password-heading">
          <h3 id="master-password-heading" className="font-medium">{t("Мастер-пароль базы")}</h3>
          <p className="text-xs text-muted-foreground">
            {t("У каждой базы свой мастер-пароль. Его задают при создании файла. Для существующей базы нужен её текущий пароль. Пароль от личного кабинета используется только для облака.")}
          </p>
          <Button size="sm" onClick={onCreateVault} disabled={busy}>
            {t("Создать базу с мастер-паролем")}
          </Button>
        </section>
        <TouchIdPreferences vaults={vaults} statuses={touchIdStatuses} busy={busy} onChange={onChangeTouchId} />
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            className="mt-1"
            checked={values.autoSave}
            onChange={(e) => set({ ...values, autoSave: e.target.checked })}
          />
          <span>
            {t("Автосохранение на диск")}
            <small className="mt-1 block text-muted-foreground">
              {t("После подтверждения правки сохраняется вся база KDBX 4.1. Для других версий потребуется отдельное действие.")}
            </small>
          </span>
        </label>
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            className="mt-1"
            checked={values.backgroundSync}
            onChange={(e) => set({ ...values, backgroundSync: e.target.checked })}
          />
          <span>
            {t("Получать обновления из облака в фоне")}
            <small className="mt-1 block text-muted-foreground">
              {t("Только для привязанных баз. После сохранения изменения отправляются в облако и при выключенной опции.")}
            </small>
          </span>
        </label>
        <div className="space-y-3 border-t border-border pt-4">
          {(
            [
              ["idleMinutes", t("Блокировать при бездействии"), idle, t("мин")],
              ["clipboardSeconds", t("Очищать скопированный секрет"), clipboard, t("с")],
            ] as const
          ).map(([field, label, choices, unit]) => (
            <label key={field} className="flex items-center justify-between gap-3">
              {label}
              <select
                className="rounded-md border border-input bg-background px-2 py-1.5"
                value={values[field]}
                onChange={(e) => set({ ...values, [field]: Number(e.target.value) })}
              >
                {choices.map((n) => (
                  <option key={n} value={n}>
                    {n} {unit}
                  </option>
                ))}
              </select>
            </label>
          ))}
        </div>
        <section className="space-y-2 border-t border-border pt-4" aria-labelledby="local-backups-heading">
          <h3 id="local-backups-heading" className="font-medium">{t("Локальные резервные копии")}</h3>
          <label className="flex items-center justify-between gap-3">
            {t("Копий на каждую базу")}
            <select
              className="rounded-md border border-input bg-background px-2 py-1.5"
              value={backupRetention ?? ""}
              disabled={backupRetention === null || busy}
              onChange={(event) => setBackupRetention(Number(event.target.value))}
            >
              {backupRetention === null && <option value="">—</option>}
              {backupChoices.map((choice) => <option key={choice} value={choice}>{choice}</option>)}
            </select>
          </label>
          <p className="text-xs text-muted-foreground">
            {t("Перед заменой файла сохраняется предыдущая зашифрованная версия. Для просмотра и восстановления выберите «Локальные резервные копии» в меню «…» рядом с базой.")}
          </p>
          {backupLoadFailed && (
            <p role="alert" className="text-xs text-destructive">{t("Не удалось загрузить настройки резервных копий.")}</p>
          )}
        </section>
        {browserAccess.available() && <BrowserPreferences />}
        <UpdateSettings />
        {error && (
          <p role="alert" className="text-destructive">
            {error}
          </p>
        )}
      </div>
    </Dialog>
  );
}

function canEnableTouchId(vault: VaultInfo | undefined, status: TouchIdStatus | undefined) {
  return !!vault && !vault.usesKeyFile && !vault.missing && status?.supported && status.available && !status.enabled;
}

function TouchIdPreferences({
  vaults,
  statuses,
  busy,
  onChange,
}: {
  vaults: VaultInfo[];
  statuses: Record<string, TouchIdStatus>;
  busy: boolean;
  onChange: ChangeTouchId;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<{ id: string; message: string } | null>(null);
  const request = useRef(false);
  const selected = vaults.find((vault) => vault.id === confirming);
  const canConfirm = !!selected?.locked && canEnableTouchId(selected, statuses[selected.id]);

  useEffect(() => {
    if (!canConfirm) {
      setConfirming(null);
      setPassword("");
    }
  }, [canConfirm]);

  useEffect(() => {
    const clearPassword = () => setPassword("");
    window.addEventListener("blur", clearPassword);
    document.addEventListener("visibilitychange", clearPassword);
    return () => {
      window.removeEventListener("blur", clearPassword);
      document.removeEventListener("visibilitychange", clearPassword);
    };
  }, []);

  const change = async (id: string, action: TouchIdChange) => {
    if (busy || request.current) return;
    request.current = true;
    setError(null);
    setPassword("");
    const message = await onChange(id, action);
    request.current = false;
    if (message) setError({ id, message });
    else setConfirming(null);
  };

  const confirm = (event: FormEvent) => {
    event.preventDefault();
    if (confirming && canConfirm && password.length) void change(confirming, { kind: "enable", password });
  };

  const supportedVaults = vaults.filter((vault) => statuses[vault.id]?.supported);
  if (!supportedVaults.length) return null;

  return (
    <section className="space-y-3 border-b border-border pb-4" aria-labelledby="touch-id-heading">
      <div>
        <h3 id="touch-id-heading" className="font-medium">
          {isWindows() ? "Windows Hello" : "Touch ID"}
        </h3>
        <p className="mt-1 text-xs text-muted-foreground">
          {isWindows() ? t("Для открытой базы подтвердите действие через Windows Hello. Привязка действует только на этом компьютере.") : t("Для открытой базы достаточно приложить палец. Зашифрованная копия мастер-пароля останется на этом Mac. Включение и отключение вступают в силу сразу.")}
        </p>
      </div>
      {supportedVaults.map((vault) => {
        const status = statuses[vault.id];
        const label = supportedVaults.some((other) => other.id !== vault.id && other.name === vault.name)
          ? `${vault.name} (${vault.path})`
          : vault.name;
        const canEnable = canEnableTouchId(vault, status);
        const state = !status.enabled
          ? t("Выключен")
          : status.available
            ? t("Включён")
            : biometricLabel("Включён · Touch ID недоступен");
        const description = vault.usesKeyFile ? t("Базу с ключ-файлом нужно открывать вручную.") : !status.available
          ? backendMessage(status.reason ?? biometricLabel("Touch ID сейчас недоступен."))
          : !status.enabled && vault.missing
            ? vault.dirty
              ? t("Откройте черновик и сохраните базу через «Сохранить как…».")
              : t("Сначала подключите файл базы заново.")
            : vault.locked && !status.enabled
              ? t("Введите пароль здесь один раз. База останется заблокированной.")
              : null;
        return (
          <div key={vault.id} className="space-y-2 rounded-md border border-border p-3">
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <p className="truncate font-medium">{vault.name}</p>
                <p className="truncate text-xs text-muted-foreground" title={vault.path}>
                  {vault.path}
                </p>
                <p className="text-xs text-muted-foreground">{state}</p>
                {description && <p className="mt-1 text-xs text-muted-foreground">{description}</p>}
              </div>
              {status.enabled ? (
                <Button
                  type="button"
                  size="sm"
                  disabled={busy}
                  aria-label={biometricLabel("Отключить Touch ID для {0}", label)}
                  onClick={() => {
                    setConfirming(null);
                    void change(vault.id, { kind: "disable" });
                  }}
                >
                  {t("Отключить")}
                </Button>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  disabled={busy || !canEnable || confirming === vault.id}
                  aria-label={biometricLabel("Включить Touch ID для {0}", label)}
                  onClick={() => {
                    setConfirming(vault.locked ? vault.id : null);
                    setPassword("");
                    setError(null);
                    if (!vault.locked) void change(vault.id, { kind: "enable" });
                  }}
                >
                  {t("Включить")}
                </Button>
              )}
            </div>
            {confirming === vault.id && canConfirm && (
              <form className="space-y-2" onSubmit={confirm}>
                <Field label={t("Подтвердите мастер-пароль")} htmlFor="touch-id-password">
                  <Input
                    id="touch-id-password"
                    type="password"
                    value={password}
                    onChange={(event) => setPassword(event.target.value)}
                    disabled={busy}
                    autoComplete="current-password"
                    autoFocus
                    spellCheck={false}
                  />
                </Field>
                <div className="flex flex-wrap justify-end gap-2">
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => {
                      setConfirming(null);
                      setPassword("");
                    }}
                  >
                    {t("Отмена включения")}
                  </Button>
                  <Button size="sm" type="submit" variant="primary" disabled={busy || !password.length} aria-busy={busy}>
                    {busy ? biometricLabel("Ожидаем Touch ID…") : t("Подтвердить и включить")}
                  </Button>
                </div>
              </form>
            )}
            {error?.id === vault.id && (
              <p role="alert" className="text-xs text-destructive">{error.message}</p>
            )}
          </div>
        );
      })}
    </section>
  );
}
