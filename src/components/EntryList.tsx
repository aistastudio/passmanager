import { protocolLabel } from "../lib/device";
import { t } from "../i18n";
import { EntrySymbol } from "./EntrySymbol";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import {
  AlertTriangle,
  Ellipsis,
  Inbox,
  ListChecks,
  Paperclip,
  Plus,
  ShieldCheck,
  Star,
} from "lucide-react";

import { cn } from "../lib/cn";
import { bulkText, type BulkControls } from "../lib/bulk";
import { groupPathLabel, pluralize } from "../lib/format";
import type { QuickField, SearchHit } from "../lib/types";
import { Button } from "./ui/Button";
import { Skeleton } from "./ui/Skeleton";
import { BulkEntryDialog } from "./BulkEntryDialog";

export type ListItem = SearchHit;

type Selection = { vaultId: string; entryId: string; accessId?: string };

interface EntryListProps {
  title: string;
  items: ListItem[];
  selected: Selection | null;
  onSelect: (item: ListItem) => void;
  loading: boolean;
  showVault: boolean;
  isSearch?: boolean;
  canCreate: boolean;
  onCreate: () => void;
  emptyTitle: string;
  emptyDescription: string;
  onQuickCopy?: (item: ListItem, field: QuickField) => void;
  quickCopyDisabled?: boolean;
  bulk?: BulkControls;
}

interface BulkSelection {
  scope: string;
  checked: Set<string>;
  dialog: string[] | null;
}

function isSelectedItem(item: ListItem, selected: Selection | null) {
  return (
    selected?.vaultId === item.vaultId &&
    selected.entryId === item.entry.id &&
    (!item.access || selected.accessId === item.access.id)
  );
}

const quickCopyLabels: Record<QuickField, string> = {
  get username() { return t("Копировать логин"); },
  get password() { return t("Копировать пароль"); },
  get totp() { return t("Копировать TOTP"); },
};

function quickCopyFields(item: ListItem): QuickField[] {
  const { entry, access } = item;
  if (entry.kind === "server" && !access) return [];

  const fields: QuickField[] = [];
  const source = access ?? entry;
  if (source.username) fields.push("username");
  if (source.hasPassword !== false) fields.push("password");
  if (source.hasTotp) fields.push("totp");
  return fields;
}

