import { translator } from "../../i18n/language";
import { api } from "./api";
import type { VaultSnapshot } from "./types";

type BulkAction =
  | { kind: "move"; groupId: string }
  | { kind: "tags"; tags: string[] }
  | { kind: "copy"; targetVaultId: string; groupId: string }
  | { kind: "delete"; permanent: boolean };

export interface BulkRequest {
  vaultId: string;
  entryIds: string[];
  action: BulkAction;
}

export interface BulkControls {
  scope: string;
  source: VaultSnapshot;
  targets: Record<string, VaultSnapshot>;
  disabled: boolean;
  onApply: (request: BulkRequest) => Promise<void>;
  onActiveChange?: (active: boolean) => void;
}

export function applyBulk(request: BulkRequest): Promise<VaultSnapshot> {
  return api.applyBulk(request);
}

export const bulkText = translator({
  "Выбрать несколько": "Select multiple",
  "Выбрать запись «{0}»": "Select entry “{0}”",
  "Выбрано — {0}": "{0} selected",
  "Действия…": "Actions…",
  "Действия с выбранными записями": "Actions for selected entries",
  "Действие": "Action",
  "Переместить в группу": "Move to group",
  "Добавить теги": "Add tags",
  "Копировать в другую базу": "Copy to another vault",
  "Удалить записи": "Delete entries",
  "В какую группу": "Destination group",
  "Выберите группу": "Choose a group",
  "Куда копировать": "Destination vault",
  "Выберите базу": "Choose a vault",
  "В эту базу попадут также вложения и история записей, включая прежние пароли.": "This vault will also receive attachments and entry history, including previous passwords.",
  "Теги через запятую": "Comma-separated tags",
  "Выбранные записи и их вложения будут удалены навсегда.": "The selected entries and their attachments will be permanently deleted.",
  "Выбранные записи переместятся в корзину базы.": "The selected entries will move to the vault’s trash.",
  "Не удалось выполнить действие.": "Could not apply the action.",
  "Записи или выбранная база изменились. Проверьте выбор.": "The entries or the selected vault changed. Check your selection.",
});
