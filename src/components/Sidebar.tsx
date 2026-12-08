import { Cloud, Folder, Layers, Lock, LockOpen, Plus, Pencil, Trash2, X } from "lucide-react";

import { cn } from "../lib/cn";
import type { GroupDto, VaultInfo, VaultSnapshot, VaultSyncStatus } from "../lib/types";
import { Button } from "./ui/Button";

export type View = { kind: "all" } | { kind: "vault"; id: string } | { kind: "welcome" };

interface SidebarProps {
  vaults: VaultInfo[];
  snapshots: Record<string, VaultSnapshot>;
  /** Состояние облачной синхронизации по идентификатору базы. */
  sync: Record<string, VaultSyncStatus>;
  view: View;
  groupId: string | null;
  onSelectAll: () => void;
  onSelectVault: (id: string) => void;
  onSelectGroup: (id: string | null) => void;
  onRemoveVault: (id: string) => void;
  onCreateGroup: (parentId: string) => void;
  onRenameGroup: (groupId: string, name: string) => void;
  onDeleteGroup: (groupId: string, name: string) => void;
}

function syncTitle(status: VaultSyncStatus): string {
  if (status.lastError) return `Синхронизация: ${status.lastError}`;
  if (status.localChanged) return "Синхронизация: есть неотправленные изменения";
  return `Синхронизация: ревизия ${status.revision ?? "?"}`;
}

export function Sidebar({
  vaults,
  snapshots,
  sync,
  view,
  groupId,
  onSelectAll,
  onSelectVault,
  onSelectGroup,
  onRemoveVault,
  onCreateGroup,
  onRenameGroup,
  onDeleteGroup,
}: SidebarProps) {
  // В корне группы записи из корзины уже не учитываются.
  const totalEntries = Object.values(snapshots).reduce((sum, snapshot) => sum + snapshot.root.entryCount, 0);
  const activeSnapshot = view.kind === "vault" ? snapshots[view.id] : undefined;

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-border bg-sidebar text-sidebar-foreground">
      <div className="flex-1 overflow-y-auto px-2 py-3">
        <button
          type="button"
          onClick={onSelectAll}
          aria-current={view.kind === "all" ? "true" : undefined}
          className={cn(
            "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm transition-colors duration-100",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            view.kind === "all" ? "bg-accent font-medium text-accent-foreground" : "hover:bg-accent/60",
          )}
        >
          <Layers className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <span className="flex-1 truncate">Все базы</span>
          <span className="font-mono text-xs text-muted-foreground tabular-nums">{totalEntries}</span>
        </button>

        <div className="mt-4 mb-1 flex items-center justify-between px-2">
          <h2 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">Базы</h2>
        </div>

        <ul className="space-y-0.5">
          {vaults.map((vault) => {
            const selected = view.kind === "vault" && view.id === vault.id;
            return (
              <li key={vault.id} className="group relative">
                <button
                  type="button"
                  onClick={() => onSelectVault(vault.id)}
                  aria-current={selected ? "true" : undefined}
                  title={vault.path}
                  className={cn(
                    "flex w-full items-center gap-2 rounded-md px-2 py-1.5 pr-8 text-left text-sm transition-colors duration-100",
                    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    selected ? "bg-accent font-medium text-accent-foreground" : "hover:bg-accent/60",
                  )}
                >
                  {vault.locked ? (
                    <Lock className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                  ) : (
                    <LockOpen className="h-4 w-4 shrink-0 text-primary" aria-hidden="true" />
                  )}
                  <span className="flex-1 truncate">{vault.name}</span>
                  {sync[vault.id] ? (
                    <Cloud
                      className={cn(
                        "h-3.5 w-3.5 shrink-0",
                        sync[vault.id].lastError
                          ? "text-destructive"
                          : sync[vault.id].localChanged
                            ? "text-warning"
                            : "text-primary/70",
                      )}
                      aria-label={syncTitle(sync[vault.id])}
                    />
                  ) : null}
                  {vault.dirty ? (
                    <span
                      className="h-1.5 w-1.5 shrink-0 rounded-full bg-warning"
                      title="Есть несохранённые изменения"
                      aria-label="Есть несохранённые изменения"
                    />
                  ) : null}
                  {!vault.locked && vault.entryCount !== null ? (
                    <span className="font-mono text-xs text-muted-foreground tabular-nums">{vault.entryCount}</span>
                  ) : null}
                </button>
                <button
                  type="button"
                  onClick={() => onRemoveVault(vault.id)}
                  aria-label={`Убрать «${vault.name}» из списка`}
                  title="Убрать из списка"
                  className="absolute top-1/2 right-1 -translate-y-1/2 rounded-sm p-1 text-muted-foreground opacity-0 transition-opacity duration-100 pointer-events-none group-hover:pointer-events-auto group-hover:opacity-100 focus-visible:pointer-events-auto focus-visible:opacity-100 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <X className="h-3.5 w-3.5" aria-hidden="true" />
                </button>
              </li>
            );
          })}
        </ul>

        {activeSnapshot ? (
          <>
            <div className="mt-4 mb-1 flex items-center justify-between px-2">
              <h2 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">Группы</h2>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onCreateGroup(activeSnapshot.root.id)}
                aria-label="Новая группа"
                title="Новая группа"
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
  onDelete: (groupId: string, name: string) => void;
}

function GroupTree({ group, depth, selectedId, onSelect, onCreate, onRename, onDelete }: GroupTreeProps) {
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
            "flex w-full items-center gap-2 rounded-md py-1.5 pr-16 text-left text-sm transition-colors duration-100",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            selected ? "bg-accent font-medium text-accent-foreground" : "hover:bg-accent/60",
          )}
        >
          <Folder
            className={cn("h-4 w-4 shrink-0", group.isRecycleBin ? "text-muted-foreground" : "text-primary/80")}
            aria-hidden="true"
          />
          <span className="flex-1 truncate">{isRoot ? "Все записи" : group.name}</span>
          <span className="font-mono text-xs text-muted-foreground tabular-nums">{group.entryCount}</span>
        </button>
        <div className="absolute right-1 flex items-center gap-0.5 opacity-0 transition-opacity duration-100 pointer-events-none group-hover:pointer-events-auto group-hover:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100">
          <Button
            variant="ghost"
            size="icon"
            className="h-6 w-6"
            onClick={() => onCreate(group.id)}
            aria-label={`Новая подгруппа в «${group.name}»`}
            title="Новая подгруппа"
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
          </Button>
          {!isRoot ? (
            <>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onRename(group.id, group.name)}
                aria-label={`Переименовать «${group.name}»`}
                title="Переименовать"
              >
                <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => onDelete(group.id, group.name)}
                aria-label={`Удалить «${group.name}»`}
                title="Удалить"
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
        />
      ))}
    </div>
  );
}
