import { t } from "../i18n";
import { useEffect, useMemo, useState } from "react";

import { api } from "../lib/api";
import { cn } from "../lib/cn";
import { groupPathLabel } from "../lib/format";
import type { GroupDto, PasswordFinding, VaultSnapshot } from "../lib/types";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";

const ISSUES = [
  { key: "weak", get filter() { return t("Слабые"); }, get label() { return t("Слабый пароль"); } },
  { key: "reused", get filter() { return t("Повторяются"); }, get label() { return t("Повтор пароля"); } },
  { key: "stale", get filter() { return t("Давно не менялись"); }, get label() { return t("Пароль без изменений год или дольше"); } },
  { key: "expired", get filter() { return t("Просроченные"); }, get label() { return t("Срок истёк"); } },
  { key: "rotationOverdue", get filter() { return t("Ротация просрочена"); }, get label() { return t("Ротация просрочена"); } },
  { key: "rotationUpcoming", get filter() { return t("Скоро ротация"); }, get label() { return t("Ротация в ближайшие 30 дней"); } },
  { key: "sshKeyReused", get filter() { return t("Повторы SSH-ключей"); }, get label() { return t("Повтор SSH-ключа"); } },
  { key: "missingTotp", get filter() { return t("Без TOTP"); }, get label() { return t("Нет TOTP"); } },
] as const;

type ReportFilter = "all" | (typeof ISSUES)[number]["key"];

function activeGroupIds(group: GroupDto, ids = new Set<string>()): Set<string> {
  if (!group.isRecycleBin) {
    ids.add(group.id);
    for (const child of group.children) activeGroupIds(child, ids);
  }
  return ids;
}

interface PasswordReportProps {
  snapshots: Record<string, VaultSnapshot>;
  incomplete?: boolean;
  onClose: () => void;
  onSelect: (vaultId: string, entryId: string, accessId?: string) => void;
}

export function PasswordReport({ snapshots, incomplete, onClose, onSelect }: PasswordReportProps) {
  const [findings, setFindings] = useState<PasswordFinding[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [filter, setFilter] = useState<ReportFilter>("all");

  useEffect(() => {
    let active = true;
    setFindings(null);
    setFailed(false);
    void api.passwordReport().then(
      (result) => {
        if (active) setFindings(result);
      },
      () => {
        if (active) setFailed(true);
      },
    );
    return () => {
      active = false;
    };
  }, [snapshots, attempt]);

  // Отчёт содержит только идентификаторы и признаки проблем. Названия берём
  // из открытых снимков, которые также определяют, куда можно перейти.
  const rows = useMemo(() => {
    const entries = new Map(
      Object.entries(snapshots)
        .filter(([, snapshot]) => !snapshot.vault.locked)
        .map(([id, snapshot]) => {
          const groups = activeGroupIds(snapshot.root);
          const entries = snapshot.entries.filter((entry) => groups.has(entry.groupId));
          return [id, new Map(entries.map((entry) => [entry.id, entry]))] as const;
        }),
    );
    return (findings ?? []).flatMap((finding) => {
      if (!ISSUES.some(({ key }) => finding[key])) return [];
      const entry = entries.get(finding.vaultId)?.get(finding.entryId);
      if (!entry || (finding.accessId !== null && entry.kind !== "server")) return [];
      return [{ finding, entry, vaultName: snapshots[finding.vaultId].vault.name }];
    });
  }, [findings, snapshots]);
  const partial = incomplete || (findings && rows.length < findings.length);
  const visible = filter === "all" ? rows : rows.filter(({ finding }) => finding[filter]);

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("Отчёт о паролях")}
      size="lg"
      footer={
        <Button variant="primary" onClick={onClose}>
          {t("Готово")}
        </Button>
      }
    >
      <div className="space-y-4">
        <p className="text-sm leading-relaxed text-muted-foreground">
          {t("Проверка выполняется локально в открытых базах. Для проверки TOTP добавьте записи тег 2fa-required.")}
        </p>
        {!failed && findings && partial && (
          <p role="alert" className="text-sm text-warning">
            {t("Отчёт неполный. Не все открытые записи доступны. Обновите список баз и повторите проверку.")}
          </p>
        )}
        {failed ? (
          <div className="space-y-2">
            <p role="alert" className="text-sm text-destructive">
              {t("Не удалось проверить пароли.")}
            </p>
            <Button size="sm" onClick={() => setAttempt((value) => value + 1)}>
              {t("Повторить проверку")}
            </Button>
          </div>
        ) : !findings ? (
          <p role="status" className="py-4 text-center text-sm text-muted-foreground">
            {t("Проверяем пароли…")}
          </p>
        ) : rows.length === 0 ? (
          partial ? null : (
            <p role="status" className="py-4 text-center text-sm text-muted-foreground">
              {Object.values(snapshots).some((snapshot) => !snapshot.vault.locked)
                ? t("Проблем не обнаружено.")
                : t("Нет открытых баз для проверки.")}
            </p>
          )
        ) : (
          <>
            <div className="flex flex-wrap gap-1.5" role="group" aria-label={t("Фильтр проблем")}>
              <Button
                size="sm"
                variant={filter === "all" ? "primary" : "secondary"}
                aria-pressed={filter === "all"}
                onClick={() => setFilter("all")}
              >
                {t("Все (")}{rows.length})
              </Button>
              {ISSUES.map(({ key, filter: label }) => (
                <Button
                  key={key}
                  size="sm"
                  variant={filter === key ? "primary" : "secondary"}
                  aria-pressed={filter === key}
                  onClick={() => setFilter(key)}
                >
                  {label} ({rows.filter(({ finding }) => finding[key]).length})
                </Button>
              ))}
            </div>
            {visible.length === 0 ? (
              <p role="status" className="py-4 text-center text-sm text-muted-foreground">
                {t("Нет проблем этого типа.")}
              </p>
            ) : (
              <ul className="divide-y divide-border rounded-md border border-border">
                {visible.map(({ finding, entry, vaultName }) => {
                  const title = entry.title || t("Без названия");
                  const access = finding.accessId === null ? "" : t("Пользователь №{0}", finding.accessId);
                  return (
                    <li
                      key={JSON.stringify([finding.vaultId, finding.entryId, finding.accessId])}
                      className="flex items-center gap-3 p-3"
                    >
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="break-words text-sm font-medium">{title}</div>
                        <div className="break-words text-xs text-muted-foreground">
                          {groupPathLabel(entry.groupPath, vaultName)}
                          {access ? ` · ${access}` : ""}
                        </div>
                        <div className="flex flex-wrap gap-1">
                          {ISSUES.filter(({ key }) => finding[key]).map(({ key, label }) => (
                            <span
                              key={key}
                              className={cn(
                                "rounded-sm px-1.5 py-0.5 text-xs",
                                key === "expired" || key === "rotationUpcoming" || key === "stale"
                                  ? "bg-warning/10 text-warning"
                                  : "bg-destructive/10 text-destructive",
                              )}
                            >
                              {label}
                            </span>
                          ))}
                        </div>
                      </div>
                      <Button
                        size="sm"
                        aria-label={t("Открыть {0}{1}", title, access ? ` · ${access}` : "")}
                        onClick={() => onSelect(finding.vaultId, finding.entryId, finding.accessId ?? undefined)}
                      >
                        {t("Открыть")}
                      </Button>
                    </li>
                  );
                })}
              </ul>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}
