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

const kinds = { localOnly: "Только здесь", remoteOnly: "Только в облаке", modified: "Различается" };
const actions = {
  local: {
    label: "Выбрать локальную",
    help: "Локальный файл станет новой ревизией для всех устройств. Копия прежней облачной версии останется на диске.",
  },
  remote: {
    label: "Выбрать облачную",
    help: "Облачная версия заменит локальный файл. Рядом сохранится резервная копия исходного файла.",
  },
  both: {
    label: "Оставить обе",
    help: "Исходная база останется на этом компьютере без синхронизации. Копия облачной версии появится в списке баз и продолжит синхронизироваться.",
  },
};
const date = (value: string | null) => (value ? new Date(value).toLocaleString("ru-RU") : "Время неизвестно");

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
      setError("Нет данных о ревизии. Обновите список баз.");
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
    <section className="space-y-4 text-sm" aria-label="Сравнение версий">
      <Button size="sm" variant="ghost" disabled={busy} onClick={onBack}>
        <ArrowLeft className="size-4" aria-hidden /> К списку баз
      </Button>
      <h3 ref={heading} tabIndex={-1} className="break-words font-semibold outline-none">
        {name} · Конфликт версий
      </h3>
      {error ? (
        <div role="alert" className="space-y-2 break-words">
          <p>Не удалось проверить файлы. {error}</p>
          <Button size="sm" onClick={() => retry((n) => n + 1)}>
            Повторить сравнение
          </Button>
        </div>
      ) : !preview ? (
        <p role="status">Сравниваем файлы на этом компьютере…</p>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3 text-xs">
            <div className="min-w-0 space-y-1 break-words rounded-lg border border-border p-3">
              <h4 className="flex items-center gap-2 text-sm font-medium">
                <HardDrive className="size-4 shrink-0" aria-hidden /> Локальная версия
              </h4>
              <p>{localDevice?.name || "Этот компьютер"}</p>
              <p className="text-muted-foreground">
                {date(preview.localModified)} · {formatBytes(preview.localSize)}
              </p>
            </div>
            <div className="min-w-0 space-y-1 break-words rounded-lg border border-border p-3">
              <h4 className="flex items-center gap-2 text-sm font-medium">
                <Cloud className="size-4 shrink-0" aria-hidden /> Облако · ревизия {revision}
              </h4>
              <p>
                {remoteDevice?.name ||
                  (cloud
                    ? "Устройство " + cloud.deviceId.slice(0, 8)
                    : history
                      ? "Устройство неизвестно"
                      : "Запрашиваем историю…")}
              </p>
              <p className="text-muted-foreground">
                {date(cloud?.createdAt ?? null)} · {formatBytes(preview.remoteSize)}
              </p>
            </div>
          </div>
          <details className="break-all text-xs text-muted-foreground">
            <summary className="cursor-pointer">Расположение файлов</summary>
            <p className="mt-2">Исходный файл · {vaultId}</p>
            <p className="mt-1">Копия из облака · {preview.copyPath}</p>
          </details>
          {newer && (
            <p role="status" className="text-warning">
              На сервере есть более новая ревизия. При выборе основной версии потребуется повторное сравнение.
            </p>
          )}
          {preview.reason ? (
            <p role="status" className="rounded-md bg-muted p-3">
              {preview.reason}
            </p>
          ) : (
            <div className="space-y-2">
              <p className="font-medium">
                {preview.total
                  ? `${preview.total} ${pluralize(preview.total, ["различие", "различия", "различий"])} в записях`
                  : "Различий в записях не найдено"}
              </p>
              {preview.total > 0 && (
                <ul className="max-h-48 divide-y divide-border overflow-auto rounded-md border border-border text-xs">
                  {preview.changes.map(({ kind, title, remoteTitle }, i) => (
                    <li className="flex items-center justify-between gap-3 px-3 py-2" key={i}>
                      <span className="min-w-0 break-words">
                        {title || "Без названия"}
                        {remoteTitle && remoteTitle !== title ? " → " + remoteTitle : ""}
                      </span>
                      <span className="shrink-0 text-muted-foreground">{kinds[kind]}</span>
                    </li>
                  ))}
                </ul>
              )}
              {preview.total > preview.changes.length && <p>Показаны первые {preview.changes.length}.</p>}
              <p className="text-xs text-muted-foreground">
                Сравнение выполняется на этом компьютере. Значения полей скрыты.
              </p>
            </div>
          )}
          {choice ? (
            <div role="alert" className="space-y-3 rounded-lg border border-border p-3">
              <p>{actions[choice].help}</p>
              <div className="flex flex-wrap gap-2">
                <Button ref={cancel} size="sm" variant="ghost" disabled={busy} onClick={() => choose(null)}>
                  Отмена
                </Button>
                <Button
                  size="sm"
                  variant={choice === "both" ? "primary" : "destructive"}
                  disabled={busy}
                  onClick={() => onChoose(choice, preview.token)}
                >
                  {busy ? "Применяем…" : choice === "both" ? "Сохранить обе базы" : "Подтвердить замену"}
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
