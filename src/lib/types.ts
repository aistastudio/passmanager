/** Типы, зеркалирующие DTO из Rust-бэкенда (serde, camelCase). */

/** Ключ пользовательского поля, в котором хранится seed-фраза криптокошелька. */
export const SEED_PHRASE_KEY = "Seed phrase";


export interface VaultInfo {
  id: string;
  path: string;
  name: string;
  locked: boolean;
  dirty: boolean;
  format: string | null;
  canSave: boolean;
  needsUpgrade: boolean;
  missing: boolean;
  entryCount: number | null;
  groupCount: number | null;
}

export interface GroupDto {
  id: string;
  name: string;
  notes: string | null;
  isRecycleBin: boolean;
  entryCount: number;
  children: GroupDto[];
}

export interface EntrySummary {
  id: string;
  /** Тип записи: login, card, address, crypto, note. */
  kind: string | null;
  groupId: string;
  groupPath: string[];
  title: string;
  username: string;
  url: string;
  tags: string[];
  hasTotp: boolean;
  attachmentCount: number;
  modified: number | null;
  expired: boolean;
}

export interface VaultSnapshot {
  vault: VaultInfo;
  root: GroupDto;
  entries: EntrySummary[];
  recycleBinId: string | null;
}

export interface CustomField {
  key: string;
  value: string;
  protected: boolean;
}

export interface AttachmentInfo {
  name: string;
  size: number;
}

export interface HistoryItem {
  index: number;
  modified: number | null;
  title: string;
}

export interface EntryDetail {
  id: string;
  kind: string | null;
  groupId: string;
  groupPath: string[];
  inRecycleBin: boolean;
  title: string;
  username: string;
  password: string;
  url: string;
  notes: string;
  totp: string | null;
  tags: string[];
  customFields: CustomField[];
  attachments: AttachmentInfo[];
  created: number | null;
  modified: number | null;
  expiresAt: number | null;
  expired: boolean;
  history: HistoryItem[];
}

export interface CustomFieldInput {
  key: string;
  value: string;
  protected: boolean;
}

export interface EntryInput {
  title: string;
  username: string;
  password: string;
  url: string;
  notes: string;
  /** Тип записи: login, card, address, crypto, note. */
  kind?: string | null;
  totp: string | null;
  tags: string[];
  customFields: CustomFieldInput[];
}

export interface TotpCode {
  code: string;
  remaining: number;
  period: number;
}

export interface SearchHit {
  vaultId: string;
  vaultName: string;
  entry: EntrySummary;
}

export interface PasswordOptions {
  length: number;
  uppercase: boolean;
  lowercase: boolean;
  digits: boolean;
  symbols: boolean;
  excludeAmbiguous: boolean;
}

/** Итог слияния двух версий базы. */
export interface MergeReport {
  entriesCreated: number;
  entriesUpdated: number;
  entriesDeleted: number;
  entriesMoved: number;
  groupsChanged: number;
  otherChanges: number;
  warnings: string[];
}

/** Состояние синхронизации одной базы. */
export interface VaultSyncStatus {
  vaultId: string;
  remoteId: string | null;
  name: string | null;
  revision: number | null;
  /** Локальный файл отличается от последней синхронизированной ревизии. */
  localChanged: boolean;
  lastAction: string | null;
  lastError: string | null;
  /** Предупреждения последней синхронизации (не ошибка). */
  lastWarning: string | null;
  merge: MergeReport | null;
  conflictCopy: string | null;
}

export interface SyncConfigInfo {
  serverUrl: string | null;
  hasToken: boolean;
  deviceId: string;
  vaults: VaultSyncStatus[];
}

export interface RemoteVault {
  id: string;
  name: string;
  revision: number;
  size: number;
  sha256: string;
  createdAt: string;
  updatedAt: string;
}

export interface RemoteRevision {
  revision: number;
  sha256: string;
  size: number;
  deviceId: string;
  restoredFrom: number | null;
  createdAt: string;
}

/** Ошибка из бэкенда: машинный код + текст для пользователя. */
export interface AppError {
  code: string;
  message: string;
}
