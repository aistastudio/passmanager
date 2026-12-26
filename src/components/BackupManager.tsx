import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { Archive, Check, RefreshCw } from "lucide-react";
import { locale } from "../../i18n/language";
import { t } from "../i18n";
import { dialogs } from "../lib/api";
import {
  backups, backupText, type BackupCredentials, type BackupInfo, type BackupPreview,
} from "../lib/backups";
import { cn } from "../lib/cn";
import { formatBytes } from "../lib/format";
import type { VaultInfo } from "../lib/types";
import { KeyFileField } from "./KeyFileField";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

type Props = {
  vault: VaultInfo;
  onClose: () => void;
};

type Operation = "preview" | "restore";
type Message = Parameters<typeof backupText>[0];

function failure(cause: unknown, fallback: Message): Message {
  const code = cause && typeof cause === "object" && "code" in cause ? cause.code : undefined;
  switch (code) {
    case "backup_busy": return "Файл занят. Повторите попытку.";
    case "backup_missing":
    case "not_found":
    case "stale": return "Резервная копия больше недоступна. Обновите список.";
    case "backup_changed": return "Содержимое резервной копии изменилось. Обновите список.";
    case "destination_linked": return "Этот путь связан с облачной базой. Выберите другое имя файла.";
    case "backup_destination_exists": return "Файл уже существует. Выберите новое имя.";
    case "backup_unavailable": return "Не удалось прочитать резервные копии.";
    case "backup_restore_failed": return "Не удалось записать восстановленную копию.";
    case "invalid_input":
      return fallback === "Не удалось записать восстановленную копию."
        ? "Выберите отдельный файл .kdbx для восстановления." : fallback;
    case "wrong_password":
    case "bad_format":
    case "open_failed":
    case "key_file_read": return "Не удалось открыть копию. Проверьте пароль и файл-ключ.";
    default: return fallback;
  }
}

export function BackupManager(props: Props) {
  const { id, path, locked } = props.vault;
  return <BackupDialog key={JSON.stringify([id, path, locked])} {...props} />;
}

