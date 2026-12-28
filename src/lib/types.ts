/** Типы, зеркалирующие DTO из Rust-бэкенда (serde, camelCase). */

/** Ключ пользовательского поля, в котором хранится seed-фраза криптокошелька. */
export const SEED_PHRASE_KEY = "Seed phrase";

export interface WalletAddress {
  variant: "evm" | "ledger" | "segwit" | "taproot" | "nested" | "legacy" | "solana" | "solanaShort" | "tron";
  path: string;
  address: string;
}

export interface VaultInfo {
  id: string;
  path: string;
  name: string;
  locked: boolean;
  dirty: boolean;
  volatileDraft?: boolean;
  usesKeyFile?: boolean | null;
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
  favorite?: boolean;
  hasPassword?: boolean;
  id: string;
  /** Тип записи: login, server, card, address, crypto, note. */
  kind: string | null;
  groupId: string;
  groupPath: string[];
  title: string;
  username: string;
  url: string;
  tags: string[];
  hasTotp: boolean;
  accessCount?: number;
  attachmentCount: number;
  modified: number | null;
  expired: boolean;
}

export interface VaultSnapshot {
  vault: VaultInfo;
  root: GroupDto;
  entries: EntrySummary[];
  recycleBinId: string | null;
  recycleBinEnabled: boolean;
  editorDraft?: string;
  editorSession?: string;
  recoveryConflict?: boolean;
}

export interface TouchIdStatus {
  supported: boolean;
  available: boolean;
  enabled: boolean;
  reason: string | null;
  epoch: string;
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
  favorite?: boolean;
  id: string;
  kind: string | null;
  groupId: string;
  groupPath: string[];
  inRecycleBin: boolean;
  title: string;
  username: string;
  password: string;
  url: string;
  urlAliases?: string[];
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
  /** Unix секунды, null снимает срок, пропуск сохраняет исходный. */
  expiresAt?: number | null;
  title: string;
  username: string;
  password: string;
  url: string;
  /** Omit to keep existing aliases, or pass an empty list to remove them. */
  urlAliases?: string[];
  notes: string;
  /** Тип записи: login, server, card, address, crypto, note. */
  kind?: string | null;
  totp: string | null;
  tags: string[];
  customFields: CustomFieldInput[];
}

export type QuickField = "username" | "password" | "totp";
export interface PasswordFinding {
  vaultId: string;
  entryId: string;
  accessId: string | null;
  weak: boolean;
  reused: boolean;
  stale: boolean;
  rotationOverdue: boolean;
  rotationUpcoming: boolean;
  sshKeyReused: boolean;
  missingTotp: boolean;
  expired: boolean;
}

export interface TotpCode {
  code: string;
  remaining: number;
  period: number;
}

export interface SearchFilters {
  vaultId?: string;
  kind?: string;
  tag?: string;
  protocol?: string;
  expiry?: "expired" | "soon" | "valid" | "none";
}

/** Только открытые реквизиты. id — номер доступа в текущей версии KDBX. */
export interface AccessMatch {
  hasTotp?: boolean;
  hasPassword?: boolean;
  id: string;
  username: string;
  protocol: string;
  port: string;
  address?: string;
  role?: string;
  environment?: string;
}

export interface SearchHit {
  access?: AccessMatch | null;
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

/** Сводка конфликта на диске. Значения полей из обеих баз в неё не входят. */
export interface ConflictPreview {
  localValid: boolean;
  remoteValid: boolean;
  token: string;
  copyPath: string;
  localModified: string | null;
  localSize: number;
  remoteSize: number;
  changes: { kind: "localOnly" | "remoteOnly" | "modified"; title: string; remoteTitle?: string | null }[];
  total: number;
  reason: string | null;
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
  /** Последняя проверенная облачная ревизия. */
  remoteRevision?: number | null;
  lastCheckedAt?: string | null;
  lastCheckError?: string | null;
}

export interface SyncConfigInfo {
  serverUrl: string | null;
  /** Аккаунт, под которым выполнен вход на этом устройстве. */
  account: { userId: string; email: string } | null;
  deviceId: string;
  vaults: VaultSyncStatus[];
}

export interface AuthStatus {
  /** `authenticated` или `verification_required`. */
  status: string;
  email: string;
}

export interface SyncServerConfig {
  apiVersion: number;
  registration: string;
  emailVerification: boolean;
  plansEnabled: boolean;
  maintenance: boolean;
}

export interface DeviceInfo {
  id: string;
  /** Название, расшифрованное на устройстве. */
  name: string;
  platform: string;
  createdAt: string;
  lastSeenAt: string;
  revoked: boolean;
  current: boolean;
}

export interface Quotas {
  maxDevices: number;
  maxVaults: number;
  maxVaultBytes: number;
  maxRevisions: number;
  retentionDays: number;
}

export interface AccountInfo {
  userId: string;
  emailVerified: boolean;
  plan: string;
  quotas: Quotas;
  vaults: number;
  devices: number;
  bytes: number;
}

/** База в облаке, ещё не привязанная к локальному файлу (название расшифровано). */
export interface RemoteVault {
  id: string;
  name: string;
  revision: number;
  size: number;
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