function QuickCopyMenu({
  item,
  fields,
  disabled,
  onCopy,
}: {
  item: ListItem;
  fields: QuickField[];
  disabled: boolean;
  onCopy: (item: ListItem, field: QuickField) => void;
}) {
  const [position, setPosition] = useState<{ top: number; right: number; above: boolean } | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const labelId = useId();
  const sourceId = useId();
  const menuId = useId();
  const { entry, access } = item;
  const entryTitle = entry.title || t("Без названия");
  const accessLabel =
    access &&
    [
      access.username || t("без логина"),
      [protocolLabel(access.protocol), access.port].filter(Boolean).join(" "),
      access.address ?? entry.url,
      access.role,
      access.environment,
    ]
      .filter(Boolean)
      .join(" · ");
  const source = [entryTitle, accessLabel, item.vaultName].filter(Boolean).join(" · ");
  const open = position !== null && !disabled;

  const close = () => {
    setPosition(null);
    triggerRef.current?.focus({ preventScroll: true });
  };

  useEffect(() => {
    if (disabled) setPosition(null);
  }, [disabled]);

  useEffect(() => {
    if (!open) return;
    menuRef.current?.querySelector<HTMLButtonElement>("[role=menuitem]")?.focus({ preventScroll: true });

    const dismissOutside = (event: Event) => {
      if (event.target instanceof Node && !rootRef.current?.contains(event.target)) setPosition(null);
    };
    const dismissOnScroll = (event: Event) => {
      if (event.target instanceof Node && !menuRef.current?.contains(event.target)) setPosition(null);
    };
    const dismiss = () => setPosition(null);
    document.addEventListener("pointerdown", dismissOutside);
    document.addEventListener("focusin", dismissOutside);
    document.addEventListener("scroll", dismissOnScroll, true);
    window.addEventListener("resize", dismiss);
    return () => {
      document.removeEventListener("pointerdown", dismissOutside);
      document.removeEventListener("focusin", dismissOutside);
      document.removeEventListener("scroll", dismissOnScroll, true);
      window.removeEventListener("resize", dismiss);
    };
  }, [open]);

  const showMenu = () => {
    const rect = triggerRef.current?.getBoundingClientRect();
    if (!rect || disabled) return;
    const above = rect.bottom > window.innerHeight / 2;
    setPosition({
      above,
      top: above ? rect.top - 4 : rect.bottom + 4,
      right: Math.max(8, window.innerWidth - rect.right),
    });
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    if (event.key === "Tab" && open) {
      close();
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    event.stopPropagation();
    if (!open) {
      showMenu();
      return;
    }
    const options = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? []);
    const current = options.findIndex((option) => option === document.activeElement);
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? options.length - 1
          : event.key === "ArrowUp"
            ? (current + options.length - 1) % options.length
            : (current + 1) % options.length;
    options[next]?.focus({ preventScroll: true });
  };

  return (
    <div ref={rootRef} className="absolute top-1 right-1" onKeyDown={onKeyDown}>
      <span id={sourceId} className="sr-only">
        {source}
      </span>
      <Button
        ref={triggerRef}
        variant="ghost"
        size="icon"
        aria-label={t("Быстрое копирование")}
        aria-describedby={sourceId}
        title={t("Быстрое копирование · {0}", source)}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        disabled={disabled}
        onClick={() => (open ? close() : showMenu())}
      >
        <Ellipsis className="h-4 w-4" aria-hidden="true" />
      </Button>
      {open && (
        <div
          id={menuId}
          ref={menuRef}
          role="menu"
          aria-labelledby={labelId}
          className={cn(
            "fixed z-30 w-56 max-w-[calc(100vw-1rem)] rounded-md border border-border bg-popover p-1 shadow-lg",
            position.above && "-translate-y-full",
          )}
          style={{ top: position.top, right: position.right }}
        >
          <div id={labelId} className="border-b border-border px-2 py-1.5 text-xs text-muted-foreground" title={source}>
            <p className="truncate font-medium text-foreground">{entryTitle}</p>
            {accessLabel && <p className="truncate">{accessLabel}</p>}
            <p className="truncate">{item.vaultName}</p>
          </div>
          {fields.map((field) => (
            <button
              key={field}
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="block w-full rounded-sm px-2 py-1.5 text-left text-xs hover:bg-accent focus-visible:bg-accent focus-visible:outline-none"
              onClick={() => {
                close();
                onCopy(item, field);
              }}
            >
              {quickCopyLabels[field]}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function EntryList({
  title,
  items,
  selected,
  onSelect,
  loading,
  showVault,
  isSearch,
  canCreate,
  onCreate,
  emptyTitle,
  emptyDescription,
  onQuickCopy,
  quickCopyDisabled = false,
  bulk,
}: EntryListProps) {
  const listRef = useRef<HTMLUListElement>(null);
  const [bulkState, setBulkState] = useState<BulkSelection | null>(null);
  const scope = bulk && !bulk.source.vault.locked
    ? JSON.stringify([bulk.scope, bulk.source.vault.id, bulk.source.vault.path, bulk.source.editorSession])
    : null;
  const currentBulk = scope !== null && bulkState?.scope === scope ? bulkState : null;
  const eligible = new Set(
    bulk ? items.filter((item) => item.vaultId === bulk.source.vault.id && !item.access).map((item) => item.entry.id) : [],
  );
  const checked = currentBulk ? [...currentBulk.checked].filter((id) => eligible.has(id)) : [];
  const { onActiveChange } = bulk ?? {};
  const bulkActive = currentBulk !== null;

  useEffect(() => {
    setBulkState((previous) => previous?.scope === scope ? previous : null);
  }, [scope]);

  useEffect(() => {
    if (!bulkActive) return;
    onActiveChange?.(true);
    return () => onActiveChange?.(false);
  }, [bulkActive, onActiveChange, scope]);

  function toggleChecked(id: string) {
    if (bulk?.disabled || loading || !eligible.has(id)) return;
    setBulkState((previous) => {
      if (!previous || previous.scope !== scope || previous.dialog) return previous;
      const next = new Set(previous.checked);
      if (!next.delete(id)) next.add(id);
      return { ...previous, checked: next };
    });
  }

  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    if (items.length === 0 || currentBulk) return;
    if (
      event.target !== event.currentTarget &&
      (!(event.target instanceof HTMLButtonElement) || !event.target.hasAttribute("data-entry-select"))
    )
      return;

    const current = selected ? items.findIndex((item) => isSelectedItem(item, selected)) : -1;

    let next = current;
    if (event.key === "ArrowDown") next = Math.min(items.length - 1, current + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, current - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    else return;

    event.preventDefault();
    onSelect(items[next]);
    listRef.current?.querySelectorAll<HTMLButtonElement>("button[data-entry-select]")[next]?.focus();
  };

  return (
    <section
      className="flex w-[clamp(282px,26vw,370px)] shrink-0 flex-col border-r border-border bg-card"
      aria-label={title}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !currentBulk || currentBulk.dialog) return;
        event.preventDefault();
        event.stopPropagation();
        setBulkState(null);
      }}
    >
      <div className="flex h-16 shrink-0 items-center justify-between gap-2 px-4">
        <div className="min-w-0">
          <h1 className="truncate text-base font-semibold tracking-tight">{title}</h1>
          <p className="text-[11px] text-muted-foreground">
            {currentBulk
              ? bulkText("Выбрано — {0}", checked.length)
              : loading
              ? "\u00A0"
              : isSearch && items.length >= 300
                ? t("300 результатов · лимит поиска")
                : `${items.length} ${pluralize(items.length, [t("запись"), t("записи"), t("записей")])}`}
          </p>
        </div>
        <div className="flex shrink-0 gap-1">
          {currentBulk ? (
            <>
              <Button variant="ghost" size="sm" onClick={() => setBulkState(null)}>{t("Отмена")}</Button>
              <Button
                size="sm"
                variant="primary"
                disabled={!checked.length || bulk?.disabled || loading}
                onClick={() => setBulkState({ ...currentBulk, dialog: checked })}
              >
                {bulkText("Действия…")}
              </Button>
            </>
          ) : (
            <>
              {scope && eligible.size > 0 && (
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={bulkText("Выбрать несколько")}
                  title={bulkText("Выбрать несколько")}
                  disabled={bulk?.disabled || loading}
                  onClick={() => setBulkState({ scope, checked: new Set(), dialog: null })}
                >
                  <ListChecks className="size-4" aria-hidden />
                </Button>
              )}
              {canCreate && (
                <Button
                  variant="primary"
                  size="sm"
                  onClick={onCreate}
                  title={/Mac/.test(navigator.platform) ? t("Новая запись (⌘N)") : t("Новая запись (Ctrl+N)")}
                >
                  <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("Новая")}
                </Button>
              )}
            </>
          )}
        </div>
      </div>

      {loading ? (
        <div className="space-y-2 p-3">
          {Array.from({ length: 6 }, (_, index) => (
            <div key={index} className="space-y-1.5 rounded-md p-2">
              <Skeleton className="h-4 w-2/3" />
              <Skeleton className="h-3 w-1/2" />
            </div>
          ))}
        </div>
      ) : items.length === 0 ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 px-6 text-center">
          <Inbox className="h-9 w-9 text-muted-foreground" aria-hidden="true" />
          <div className="space-y-1">
            <p className="text-sm font-medium">{emptyTitle}</p>
            <p className="text-xs leading-relaxed text-muted-foreground">{emptyDescription}</p>
          </div>
          {canCreate && !currentBulk ? (
            <Button variant="secondary" size="sm" onClick={onCreate}>
              {t("Создать запись")}
            </Button>
          ) : null}
        </div>
      ) : (
        <ul ref={listRef} onKeyDown={onKeyDown} className="flex-1 space-y-0.5 overflow-y-auto px-2 pb-2">
          {items.map((item) => {
            const { entry, access } = item;
            const locationLabel = showVault ? item.vaultName : entry.groupPath[entry.groupPath.length - 1];
            const isSelected = currentBulk ? currentBulk.checked.has(entry.id) : isSelectedItem(item, selected);
            const canCheck = currentBulk !== null && eligible.has(entry.id) && item.vaultId === bulk?.source.vault.id && !access;
            const copyFields = !currentBulk && isSearch && onQuickCopy ? quickCopyFields(item) : [];
            return (
              <li key={`${item.vaultId}:${entry.id}:${access?.id ?? ""}`} className={cn("relative", currentBulk && "flex items-center")}>
                {canCheck && (
                  <input
                    type="checkbox"
                    className="mx-2 size-4 shrink-0 accent-primary"
                    aria-label={bulkText("Выбрать запись «{0}»", entry.title || t("Без названия"))}
                    checked={isSelected}
                    disabled={bulk?.disabled}
                    onChange={() => toggleChecked(entry.id)}
                  />
                )}
                <button
                  type="button"
                  data-entry-select
                  tabIndex={currentBulk ? -1 : undefined}
                  onClick={() => currentBulk ? canCheck && toggleChecked(entry.id) : onSelect(item)}
                  aria-current={isSelected && !currentBulk ? "true" : undefined}
                  className={cn(
                    "relative w-full min-w-0 rounded-[4px] py-2.5 pl-[54px] text-left transition-colors duration-100",
                    copyFields.length ? "pr-10" : "pr-2.5",
                    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    isSelected ? "bg-accent text-accent-foreground" : "hover:bg-accent/60",
                  )}
                >
                  <EntrySymbol kind={entry.kind} title={entry.title} />
                  <div className="flex items-center gap-1.5">
                    <span className="flex-1 truncate text-sm font-semibold" title={entry.title}>
                      {entry.title || t("Без названия")}
                    </span>
                    {entry.favorite === true ? (
                      <Star
                        className="h-3.5 w-3.5 shrink-0 fill-current text-warning"
                        role="img"
                        aria-label={t("В избранном")}
                      />
                    ) : null}
                    {entry.expired ? (
                      <AlertTriangle
                        className="h-3.5 w-3.5 shrink-0 text-warning"
                        role="img"
                        aria-label={t("Срок действия истёк")}
                      />
                    ) : null}
                    {(access ? access.hasTotp : entry.hasTotp) ? (
                      <ShieldCheck
                        className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                        role="img"
                        aria-label={t("Есть TOTP")}
                      />
                    ) : null}
                    {entry.attachmentCount > 0 ? (
                      <Paperclip
                        className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                        role="img"
                        aria-label={t("Есть вложения")}
                      />
                    ) : null}
                  </div>
                  {access ? (
                    <>
                      <div className="mt-0.5 flex items-center gap-1.5 text-xs">
                        <span
                          className="min-w-0 flex-1 truncate font-medium"
                          title={[access.username, access.role, access.environment].filter(Boolean).join(" · ")}
                        >
                          {access.username || t("без логина")}
                        </span>
                        <span
                          className="max-w-1/2 shrink-0 truncate rounded-sm bg-background/80 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground"
                          title={`${protocolLabel(access.protocol)} ${access.port}`}
                        >
                          {protocolLabel(access.protocol)}
                          {access.port && ` · ${access.port}`}
                        </span>
                      </div>
                      <div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
                        <span className="max-w-3/5 truncate font-mono" title={access.address ?? entry.url}>
                          {(access.address ?? entry.url) || t("адрес скрыт")}
                        </span>
                        <span aria-hidden="true">·</span>
                        <span className="flex-1 truncate" title={item.vaultName}>
                          {item.vaultName}
                        </span>
                      </div>
                    </>
                  ) : (
                    <div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
                      {entry.kind === "server" ? (
                        <span className="max-w-3/5 truncate font-mono" title={entry.url}>
                          {entry.url || t("без адреса")}
                        </span>
                      ) : (
                        <span className="min-w-0 truncate" title={entry.username}>
                          {entry.username || t("без логина")}
                        </span>
                      )}
                      {entry.kind === "server" && (
                        <span className="shrink-0">
                          {entry.accessCount ?? 1}{" "}
                          {pluralize(entry.accessCount ?? 1, [t("доступ"), t("доступа"), t("доступов")])}
                        </span>
                      )}
                      {locationLabel && (
                        <>
                          <span aria-hidden="true">·</span>
                          <span className="max-w-2/5 truncate" title={groupPathLabel(entry.groupPath, item.vaultName)}>
                            {locationLabel}
                          </span>
                        </>
                      )}
                    </div>
                  )}
                </button>
                {onQuickCopy && copyFields.length > 0 && (
                  <QuickCopyMenu item={item} fields={copyFields} disabled={quickCopyDisabled} onCopy={onQuickCopy} />
                )}
              </li>
            );
          })}
        </ul>
      )}
      {bulk && currentBulk?.dialog && (
        <BulkEntryDialog
          bulk={bulk}
          entryIds={currentBulk.dialog}
          valid={currentBulk.dialog.every((id) => eligible.has(id))}
          onClose={() => setBulkState((previous) =>
            previous?.dialog === currentBulk.dialog ? { ...previous, dialog: null } : previous)}
          onDone={() => setBulkState((previous) => previous?.dialog === currentBulk.dialog ? null : previous)}
        />
      )}
    </section>
  );
}