function BackupDialog({ vault, onClose }: Props) {
  const [rows, setRows] = useState<BackupInfo[] | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [selected, setSelected] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [keyFilePath, setKeyFilePath] = useState<string | null>(null);
  const [pickingKeyFile, setPickingKeyFile] = useState(false);
  const [preview, setPreview] = useState<BackupPreview | null>(null);
  const [operation, setOperation] = useState<Operation | null>(null);
  const [error, setError] = useState<Message | null>(null);
  const [restoredPath, setRestoredPath] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const live = useRef(false);
  const verified = useRef<BackupCredentials | null>(null);
  const passwordId = useId();
  const selectId = useId();

  useLayoutEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      verified.current = null;
    };
  }, []);

  useEffect(() => {
    let active = true;
    void backups.list(vault.id).then((result) => {
      if (!active) return;
      setRows(result);
      setSelected(result[0]?.id ?? null);
      setLoading(false);
    }).catch((cause) => {
      if (!active) return;
      setError(failure(cause, "Не удалось прочитать резервные копии."));
      setLoading(false);
    });
    return () => { active = false; };
  }, [vault.id, refresh]);

  function clearSelection() {
    setPassword("");
    setKeyFilePath(null);
    setPreview(null);
    setError(null);
    setRestoredPath(null);
    verified.current = null;
  }

  function reload() {
    clearSelection();
    setRows(null);
    setSelected(null);
    setLoading(true);
    setRefresh((attempt) => attempt + 1);
  }

  async function verify(event: FormEvent) {
    event.preventDefault();
    if (!selected || operation !== null || pickingKeyFile || (!password && !keyFilePath)) return;
    setError(null);
    setRestoredPath(null);
    setOperation("preview");
    const credentials = { password: password || null, keyFilePath };
    setPassword("");
    try {
      const result = await backups.preview(vault.id, selected, credentials);
      if (live.current) {
        verified.current = credentials;
        setPreview(result);
      }
    } catch (cause) {
      if (live.current) {
        setError(failure(cause, "Не удалось проверить резервную копию."));
      }
    } finally {
      if (live.current) setOperation(null);
    }
  }

  async function restore() {
    if (!selected || !verified.current || operation !== null) return;
    setError(null);
    setOperation("restore");
    try {
      const defaultPath = vault.path.replace(/\.kdbx$/i, "") + "-restored.kdbx";
      const path = await dialogs.pickSavePath(defaultPath, true);
      if (!path || !live.current || !verified.current) return;
      await backups.restore(vault.id, selected, path, verified.current);
      if (live.current) {
        clearSelection();
        setRestoredPath(path);
      }
    } catch (cause) {
      if (live.current) {
        const message = failure(cause, "Не удалось записать восстановленную копию.");
        if (message === "Резервная копия больше недоступна. Обновите список."
            || message === "Содержимое резервной копии изменилось. Обновите список."
            || message === "Не удалось открыть копию. Проверьте пароль и файл-ключ.") {
          clearSelection();
        }
        setError(message);
      }
    } finally {
      if (live.current) setOperation(null);
    }
  }

  const busy = operation !== null || pickingKeyFile;
  const selectedRow = rows?.find((backup) => backup.id === selected);
  const dateLabel = (timestamp: number) => new Date(timestamp * 1000).toLocaleString(locale());
  return (
    <Dialog
      open
      title={backupText("Локальные резервные копии")}
      description={vault.name}
      onClose={onClose}
      busy={operation === "restore"}
      footer={
        <>
          <Button variant="ghost" onClick={reload} disabled={loading || busy}>
            <RefreshCw className="size-4" aria-hidden /> {backupText("Обновить список")}
          </Button>
          <Button onClick={onClose} disabled={operation === "restore"}>{t("Готово")}</Button>
        </>
      }
    >
      <div className="space-y-4">
        {loading && <p role="status" className="text-sm">{backupText("Ищем резервные копии…")}</p>}
        {rows?.length === 0 && (
          <p className="flex items-start gap-2 text-sm text-muted-foreground">
            <Archive className="mt-0.5 size-4 shrink-0" aria-hidden />
            {backupText("Резервных копий пока нет. Копии создаются при замене файла базы.")}
          </p>
        )}
        {rows && selectedRow && (
          <Field label={backupText("Выберите копию")} htmlFor={selectId}>
            <select
              id={selectId}
              className="h-9 w-full rounded-md border border-input bg-background px-2 text-sm text-foreground"
              value={selectedRow.id}
              disabled={busy}
              data-autofocus
              onChange={(event) => {
                clearSelection();
                setSelected(event.target.value);
              }}
            >
              <optgroup label={backupText("Дата и размер")}>
                {rows.map(({ id, createdAt, size }) => (
                  <option key={id} value={id}>{dateLabel(createdAt)} · {formatBytes(size)}</option>
                ))}
              </optgroup>
            </select>
          </Field>
        )}
        {selectedRow && !preview && (
          <form onSubmit={verify} className="space-y-3">
            <Field label={backupText("Мастер-пароль копии")} htmlFor={passwordId}>
              <Input
                id={passwordId}
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                disabled={busy}
              />
            </Field>
            <p className="text-xs text-muted-foreground">
              {backupText("Используйте пароль и файл-ключ, которые защищали эту версию базы.")}
            </p>
            <KeyFileField
              value={keyFilePath ?? undefined}
              onChange={(file) => { setKeyFilePath(file ?? null); setError(null); }}
              disabled={busy}
              onBusy={setPickingKeyFile}
            />
            <Button type="submit" variant="primary" disabled={busy || (!password && !keyFilePath)}>
              {backupText(operation === "preview" ? "Проверяем копию…" : "Проверить и посмотреть")}
            </Button>
          </form>
        )}
        {preview && (
          <section aria-label={backupText("Резервная копия проверена")} className="space-y-2 rounded-lg border border-border p-3 text-sm">
            <h3 role="status" className="flex items-center gap-2 font-semibold">
              <Check className="size-4 shrink-0" aria-hidden /> {backupText("Резервная копия проверена")}
            </h3>
            <p className="text-muted-foreground">
              {backupText("Группы — {0}", preview.groupCount)} · {backupText("Записи — {0}", preview.entryCount)}
            </p>
            {preview.titles.length > 0 && (
              <ul
                aria-label={backupText("Заголовки записей")}
                className="max-h-44 space-y-0.5 overflow-y-auto rounded-md bg-muted/50 px-3 py-2"
              >
                {preview.titles.map((title, index) => (
                  <li key={index} className={cn("break-words", !title && "text-muted-foreground")}>
                    {title || backupText("Без доступного заголовка")}
                  </li>
                ))}
              </ul>
            )}
            {preview.entryCount > preview.titles.length && (
              <p className="text-xs text-muted-foreground">
                {backupText("Показано {0} из {1} записей.", preview.titles.length, preview.entryCount)}
              </p>
            )}
            <Button variant="primary" onClick={() => void restore()} disabled={busy}>
              {backupText("Восстановить в новый файл…")}
            </Button>
          </section>
        )}
        {restoredPath && (
          <p role="status" className="break-all text-sm">{backupText("Копия сохранена в {0}", restoredPath)}</p>
        )}
        {error && <p role="alert" className="text-sm text-destructive">{backupText(error)}</p>}
      </div>
    </Dialog>
  );
}
