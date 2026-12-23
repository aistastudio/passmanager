import { loginKindLabel } from "../lib/entryTypes";
import { locale } from "../../i18n/language";
import { t } from "../i18n";
import { useEffect, useId, useRef, useState } from "react";
import { SlidersHorizontal, X } from "lucide-react";

import { PORTS, protocolLabel } from "../lib/device";
import type { SearchFilters, VaultInfo } from "../lib/types";
import { Button } from "./ui/Button";
import { Field } from "./ui/Input";

interface FilterProps {
  filters: SearchFilters;
  onFiltersChange: (filters: SearchFilters) => void;
  vaults: VaultInfo[];
  tags: string[];
}

interface FilterField {
  key: keyof SearchFilters;
  label: string;
  allLabel: string;
  options: { value: string; label: string }[];
}

function filterFields(vaults: VaultInfo[], tags: string[]): FilterField[] {
  return [
    {
      key: "vaultId",
      label: t("База"),
      allLabel: t("Все открытые базы"),
      options: vaults.filter((vault) => !vault.locked).map((vault) => ({ value: vault.id, label: vault.name })),
    },
    {
      key: "kind",
      label: t("Тип записи"),
      allLabel: t("Все типы"),
      options: [
        { value: "login", label: loginKindLabel() },
        { value: "server", label: t("Сервер или сетевое устройство") },
        { value: "card", label: t("Банковская карта") },
        { value: "address", label: t("Адрес") },
        { value: "crypto", label: t("Криптокошелёк") },
        { value: "note", label: t("Заметка") },
      ],
    },
    {
      key: "tag",
      label: t("Тег"),
      allLabel: t("Все теги"),
      options: [...new Set(tags)].sort((a, b) => a.localeCompare(b, locale())).map((tag) => ({ value: tag, label: tag })),
    },
    {
      key: "protocol",
      label: t("Протокол"),
      allLabel: t("Все протоколы"),
      options: Object.keys(PORTS).map((protocol) => ({ value: protocol, label: protocolLabel(protocol) })),
    },
    {
      key: "expiry",
      label: t("Срок действия"),
      allLabel: t("Любой срок"),
      options: [
        { value: "expired", label: t("Истёк") },
        { value: "soon", label: t("Истекает в течение 30 дней") },
        { value: "valid", label: t("Действует") },
        { value: "none", label: t("Без срока") },
      ],
    },
  ];
}

function filterLabel(field: FilterField, value: string) {
  const option = field.options.find((option) => option.value === value);
  if (option) return option.label;
  if (field.key === "vaultId") return t("Недоступная база");
  if (field.key === "tag") return t("Недоступный тег");
  return value;
}

