import { backendMessage } from "../../i18n/messages";
import { locale } from "../../i18n/language";
import { t } from "../i18n";
import { useEffect, useRef, useState } from "react";
import { ArrowLeft, Cloud, HardDrive } from "lucide-react";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { formatBytes, pluralize } from "../lib/format";
import type { ConflictPreview, DeviceInfo, RemoteRevision, VaultSyncStatus } from "../lib/types";
import { Button } from "./ui/Button";

export type ConflictChoice = "local" | "remote" | "both";
interface Props {
  status: VaultSyncStatus;
  name: string;
  devices: DeviceInfo[] | null;
  busy: boolean;
  onBack: () => void;
  onChoose: (choice: ConflictChoice, token: string) => void;
}

const kinds = { get localOnly() { return t("Только здесь"); }, get remoteOnly() { return t("Только в облаке"); }, get modified() { return t("Различается"); } };
const actions = {
  local: {
    get label() { return t("Выбрать локальную"); },
    get help() { return t("Локальный файл станет новой ревизией для всех устройств. Копия прежней облачной версии останется на диске."); },
  },
  remote: {
    get label() { return t("Выбрать облачную"); },
    get help() { return t("Облачная версия заменит локальный файл. Исходный файл сохранится в папке .passmanager-backups рядом с базой."); },
  },
  both: {
    get label() { return t("Оставить обе"); },
    get help() { return t("Исходная база останется на этом компьютере без синхронизации. Копия облачной версии появится в списке баз и продолжит синхронизироваться."); },
  },
};
const date = (value: string | null) => (value ? new Date(value).toLocaleString(locale()) : t("Время неизвестно"));

