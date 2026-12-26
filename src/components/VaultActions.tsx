import { useState, type FormEvent } from "react";
import { FolderOpen, History, KeyRound, Pencil, Unlink } from "lucide-react";
import { t } from "../i18n";
import { api, type VaultCredentials } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { isAppError } from "../lib/format";
import type { VaultInfo, VaultSnapshot, VaultSyncStatus } from "../lib/types";
import { BackupManager } from "./BackupManager";
import { KeyFileField, KeyOnlyOption } from "./KeyFileField";
import { Dialog } from "./ui/Dialog";
import { Button } from "./ui/Button";
import { Field, Input } from "./ui/Input";

interface Props {
  vault: VaultInfo;
  snapshot?: VaultSnapshot;
  sync?: VaultSyncStatus;
  onClose: () => void;
  onRemove: () => void;
  onRename: (name: string) => Promise<void>;
  onChange: (keys: VaultCredentials) => Promise<void>;
}

export function VaultActions({ vault, snapshot, sync, onClose, onRemove, onRename, onChange }: Props) {
  const [view, setView] = useState<"info" | "rename" | "credentials" | "backups">("info");
  const [name, setName] = useState(vault.name);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const act = async (operation: () => Promise<void>) => {
    if (busy) return;
    setError("");
    setBusy(true);
    try {
      await operation();
      onClose();
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  if (view === "backups") return <BackupManager vault={vault} onClose={onClose} />;
  if (view === "credentials") return <Credentials vault={vault} linked={!!sync?.remoteId} onClose={onClose} onChange={onChange} />;
  if (view === "rename") return (
    <Dialog open title={t("Переименовать базу")} onClose={onClose} busy={busy} footer={<>
      <Button variant="ghost" disabled={busy} onClick={onClose}>{t("Отмена")}</Button>
      <Button variant="primary" form="rename-vault" type="submit" disabled={busy || !name.trim() || name.trim() === vault.name}>{t("Сохранить")}</Button>
    </>}>
      <form id="rename-vault" onSubmit={(event) => {
        event.preventDefault();
        if (name.trim() && name.trim() !== vault.name) void act(() => onRename(name.trim()));
      }}>
        <Field label={t("Название базы")} htmlFor="vault-name" error={error}
          hint={t("Название хранится внутри KDBX. Имя файла и путь не меняются. При блокировке видно только имя файла.")}>
          <Input id="vault-name" data-autofocus value={name} onChange={(event) => setName(event.target.value)} disabled={busy} maxLength={128} />
        </Field>
      </form>
    </Dialog>
  );

  const stats = [
    [t("Формат"), vault.format ?? "—"],
    [t("Записи"), vault.entryCount ?? "—"],
    [t("Группы"), vault.groupCount ?? "—"],
    [t("Вложения"), snapshot?.entries.reduce((sum, item) => sum + item.attachmentCount, 0) ?? "—"],
    [t("Ключ-файл"), vault.usesKeyFile == null ? "—" : vault.usesKeyFile ? t("Используется") : t("Не используется")],
    [t("Облако"), sync?.remoteId ? t("Версия ") + (sync.revision ?? "—") : t("Не подключено")],
  ];
  const blockChange = vault.locked || vault.dirty || !vault.canSave || vault.missing || !!snapshot?.recoveryConflict || !!sync?.conflictCopy;
  return (
    <Dialog open title={vault.name} onClose={onClose} busy={busy}>
      <div className="space-y-4 text-sm">
        <p className="break-all font-mono text-xs text-muted-foreground">{vault.path}</p>
        <dl aria-label={t("Свойства базы")} className="grid grid-cols-2 gap-3 border-y border-border py-3">
          {stats.map(([label, value]) => <div key={label}>
            <dt className="text-xs text-muted-foreground">{label}</dt>
            <dd className="mt-0.5 font-medium tabular-nums">{value}</dd>
          </div>)}
        </dl>
        {blockChange && <p className="text-xs text-muted-foreground">{vault.locked
          ? t("Разблокируйте базу для изменения названия или ключей.")
          : t("Перед сменой ключей устраните конфликты и сохраните базу в формате KDBX 4.")}</p>}
        <div className="flex flex-col items-stretch">
          <Button className="justify-start" variant="ghost" disabled={busy || vault.locked} onClick={() => setView("rename")}>
            <Pencil aria-hidden className="size-4" />{t("Переименовать базу")}
          </Button>
          <Button className="justify-start" variant="ghost" disabled={busy || blockChange} onClick={() => setView("credentials")}>
            <KeyRound aria-hidden className="size-4" />{t("Изменить мастер-пароль или ключ-файл")}
          </Button>
          <Button className="justify-start" variant="ghost" disabled={busy} onClick={() => setView("backups")}>
            <History aria-hidden className="size-4" />{t("Локальные резервные копии")}
          </Button>
          <Button className="justify-start" variant="ghost" disabled={busy || vault.missing} onClick={() => void act(() => api.revealVault(vault.id))}>
            <FolderOpen aria-hidden className="size-4" />{t("Показать файл в папке")}
          </Button>
          <Button className="justify-start" variant="ghost" disabled={busy} onClick={onRemove}>
            <Unlink aria-hidden className="size-4" />{t("Убрать из списка")}
          </Button>
        </div>
        {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
      </div>
    </Dialog>
  );
}

function Credentials({ vault, linked, onClose, onChange }: Pick<Props, "vault" | "onClose" | "onChange"> & { linked: boolean }) {
  const [currentPassword, setCurrent] = useState("");
  const [currentKeyFile, setCurrentFile] = useState<string>();
  const [newPassword, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [newKeyFile, setNewFile] = useState<string>();
  const [keyOnly, setKeyOnly] = useState(false);
  const [removeKey, setRemoveKey] = useState(false);
  const [upgrade, setUpgrade] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const droppingFile = !!(vault.usesKeyFile || currentKeyFile) && !newKeyFile;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || vault.locked) return;
    if (!currentPassword && !currentKeyFile) return setError(t("Укажите текущий пароль или ключ-файл."));
    if (!keyOnly && [...newPassword].length < 8) return setError(t("Мастер-пароль должен быть не короче {0} символов", 8));
    if (!keyOnly && newPassword !== confirm) return setError(t("Пароли не совпадают"));
    if ((keyOnly && !newKeyFile) || (droppingFile && !removeKey) || (vault.needsUpgrade && !upgrade)) return;
    setError("");
    setBusy(true);
    try {
      await onChange({ currentPassword, currentKeyFile, newPassword: keyOnly ? "" : newPassword, newKeyFile, allowUpgrade: upgrade });
      onClose();
    } catch (reason) {
      const failedWrite = isAppError(reason) && ["io", "external_change"].includes(reason.code);
      setError(failedWrite ? errorMessage(reason) + " " + t("Проверьте быструю разблокировку. Возможно, её нужно настроить заново.") : errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  return <Dialog open title={t("Изменить мастер-пароль или ключ-файл")} description={vault.name}
    onClose={onClose} busy={busy} footer={<>
      <Button variant="ghost" disabled={busy} onClick={onClose}>{t("Отмена")}</Button>
      <Button variant="primary" type="submit" form="vault-credentials" disabled={busy || vault.locked || (droppingFile && !removeKey) || (vault.needsUpgrade && !upgrade)}>
        {t("Сохранить изменения")}
      </Button>
    </>}>
    <form id="vault-credentials" className="space-y-4" onSubmit={(event) => void submit(event)}>
      <Field label={t("Текущий мастер-пароль")} htmlFor="vault-current">
        <Input data-autofocus id="vault-current" type="password" autoComplete="current-password" disabled={busy}
          value={currentPassword} onChange={(event) => setCurrent(event.target.value)} />
      </Field>
      <KeyFileField label={t("Текущий ключ-файл")} value={currentKeyFile} onBusy={setBusy} disabled={busy}
        onChange={(path) => { setCurrentFile(path); setRemoveKey(false); }} />
      <div className="space-y-3 border-t border-border pt-4">
        {!keyOnly && <>
          <Field label={t("Новый мастер-пароль")} htmlFor="vault-password">
            <Input id="vault-password" type="password" autoComplete="new-password" value={newPassword} disabled={busy}
              onChange={(event) => setPassword(event.target.value)} />
          </Field>
          <Field label={t("Повторите пароль")} htmlFor="vault-confirm">
            <Input id="vault-confirm" type="password" autoComplete="new-password" value={confirm} disabled={busy}
              onChange={(event) => setConfirm(event.target.value)} />
          </Field>
        </>}
        <KeyFileField label={t("Новый ключ-файл")} value={newKeyFile} create onBusy={setBusy} disabled={busy}
          onChange={(file) => { setNewFile(file); setRemoveKey(false); if (!file) setKeyOnly(false); }} />
        {currentKeyFile && !newKeyFile && <Button size="sm" type="button" disabled={busy}
          onClick={() => setNewFile(currentKeyFile)}>{t("Сохранить текущий ключ-файл")}</Button>}
        {newKeyFile && <KeyOnlyOption checked={keyOnly} disabled={busy} onChange={(value) => {
          setKeyOnly(value); setPassword(""); setConfirm("");
        }} />}
        {droppingFile && <label className="flex items-start gap-2 text-xs">
          <input type="checkbox" checked={removeKey} disabled={busy} onChange={(e) => setRemoveKey(e.target.checked)} />
          {t("Убрать ключ-файл и оставить только пароль")}
        </label>}
        {vault.needsUpgrade && <label className="flex items-start gap-2 text-xs">
          <input type="checkbox" checked={upgrade} disabled={busy} onChange={(e) => setUpgrade(e.target.checked)} />
          {t("Обновить формат базы до KDBX 4.1")}
        </label>}
      </div>
      <p className="text-xs leading-relaxed text-muted-foreground">
        {t("Для прежних копий нужны старые ключи. Быструю разблокировку потребуется настроить заново.")}
        {linked && " " + t("После синхронизации на остальных устройствах понадобятся новые ключи.")}
      </p>
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
    </form>
  </Dialog>;
}