export function SearchFilterControl({ filters, onFiltersChange, vaults, tags }: FilterProps) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<SearchFilters>({});
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const firstFieldRef = useRef<HTMLSelectElement>(null);
  const id = useId();
  const fields = filterFields(vaults, tags);
  const count = fields.filter((field) => filters[field.key]).length;
  const unavailableDraft =
    Boolean(draft.vaultId && !vaults.some((vault) => vault.id === draft.vaultId && !vault.locked)) ||
    Boolean(draft.tag && !tags.includes(draft.tag));

  const close = () => {
    setOpen(false);
    triggerRef.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    firstFieldRef.current?.focus();
    const dismissOutside = (event: Event) => {
      if (event.target instanceof Node && !rootRef.current?.contains(event.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", dismissOutside);
    document.addEventListener("focusin", dismissOutside);
    return () => {
      document.removeEventListener("pointerdown", dismissOutside);
      document.removeEventListener("focusin", dismissOutside);
    };
  }, [open]);

  // Если фильтры были сброшены извне (например, при блокировке базы), закрываем черновик.
  useEffect(() => {
    setOpen(false);
  }, [filters]);

  useEffect(() => {
    if (unavailableDraft) setDraft({});
  }, [unavailableDraft]);

  return (
    <div
      ref={rootRef}
      className="relative shrink-0"
      onKeyDown={(event) => {
        if (open && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
      }}
    >
      <Button
        ref={triggerRef}
        variant={count ? "secondary" : "ghost"}
        size="sm"
        className={count ? "border border-primary/40 text-primary" : "border border-input bg-background"}
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        aria-label={count ? t("Фильтры ({0})", count) : t("Фильтры")}
        onClick={() => {
          if (open) close();
          else {
            setDraft(filters);
            setOpen(true);
          }
        }}
      >
        <SlidersHorizontal className="h-4 w-4" aria-hidden="true" />
        {t("Фильтры")}
        {count > 0 && (
          <span className="rounded-sm bg-primary px-1.5 py-0.5 text-[10px] leading-none text-primary-foreground">
            {count}
          </span>
        )}
      </Button>

      {open && (
        <form
          id={id}
          aria-label={t("Фильтры поиска")}
          className="absolute top-full right-0 z-30 mt-2 w-72 rounded-lg border border-border bg-popover shadow-lg"
          onSubmit={(event) => {
            event.preventDefault();
            onFiltersChange(unavailableDraft ? {} : draft);
            close();
          }}
        >
          <div className="flex items-center justify-between border-b border-border px-3 py-2">
            <h2 className="text-sm font-semibold">{t("Фильтры поиска")}</h2>
            <Button variant="ghost" size="icon" onClick={close} aria-label={t("Закрыть фильтры")}>
              <X className="h-4 w-4" aria-hidden="true" />
            </Button>
          </div>
          <div className="space-y-2.5 px-3 py-3">
            {fields.map((field, index) => {
              const fieldId = `${id}-${field.key}`;
              const value = unavailableDraft ? "" : draft[field.key] || "";
              return (
                <Field key={field.key} label={field.label} htmlFor={fieldId}>
                  <select
                    ref={index === 0 ? firstFieldRef : undefined}
                    id={fieldId}
                    className="h-8 w-full rounded-md border border-input bg-background px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring"
                    value={value}
                    onChange={(event) => {
                      const next = { ...draft, [field.key]: event.target.value };
                      if (!event.target.value) delete next[field.key];
                      setDraft(next);
                    }}
                  >
                    <option value="">{field.allLabel}</option>
                    {value && !field.options.some((option) => option.value === value) && (
                      <option value={value}>{filterLabel(field, value)}</option>
                    )}
                    {field.options.map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </Field>
              );
            })}
          </div>
          <div className="flex items-center justify-between gap-2 border-t border-border p-3">
            <Button variant="ghost" size="sm" onClick={() => setDraft({})}>
              {t("Сбросить")}
            </Button>
            <Button variant="primary" size="sm" type="submit">
              {t("Применить")}
            </Button>
          </div>
        </form>
      )}
    </div>
  );
}

export function ActiveSearchFilters({ filters, onFiltersChange, vaults, tags }: FilterProps) {
  const active = filterFields(vaults, tags).filter((field) => filters[field.key]);
  if (!active.length) return null;

  return (
    <div
      className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-border bg-sidebar px-3 py-1.5"
      aria-label={t("Активные фильтры поиска")}
      role="group"
    >
      {active.map((field) => {
        const label = `${field.label}: ${filterLabel(field, filters[field.key]!)}`;
        return (
          <Button
            key={field.key}
            variant="secondary"
            size="sm"
            className="h-6 max-w-64 border border-border px-2"
            title={label}
            aria-label={t("Снять фильтр {0}", label)}
            onClick={() => {
              const next = { ...filters };
              delete next[field.key];
              onFiltersChange(next);
            }}
          >
            <span className="min-w-0 truncate">{label}</span>
            <X className="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden="true" />
          </Button>
        );
      })}
      <Button variant="ghost" size="sm" className="h-6 text-muted-foreground" onClick={() => onFiltersChange({})}>
        {t("Сбросить фильтры")}
      </Button>
    </div>
  );
}
