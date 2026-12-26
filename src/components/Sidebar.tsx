import { backendMessage } from "../../i18n/messages";
import { locale } from "../../i18n/language";
import { t } from "../i18n";
import {
  Star,
  Clock3,
  ShieldCheck,
  Cloud,
  Undo2,
  Folder,
  Layers,
  Lock,
  LockOpen,
  Plus,
  Pencil,
  Trash2,
  Ellipsis,
} from "lucide-react";

import { cn } from "../lib/cn";
import type { GroupDto, VaultInfo, VaultSnapshot, VaultSyncStatus } from "../lib/types";
import { Button } from "./ui/Button";

export type View =
  | { kind: "all" }
  | { kind: "vault"; id: string }
  | { kind: "welcome" }
  | { kind: "favorites" | "recent" };

interface SidebarProps {
  vaults: VaultInfo[];
  snapshots: Record<string, VaultSnapshot>;
  /** Состояние облачной синхронизации по идентификатору базы. */
  sync: Record<string, VaultSyncStatus>;
  view: View;
  groupId: string | null;
  onSelectAll: () => void;
  onQuickView: (kind: "favorites" | "recent") => void;
  onReport: () => void;
  reportDisabled: boolean;
  onSelectVault: (id: string) => void;
  onSelectGroup: (id: string | null) => void;
  onVaultActions: (id: string) => void;
  onCreateGroup: (parentId: string) => void;
  onRenameGroup: (groupId: string, name: string) => void;
  onRestoreGroup: (group: GroupDto) => void;
  onDeleteGroup: (groupId: string, name: string) => void;
}

function syncTitle(status: VaultSyncStatus): string {
  if (status.conflictCopy) return t("Конфликт версий");
  if (status.lastError) return t("Ошибка синхронизации");
  if (status.lastCheckError) return t("Проверка не удалась");
  if (status.localChanged) return t("Есть неотправленные изменения");
  if (status.remoteRevision != null && status.revision != null && status.remoteRevision > status.revision)
    return t("В облаке новая версия");
  const checked = status.lastCheckedAt
    ? new Date(status.lastCheckedAt).toLocaleString(locale(), {
        day: "numeric",
        month: "short",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "";
  return [status.revision ? t("Версия ") + status.revision : t("В облаке"), checked && t("Проверено ") + checked]
    .filter(Boolean)
    .join(" · ");
}

export function Sidebar({
  vaults,
  snapshots,
  sync,
  view,
  groupId,
  onSelectAll,
  onQuickView,
  onReport,
  reportDisabled,
  onSelectVault,
  onSelectGroup,
  onVaultActions,
  onCreateGroup,
  onRenameGroup,
  onDeleteGroup,
  onRestoreGroup,
}: SidebarProps) {
  // В корне группы записи из корзины уже не учитываются.
  const totalEntries = Object.values(snapshots).reduce((sum, snapshot) => sum + snapshot.root.entryCount, 0);
  const activeSnapshot = view.kind === "vault" ? snapshots[view.id] : undefined;

  return (
    <aside className="vault-nav flex w-[clamp(218px,19vw,268px)] shrink-0 flex-col bg-sidebar text-sidebar-foreground">
      <div className="flex-1 overflow-y-auto px-3 py-4">
        <button
          type="button"
          onClick={onSelectAll}
          aria-current={view.kind === "all" ? "true" : undefined}
          className={cn(
            "flex w-full items-center gap-2.5 rounded-[4px] px-2.5 py-2 text-left text-[13px] transition-colors duration-100",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            view.kind === "all" ? "bg-accent font-semibold text-accent-foreground" : "hover:bg-accent/60",
          )}
        >
          <Layers className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <span className="flex-1 truncate">{t("Все базы")}</span>
          <span className="font-mono text-xs text-muted-foreground tabular-nums">{totalEntries}</span>
        </button>

        {(
          [
            ["favorites", t("Избранное"), Star],
            ["recent", t("Недавние"), Clock3],
            ["report", t("Проверка паролей"), ShieldCheck],
          ] as const
        ).map(([kind, label, Icon]) => (
          <button
            type="button"
            key={kind}
            aria-current={view.kind === kind ? "true" : undefined}
            disabled={kind === "report" && reportDisabled}
            onClick={() => (kind === "report" ? onReport() : onQuickView(kind))}
            className={cn(
              "flex w-full items-center gap-2.5 rounded-[4px] px-2.5 py-2 text-left text-[13px] transition-colors focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50",
              view.kind === kind ? "bg-accent font-semibold text-accent-foreground" : "hover:bg-accent/60",
            )}
          >
            <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            {label}
          </button>
        ))}
        <div className="mt-5 mb-2 flex items-center justify-between px-2">
          <h2 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">{t("Базы")}</h2>
        </div>

        <ul className="space-y-0.5">
          {vaults.map((vault) => {
            const selected = view.kind === "vault" && view.id === vault.id;
            const status = sync[vault.id];
            return (
              <li key={vault.id} className="group relative">
                <button
                  type="button"
                  onClick={() => onSelectVault(vault.id)}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    onVaultActions(vault.id);
                  }}
                  aria-current={selected ? "true" : undefined}
                  title={[vault.path, status && syncTitle(status), status?.lastError && backendMessage(status.lastError), status?.lastCheckError && backendMessage(status.lastCheckError)]
                    .filter(Boolean)
                    .join("\n")}
                  className={cn(
                    "flex w-full items-center gap-2.5 rounded-[4px] px-2.5 py-2 pr-8 text-left text-[13px] transition-colors duration-100",
                    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    selected ? "bg-accent font-semibold text-accent-foreground" : "hover:bg-accent/60",
                  )}
                >
                  {vault.locked ? (
                    <Lock className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                  ) : (
                    <LockOpen className="h-4 w-4 shrink-0 text-primary" aria-hidden="true" />
                  )}
                  <span className="min-w-0 flex-1">
                    <span className="block truncate">{vault.name}</span>
                    {status && (
                      <span className="block text-xs font-normal text-muted-foreground">{syncTitle(status)}</span>
                    )}
                  </span>
                  {sync[vault.id] ? (
                    <Cloud
                      className={cn(
                        "h-3.5 w-3.5 shrink-0",
                        status.lastError || status.lastCheckError || status.conflictCopy
                          ? "text-destructive"
                          : sync[vault.id].localChanged
                            ? "text-warning"
                            : "text-primary/70",
                      )}
                      aria-hidden="true"
                    />
                  ) : null}
                  {vault.dirty ? (
                    <span
                      className="h-1.5 w-1.5 shrink-0 rounded-full bg-warning"
                      title={t("Есть несохранённые изменения")}
                      aria-label={t("Есть несохранённые изменения")}
                    />
                  ) : null}
                  {!vault.locked && vault.entryCount !== null ? (
                    <span className="font-mono text-xs text-muted-foreground tabular-nums">{vault.entryCount}</span>
                  ) : null}
                </button>
                <button
                  type="button"
                  onClick={() => onVaultActions(vault.id)}
                  aria-label={t("Действия с базой «{0}»", vault.name)}
                  title={t("Свойства и действия")} aria-haspopup="dialog"
                  className="absolute top-1/2 right-1 -translate-y-1/2 rounded-sm p-1 text-muted-foreground opacity-75 transition-opacity duration-100 group-hover:opacity-100 focus-visible:opacity-100 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <Ellipsis className="size-4" aria-hidden="true" />
                </button>
              </li>
            );
          })}
        </ul>

        {activeSnapshot ? (
          <>
            <div className="mt-5 mb-2 flex items-center justify-between px-2">
              <h2 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">{t("Группы")}</h2>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onCreateGroup(activeSnapshot.root.id)}
                aria-label={t("Новая группа")}
                title={t("Новая группа")}
              >
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </div>
            <GroupTree
              group={activeSnapshot.root}
              depth={0}
              selectedId={groupId}
              onSelect={onSelectGroup}
              onCreate={onCreateGroup}
              onRename={onRenameGroup}
              onDelete={onDeleteGroup}
              onRestore={onRestoreGroup}
            />
          </>
        ) : null}
      </div>
    </aside>
  );
}

