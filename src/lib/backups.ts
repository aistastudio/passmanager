import { invoke } from "@tauri-apps/api/core";
import { translator } from "../../i18n/language";
import { isMock } from "./api";

export interface BackupInfo {
  id: string;
  createdAt: number;
  size: number;
}

export interface BackupPreview {
  groupCount: number;
  entryCount: number;
  titles: (string | null)[];
}

export interface BackupCredentials {
  password: string | null;
  keyFilePath: string | null;
}

interface BackupApi {
  list(vaultId: string): Promise<BackupInfo[]>;
  preview(vaultId: string, backupId: string, credentials: BackupCredentials): Promise<BackupPreview>;
  restore(vaultId: string, backupId: string, path: string, credentials: BackupCredentials): Promise<void>;
}

const demoIds = new Set(["vault-personal", "vault-work"]);
const mockBackup = { id: "demo-backup", createdAt: 1787068800, size: 8192 };
const mockSavedPaths = new Set<string>();

function mockPreview(vaultId: string, backupId: string, { password, keyFilePath }: BackupCredentials): BackupPreview {
  if (!demoIds.has(vaultId) || backupId !== mockBackup.id) throw { code: "backup_missing" };
  if (!password && !keyFilePath) throw { code: "wrong_password" };
  const titles = vaultId === "vault-personal" ? ["GitHub", "Почта"] : ["Прод-сервер"];
  return { groupCount: 2, entryCount: titles.length, titles };
}

export const backups: BackupApi = isMock ? {
  list: async (vaultId) => demoIds.has(vaultId) ? [mockBackup] : [],
  preview: async (...args) => mockPreview(...args),
  restore: async (vaultId, backupId, path, credentials) => {
    mockPreview(vaultId, backupId, credentials);
    if (mockSavedPaths.has(path)) throw { code: "backup_destination_exists" };
    mockSavedPaths.add(path);
  },
} : {
  list: (vaultId) => invoke("list_backups", { vaultId }),
  preview: (vaultId, backupId, credentials) => invoke("preview_backup", { vaultId, backupId, ...credentials }),
  restore: (vaultId, backupId, path, credentials) => invoke("restore_backup", { vaultId, backupId, path, ...credentials }),
};

export const backupText = translator({
  "Локальные резервные копии": "Local backups",
  "Обновить список": "Refresh list",
  "Ищем резервные копии…": "Looking for backups…",
  "Резервных копий пока нет. Копии создаются при замене файла базы.": "No backups yet. A backup is created when the vault file is replaced.",
  "Выберите копию": "Choose a backup",
  "Дата и размер": "Date and size",
  "Мастер-пароль копии": "Backup master password",
  "Используйте пароль и файл-ключ, которые защищали эту версию базы.": "Use the password and key file that protected this version of the vault.",
  "Проверить и посмотреть": "Verify and preview",
  "Проверяем копию…": "Verifying backup…",
  "Резервная копия проверена": "Backup verified",
  "Группы — {0}": "Groups — {0}",
  "Записи — {0}": "Entries — {0}",
  "Заголовки записей": "Entry titles",
  "Без доступного заголовка": "No visible title",
  "Показано {0} из {1} записей.": "Showing {0} of {1} entries.",
  "Восстановить в новый файл…": "Restore to new file…",
  "Копия сохранена в {0}": "Backup restored to {0}",
  "Файл занят. Повторите попытку.": "The backup folder is busy. Try again.",
  "Резервная копия больше недоступна. Обновите список.": "The backup is no longer available. Refresh the list.",
  "Содержимое резервной копии изменилось. Обновите список.": "The backup contents changed. Refresh the list.",
  "Не удалось открыть копию. Проверьте пароль и файл-ключ.": "Could not open the backup. Check the password and key file.",
  "Не удалось прочитать резервные копии.": "Could not read the backups.",
  "Не удалось записать восстановленную копию.": "Could not save the restored copy.",
  "Файл уже существует. Выберите новое имя.": "That file already exists. Choose a new name.",
  "Этот путь связан с облачной базой. Выберите другое имя файла.": "This path is linked to a cloud vault. Choose another filename.",
  "Выберите отдельный файл .kdbx для восстановления.": "Choose a separate .kdbx file for the restored backup.",
  "Не удалось проверить резервную копию.": "Could not verify the backup.",
});