/** Содержимое конфликтных файлов сравнивает Rust. Сетевые метаданные необязательны. */
export function ConflictReview({ status, name, devices, busy, onBack, onChoose }: Props) {
  const { vaultId, remoteId, revision } = status;
  const [preview, setPreview] = useState<ConflictPreview | null>(null);
  const [error, setError] = useState("");
  const [history, setHistory] = useState<RemoteRevision[] | null>(null);
  const [attempt, retry] = useState(0);
  const [choice, choose] = useState<ConflictChoice | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (choice) cancel.current?.focus();
    else heading.current?.focus();
  }, [choice]);
  useEffect(() => {
    let stale = false;
    setPreview(null);
    setError("");
    setHistory(null);
    if (!remoteId || revision === null) {
      setError(t("Нет данных о ревизии. Обновите список баз."));
      return;
    }
    void api
      .syncConflictPreview(vaultId, remoteId, revision)
      .then((result) => {
        if (!stale) setPreview(result);
      })
      .catch((cause) => {
        if (!stale) setError(errorMessage(cause));
      });
    void api
      .syncRevisions(vaultId)
      .then((result) => {
        if (!stale) setHistory(result);
      })
      .catch(() => {
        if (!stale) setHistory([]);
      });
    return () => {
      stale = true;
    };
  }, [vaultId, remoteId, revision, attempt]);

  const cloud = history?.find((row) => row.revision === revision);
  const newer = history?.some((row) => row.revision > (revision ?? 0));
  const remoteDevice = cloud && devices?.find((device) => device.id === cloud.deviceId);
  const localDevice = devices?.find((device) => device.current);
  return (
    <section className="space-y-4 text-sm" aria-label={t("Сравнение версий")}>
      <Button size="sm" variant="ghost" disabled={busy} onClick={onBack}>
        <ArrowLeft className="size-4" aria-hidden /> {t("К списку баз")}
      </Button>
      <h3 ref={heading} tabIndex={-1} className="break-words font-semibold outline-none">
        {name} {t("· Конфликт версий")}
      </h3>
      {error ? (
        <div role="alert" className="space-y-2 break-words">
          <p>{t("Не удалось проверить файлы.")} {error}</p>
          <Button size="sm" onClick={() => retry((n) => n + 1)}>
            {t("Повторить сравнение")}
          </Button>
        </div>
      ) : !preview ? (
        <p role="status">{t("Сравниваем файлы на этом компьютере…")}</p>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3 text-xs">
            <div className="min-w-0 space-y-1 break-words rounded-lg border border-border p-3">
              <h4 className="flex items-center gap-2 text-sm font-medium">
                <HardDrive className="size-4 shrink-0" aria-hidden /> {t("Локальная версия")}
              </h4>
              <p>{localDevice?.name || t("Этот компьютер")}</p>
              <p className="text-muted-foreground">
                {date(preview.localModified)} · {formatBytes(preview.localSize)}
              </p>
            </div>
            <div className="min-w-0 space-y-1 break-words rounded-lg border border-border p-3">
              <h4 className="flex items-center gap-2 text-sm font-medium">
                <Cloud className="size-4 shrink-0" aria-hidden /> {t("Облако · ревизия")} {revision}
              </h4>
              <p>
                {remoteDevice?.name ||
                  (cloud
                    ? t("Устройство ") + cloud.deviceId.slice(0, 8)
                    : history
                      ? t("Устройство неизвестно")
                      : t("Запрашиваем историю…"))}
              </p>
              <p className="text-muted-foreground">
                {date(cloud?.createdAt ?? null)} · {formatBytes(preview.remoteSize)}
              </p>
            </div>
          </div>
          <details className="break-all text-xs text-muted-foreground">
            <summary className="cursor-pointer">{t("Расположение файлов")}</summary>
            <p className="mt-2">{t("Исходный файл ·")} {vaultId}</p>
            <p className="mt-1">{t("Копия из облака ·")} {preview.copyPath}</p>
          </details>
          {newer && (
            <p role="status" className="text-warning">
              {t("На сервере есть более новая ревизия. При выборе основной версии потребуется повторное сравнение.")}
            </p>
          )}
          {preview.reason ? (
            <p role="status" className="rounded-md bg-muted p-3">
              {backendMessage(preview.reason)}
            </p>
          ) : (
            <div className="space-y-2">
              <p className="font-medium">
                {preview.total
                  ? t("{0} {1} в записях", preview.total, pluralize(preview.total, [t("различие"), t("различия"), t("различий")]))
                  : t("Различий в записях не найдено")}
              </p>
              {preview.total > 0 && (
                <ul className="max-h-48 divide-y divide-border overflow-auto rounded-md border border-border text-xs">
                  {preview.changes.map(({ kind, title, remoteTitle }, i) => (
                    <li className="flex items-center justify-between gap-3 px-3 py-2" key={i}>
                      <span className="min-w-0 break-words">
                        {title || t("Без названия")}
                        {remoteTitle && remoteTitle !== title ? " → " + remoteTitle : ""}
                      </span>
                      <span className="shrink-0 text-muted-foreground">{kinds[kind]}</span>
                    </li>
                  ))}
                </ul>
              )}
              {preview.total > preview.changes.length && <p>{t("Показаны первые")} {preview.changes.length}.</p>}
              <p className="text-xs text-muted-foreground">
                {t("Сравнение выполняется на этом компьютере. Значения полей скрыты.")}
              </p>
            </div>
          )}
          {choice ? (
            <div role="alert" className="space-y-3 rounded-lg border border-border p-3">
              <p>{actions[choice].help}</p>
              <div className="flex flex-wrap gap-2">
                <Button ref={cancel} size="sm" variant="ghost" disabled={busy} onClick={() => choose(null)}>
                  {t("Отмена")}
                </Button>
                <Button
                  size="sm"
                  variant={choice === "both" ? "primary" : "destructive"}
                  disabled={busy}
                  onClick={() => onChoose(choice, preview.token)}
                >
                  {busy ? t("Применяем…") : choice === "both" ? t("Сохранить обе базы") : t("Подтвердить замену")}
                </Button>
              </div>
            </div>
          ) : (
            <div className="flex flex-wrap gap-2">
              {(["both", "local", "remote"] as const)
                .filter((key) => (key === "local" ? preview.localValid : preview.remoteValid))
                .map((key) => (
                  <Button
                    key={key}
                    size="sm"
                    variant={key === "both" ? "primary" : "secondary"}
                    disabled={busy}
                    onClick={() => choose(key)}
                  >
                    {actions[key].label}
                  </Button>
                ))}
            </div>
          )}
        </>
      )}
    </section>
  );
}