interface GroupTreeProps {
  group: GroupDto;
  depth: number;
  selectedId: string | null;
  onSelect: (id: string | null) => void;
  onCreate: (parentId: string) => void;
  onRename: (groupId: string, name: string) => void;
  onRestore: (group: GroupDto) => void;
  inBin?: boolean;
  onDelete: (groupId: string, name: string) => void;
}

function GroupTree({
  group,
  depth,
  selectedId,
  onSelect,
  onCreate,
  onRename,
  onDelete,
  onRestore,
  inBin = false,
}: GroupTreeProps) {
  const trashed = inBin || group.isRecycleBin;
  const isRoot = depth === 0;
  const selected = isRoot ? selectedId === null : selectedId === group.id;

  return (
    <div>
      <div className="group relative flex items-center">
        <button
          type="button"
          onClick={() => onSelect(isRoot ? null : group.id)}
          aria-current={selected ? "true" : undefined}
          style={{ paddingLeft: `${depth * 12 + 8}px` }}
          className={cn(
            "flex w-full items-center gap-2 rounded-[4px] py-1.5 pr-16 text-left text-[13px] transition-colors duration-100",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            selected ? "bg-accent font-semibold text-accent-foreground" : "hover:bg-accent/60",
          )}
        >
          <Folder
            className={cn("h-4 w-4 shrink-0", group.isRecycleBin ? "text-muted-foreground" : "text-primary/80")}
            aria-hidden="true"
          />
          <span className="flex-1 truncate">{isRoot ? t("Все записи") : group.isRecycleBin ? t("Корзина") : group.name}</span>
          <span className="font-mono text-xs text-muted-foreground tabular-nums">{group.entryCount}</span>
        </button>
        <div className="absolute right-1 flex items-center gap-0.5 opacity-0 transition-opacity duration-100 pointer-events-none group-hover:pointer-events-auto group-hover:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100">
          {inBin && (
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => onRestore(group)}
              aria-label={t("Восстановить группу «{0}»", group.name)}
              title={t("Восстановить группу")}
            >
              <Undo2 className="h-3.5 w-3.5" aria-hidden="true" />
            </Button>
          )}
          {!trashed && (
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => onCreate(group.id)}
              aria-label={t("Новая подгруппа в «{0}»", group.name)}
              title={t("Новая подгруппа")}
            >
              <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            </Button>
          )}
          {!isRoot && !group.isRecycleBin ? (
            <>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onRename(group.id, group.name)}
                aria-label={t("Переименовать «{0}»", group.name)}
                title={t("Переименовать")}
              >
                <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onDelete(group.id, group.name)}
                aria-label={t("Удалить «{0}»", group.name)}
                title={t("Удалить")}
              >
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </>
          ) : null}
        </div>
      </div>
      {group.children.map((child) => (
        <GroupTree
          key={child.id}
          group={child}
          depth={depth + 1}
          selectedId={selectedId}
          onSelect={onSelect}
          onCreate={onCreate}
          onRename={onRename}
          onDelete={onDelete}
          inBin={trashed}
          onRestore={onRestore}
        />
      ))}
    </div>
  );
}
