import { useRef, type KeyboardEvent } from "react";
import {
  AlertTriangle,
  CreditCard,
  FileText,
  Inbox,
  KeyRound,
  MapPin,
  Paperclip,
  Server,
  Plus,
  ShieldCheck,
  Wallet,
} from "lucide-react";

import { cn } from "../lib/cn";
import { groupPathLabel, pluralize } from "../lib/format";
import type { SearchHit } from "../lib/types";
import { Button } from "./ui/Button";
import { Skeleton } from "./ui/Skeleton";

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
}

/** Иконка типа записи. */
const kindIcon: Record<string, typeof KeyRound> = {
  login: KeyRound,
  server: Server,
  card: CreditCard,
  address: MapPin,
  crypto: Wallet,
  note: FileText,
};

const kindLabel: Record<string, string> = {
  login: "Логин",
  server: "Сервер или сетевое устройство",
  card: "Банковская карта",
  address: "Адрес",
  crypto: "Криптокошелёк",
  note: "Заметка",
};

function isSelectedItem(item: ListItem, selected: Selection | null) {
  return (
    selected?.vaultId === item.vaultId &&
    selected.entryId === item.entry.id &&
    (!item.access || selected.accessId === item.access.id)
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
}: EntryListProps) {
  const listRef = useRef<HTMLUListElement>(null);

  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    if (items.length === 0) return;

    const current = selected ? items.findIndex((item) => isSelectedItem(item, selected)) : -1;

    let next = current;
    if (event.key === "ArrowDown") next = Math.min(items.length - 1, current + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, current - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    else return;

    event.preventDefault();
    onSelect(items[next]);
    listRef.current?.querySelectorAll("button")[next]?.focus();
  };

  return (
    <section className="flex w-80 shrink-0 flex-col border-r border-border bg-background" aria-label={title}>
      <div className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-border px-3">
        <div className="min-w-0">
          <h1 className="truncate text-sm font-semibold">{title}</h1>
          <p className="text-[11px] text-muted-foreground">
            {loading
              ? "\u00A0"
              : isSearch && items.length >= 300
                ? "300 результатов · лимит поиска"
                : `${items.length} ${pluralize(items.length, ["запись", "записи", "записей"])}`}
          </p>
        </div>
        {canCreate ? (
          <Button
            variant="primary"
            size="sm"
            onClick={onCreate}
            title={/Mac/.test(navigator.platform) ? "Новая запись (⌘N)" : "Новая запись (Ctrl+N)"}
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            Новая
          </Button>
        ) : null}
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
          {canCreate ? (
            <Button variant="secondary" size="sm" onClick={onCreate}>
              Создать запись
            </Button>
          ) : null}
        </div>
      ) : (
        <ul ref={listRef} onKeyDown={onKeyDown} className="flex-1 overflow-y-auto p-1.5">
          {items.map((item) => {
            const { entry, access } = item;
            const isSelected = isSelectedItem(item, selected);
            const KindIcon = kindIcon[entry.kind ?? "login"] ?? KeyRound;
            return (
              <li key={`${item.vaultId}:${entry.id}:${access?.id ?? ""}`}>
                <button
                  type="button"
                  onClick={() => onSelect(item)}
                  aria-current={isSelected ? "true" : undefined}
                  className={cn(
                    "w-full rounded-md px-2.5 py-2 text-left transition-colors duration-100",
                    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    isSelected ? "bg-accent text-accent-foreground" : "hover:bg-accent/60",
                  )}
                >
                  <div className="flex items-center gap-1.5">
                    <KindIcon
                      className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                      role="img"
                      aria-label={kindLabel[entry.kind ?? "login"] ?? "Запись"}
                    />
                    <span className="flex-1 truncate text-sm font-medium">{entry.title || "Без названия"}</span>
                    {entry.expired ? (
                      <AlertTriangle
                        className="h-3.5 w-3.5 shrink-0 text-warning"
                        role="img"
                        aria-label="Срок действия истёк"
                      />
                    ) : null}
                    {entry.hasTotp ? (
                      <ShieldCheck
                        className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                        role="img"
                        aria-label="Есть TOTP"
                      />
                    ) : null}
                    {entry.attachmentCount > 0 ? (
                      <Paperclip
                        className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                        role="img"
                        aria-label="Есть вложения"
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
                          {access.username || "без логина"}
                        </span>
                        <span
                          className="max-w-1/2 shrink-0 truncate rounded-sm bg-background/80 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground"
                          title={`${access.protocol} ${access.port}`}
                        >
                          {access.protocol}
                          {access.port && ` · ${access.port}`}
                        </span>
                      </div>
                      <div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
                        <span className="max-w-3/5 truncate font-mono" title={access.address ?? entry.url}>
                          {(access.address ?? entry.url) || "адрес скрыт"}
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
                          {entry.url || "без адреса"}
                        </span>
                      ) : (
                        <span className="max-w-1/2 truncate">{entry.username || "без логина"}</span>
                      )}
                      {entry.kind === "server" && (
                        <span className="shrink-0">
                          {entry.accessCount ?? 1}{" "}
                          {pluralize(entry.accessCount ?? 1, ["доступ", "доступа", "доступов"])}
                        </span>
                      )}
                      <span aria-hidden="true">·</span>
                      <span className="flex-1 truncate">
                        {showVault ? item.vaultName : groupPathLabel(entry.groupPath, item.vaultName)}
                      </span>
                    </div>
                  )}
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
