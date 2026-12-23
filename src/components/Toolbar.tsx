import { LanguageSelect } from "../../i18n/LanguageSelect";
import { t } from "../i18n";
import { Mark } from "../../design/Identity";
import type { RefObject } from "react";
import {
  Cloud,
  CloudDownload,
  CloudExclamationPoint,
  CloudSync,
  FolderPlus,
  Lock,
  Moon,
  Settings,
  Plus,
  Search,
  Sun,
  Timer,
  X,
} from "lucide-react";

import { Button } from "./ui/Button";
import type { Theme } from "../hooks/useTheme";
import type { SearchFilters, VaultInfo } from "../lib/types";
import { ActiveSearchFilters, SearchFilterControl } from "./SearchFilters";

interface ToolbarProps {
  query: string;
  onQueryChange: (value: string) => void;
  searchRef: RefObject<HTMLInputElement | null>;
  searching: boolean;
  filters: SearchFilters;
  onFiltersChange: (filters: SearchFilters) => void;
  vaults: VaultInfo[];
  tags: string[];
  onAddVaults: () => void;
  onCreateVault: () => void;
  onOpenTotp: () => void;
  onOpenCloud: () => void;
  syncStatus?: { kind: "checking" | "receiving" | "error"; message: string } | null;
  onOpenSettings: () => void;
  onLockAll: () => void;
  canLockAll: boolean;
  theme: Theme;
  onCycleTheme: () => void;
}

const themeLabel: Record<Theme, string> = {
  get system() { return t("Тема: как в системе"); },
  get light() { return t("Тема: светлая"); },
  get dark() { return t("Тема: тёмная"); },
};

const cloudStatus = {
  idle: { Icon: Cloud, get label() { return t("Облако"); }, color: "" },
  checking: { Icon: CloudSync, get label() { return t("Проверяем…"); }, color: "text-primary" },
  receiving: { Icon: CloudDownload, get label() { return t("Получаем…"); }, color: "text-primary" },
  error: { Icon: CloudExclamationPoint, get label() { return t("Ошибка"); }, color: "text-destructive" },
};

export function Toolbar({
  query,
  onQueryChange,
  searchRef,
  searching,
  filters,
  onFiltersChange,
  vaults,
  tags,
  onAddVaults,
  onCreateVault,
  onOpenTotp,
  onOpenCloud,
  syncStatus,
  onOpenSettings,
  onLockAll,
  canLockAll,
  theme,
  onCycleTheme,
}: ToolbarProps) {
  const { Icon: CloudIcon, label: cloudLabel, color: cloudColor } = cloudStatus[syncStatus?.kind ?? "idle"];
  const cloudTitle = syncStatus ? t("Облачная синхронизация. {0}", syncStatus.message) : t("Облачная синхронизация");

  return (
    <>
      <header
        // "deep": перетаскивание работает в любой точке панели, кроме кнопок и поля поиска.
        data-tauri-drag-region="deep"
        className="flex h-14 shrink-0 items-center gap-3 border-b border-border bg-card pr-3 pl-[max(16px,var(--titlebar-inset))] select-none"
      >
        <div className="flex shrink-0 items-center gap-2">
          <span className="text-primary"><Mark size={28} /></span>
          <span className="hidden text-[16px] font-semibold tracking-[-.04em] sm:inline">Passmanager</span>
        </div>

        <div className="mx-auto flex min-w-0 flex-1 items-center gap-1.5 max-w-lg">
          <div className="relative min-w-0 flex-1">
            <Search
              className="pointer-events-none absolute top-1/2 left-2.5 h-4 w-4 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
            />
            <input
              ref={searchRef}
              type="search"
              value={query}
              onChange={(event) => onQueryChange(event.target.value)}
              placeholder={t("Поиск по базам")}
              aria-label={t("Поиск по всем открытым базам")}
              spellCheck={false}
              className={`h-9 w-full rounded-md border border-border bg-background pl-8 text-sm text-foreground placeholder:text-muted-foreground transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card [&::-webkit-search-cancel-button]:hidden ${query ? "pr-8" : "pr-14"}`}
            />
            {query ? (
              <button
                type="button"
                onClick={() => onQueryChange("")}
                aria-label={t("Очистить поиск")}
                className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded-sm p-1 text-muted-foreground transition-colors duration-100 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            ) : (
              <kbd className="pointer-events-none absolute top-1/2 right-2 hidden -translate-y-1/2 rounded-sm border border-border px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground md:inline-block">
                {/Mac/.test(navigator.platform) ? "⌘F" : "Ctrl+F"}
              </kbd>
            )}
            <span className="sr-only" aria-live="polite">
              {searching ? t("Идёт поиск") : ""}
            </span>
          </div>
          <SearchFilterControl filters={filters} onFiltersChange={onFiltersChange} vaults={vaults} tags={tags} />
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <Button variant="ghost" size="sm" onClick={onCreateVault} title={t("Создать базу и задать мастер-пароль")}>
            <Plus className="h-4 w-4" aria-hidden="true" />
            {t("Создать базу")}
          </Button>
          <Button variant="ghost" size="sm" onClick={onAddVaults} aria-label={t("Добавить базу")} title={t("Добавить существующий файл .kdbx")}>
            <FolderPlus className="h-4 w-4" aria-hidden="true" />
            <span className="hidden xl:inline">{t("Добавить базу")}</span>
          </Button>
          <Button variant="ghost" size="sm" onClick={onOpenTotp} title={t("Генератор одноразового кода")}>
            <Timer className="h-4 w-4" aria-hidden="true" />
            <span className="sr-only xl:not-sr-only">TOTP</span>
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={onOpenCloud}
            title={cloudTitle}
            aria-label={syncStatus ? `${cloudLabel} · ${cloudTitle}` : cloudLabel}
            className="w-9 xl:w-32 xl:justify-start"
          >
            <CloudIcon className={`h-4 w-4 shrink-0 ${cloudColor}`} aria-hidden="true" />
            <span className={`hidden truncate xl:inline ${cloudColor}`}>{cloudLabel}</span>
          </Button>
          <span className="sr-only" role="status" aria-live="polite">
            {syncStatus?.message ?? ""}
          </span>
          <Button
            variant="ghost"
            size="icon"
            onClick={onLockAll}
            disabled={!canLockAll}
            title={
              /Mac/.test(navigator.platform) ? t("Заблокировать все базы (⇧⌘L)") : t("Заблокировать все базы (Ctrl+Shift+L)")
            }
            aria-label={t("Заблокировать все базы")}
          >
            <Lock className="h-4 w-4" aria-hidden="true" />
          </Button>
          <LanguageSelect />
          <Button variant="ghost" size="icon" onClick={onOpenSettings} aria-label={t("Настройки")} title={t("Настройки")}>
            <Settings className="h-4 w-4" aria-hidden="true" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            onClick={onCycleTheme}
            title={themeLabel[theme]}
            aria-label={themeLabel[theme]}
          >
            {theme === "dark" ? (
              <Moon className="h-4 w-4" aria-hidden="true" />
            ) : (
              <Sun className="h-4 w-4" aria-hidden="true" />
            )}
          </Button>
        </div>
      </header>
      <ActiveSearchFilters filters={filters} onFiltersChange={onFiltersChange} vaults={vaults} tags={tags} />
    </>
  );
}
