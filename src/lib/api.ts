import type { BulkRequest } from "./bulk";
import { getLanguage } from "../../i18n/language";
import { t } from "../i18n";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

import { createMockApi } from "./mock";
import type {
  AccountInfo,
  AccessMatch,
  PasswordFinding,
  QuickField,
  AuthStatus,
  ConflictPreview,
  DeviceInfo,
  EntryDetail,
  EntryInput,
  PasswordOptions,
  RemoteRevision,
  RemoteVault,
  SearchFilters,
  SearchHit,
  SyncConfigInfo,
  SyncServerConfig,
  TotpCode,
  TouchIdStatus,
  VaultInfo,
  VaultSnapshot,
  VaultSyncStatus,
  WalletAddress,
} from "./types";

type EditorCheckpoint = { session: string; sequence: number };

export type OsEditorHandoff = EditorCheckpoint & { id: string; text?: string };
export type OsSessionStatus = {
  epoch: number;
  revision: number;
  blocked: boolean;
  sealed: boolean;
  failed: boolean;
  needsAck: boolean;
  monitoringFailed?: boolean;
};

export interface VaultCredentials {
  currentPassword: string;
  currentKeyFile?: string;
  newPassword: string;
  newKeyFile?: string;
  allowUpgrade: boolean;
}

export interface Api {
  applyBulk(request: BulkRequest): Promise<VaultSnapshot>;
  createKeyFile(path: string): Promise<string>;
  renameVault(id: string, name: string): Promise<VaultSnapshot>;
  revealVault(id: string): Promise<void>;
  changeVaultCredentials(id: string, credentials: VaultCredentials): Promise<VaultInfo>;
  backupRetention(): Promise<number>;
  setBackupRetention(retention: number): Promise<void>;
  checkpointEditor(id: string, session: string, sequence: number, editor?: string): Promise<void>;
  updateInfo(): Promise<{ current: string; enabled: boolean }>;
  checkUpdate(): Promise<string | null>;
  installUpdate(version: string): Promise<void>;
  listVaults(): Promise<VaultInfo[]>;
  addVault(path: string): Promise<VaultInfo>;
  createVault(path: string, password: string, name: string, keyFile?: string, osEpoch?: number): Promise<VaultSnapshot>;
  removeVault(id: string): Promise<VaultInfo[]>;
  unlockVault(id: string, password: string, keyFile?: string, osEpoch?: number): Promise<VaultSnapshot>;
  touchIdStatus(id: string): Promise<TouchIdStatus>;
  enableTouchId(id: string, password: string | undefined, epoch: string): Promise<void>;
  disableTouchId(id: string): Promise<void>;
  unlockVaultTouchId(id: string, epoch: string): Promise<VaultSnapshot>;
  cancelTouchId(): Promise<void>;
  lockVault(id: string, discardChanges?: boolean): Promise<VaultInfo>;
  idleLock(editorId?: string, editor?: string): Promise<VaultInfo[]>;
  osSessionStatus(observedEpoch?: number): Promise<OsSessionStatus>;
  osSessionSeal(epoch: number, editor?: OsEditorHandoff): Promise<OsSessionStatus>;
  lockAllVaults(discardChanges?: boolean): Promise<VaultInfo[]>;
  vaultSnapshot(id: string): Promise<VaultSnapshot>;
  passwordReport(): Promise<PasswordFinding[]>;
  setFavorite(vaultId: string, entryId: string, favorite: boolean): Promise<void>;
  copyEntryField(
    vaultId: string,
    entryId: string,
    accessId: string | null,
    field: QuickField,
    clearAfterSecs: number,
    expected: AccessMatch | null,
  ): Promise<void>;
  entryDetail(vaultId: string, entryId: string): Promise<EntryDetail>;
  createEntry(vaultId: string, groupId: string, input: EntryInput, editorCheckpoint?: EditorCheckpoint): Promise<EntryDetail>;
  updateEntry(vaultId: string, entryId: string, input: EntryInput, groupId?: string, editorCheckpoint?: EditorCheckpoint): Promise<EntryDetail>;
  deleteEntry(vaultId: string, entryId: string): Promise<void>;
  moveEntry(vaultId: string, entryId: string, groupId: string): Promise<EntryDetail>;
  restoreEntry(vaultId: string, entryId: string, index: number): Promise<EntryDetail>;
  createGroup(vaultId: string, parentId: string, name: string): Promise<VaultSnapshot>;
  renameGroup(vaultId: string, groupId: string, name: string): Promise<VaultSnapshot>;
  restoreGroup(vaultId: string, groupId: string, parentId: string): Promise<VaultSnapshot>;
  deleteGroup(vaultId: string, groupId: string): Promise<VaultSnapshot>;
  saveVault(id: string, allowUpgrade: boolean): Promise<VaultInfo>;
  saveVaultAs(id: string, path: string): Promise<VaultInfo>;
  searchEntries(query: string, filters?: SearchFilters): Promise<SearchHit[]>;
  totpCode(vaultId: string, entryId: string, accessId?: string): Promise<TotpCode>;
  totpFromSecret(secret: string): Promise<TotpCode>;
  generateTotpSecret(): Promise<string>;
  walletAddresses(phrase: string, index: number): Promise<WalletAddress[]>;
  addAttachment(vaultId: string, entryId: string, path: string): Promise<EntryDetail>;
  exportAttachment(vaultId: string, entryId: string, name: string, path: string): Promise<void>;
  removeAttachment(vaultId: string, entryId: string, name: string): Promise<EntryDetail>;
  generatePassword(options: PasswordOptions): Promise<string>;
  copySecret(text: string, clearAfterSecs?: number): Promise<void>;
  openUrl(url: string): Promise<void>;
  quit(discardChanges?: boolean): Promise<void>;
  syncConfig(): Promise<SyncConfigInfo>;
  syncSetServer(url: string): Promise<SyncConfigInfo>;
  syncServerConfig(): Promise<SyncServerConfig>;
  syncRegister(email: string, password: string): Promise<AuthStatus>;
  syncLogin(email: string, password: string): Promise<AuthStatus>;
  syncUnlock(serverUrl: string, userId: string): Promise<void>;
  syncLogout(): Promise<void>;
  syncVerifyEmail(email: string, code: string): Promise<void>;
  syncResendCode(email: string): Promise<void>;
  syncAccount(): Promise<AccountInfo>;
  syncDeleteAccount(): Promise<void>;
  syncDevices(): Promise<DeviceInfo[]>;
  syncRenameDevice(deviceId: string, name: string): Promise<void>;
  syncRevokeDevice(deviceId: string): Promise<void>;
  syncRevokeOthers(): Promise<void>;
  syncLink(vaultId: string): Promise<VaultSyncStatus>;
  syncDownload(remoteId: string, path: string): Promise<VaultSyncStatus>;
  syncConflictPreview(vaultId: string, remoteId: string, revision: number): Promise<ConflictPreview>;
  syncResolve(vaultId: string, useRemote: boolean, token: string): Promise<VaultSyncStatus>;
  syncKeepBoth(vaultId: string, token: string): Promise<VaultSyncStatus>;
  syncAttach(vaultId: string, remoteId: string): Promise<VaultSyncStatus>;
  syncRemoteVaults(): Promise<RemoteVault[]>;
  syncUnlink(vaultId: string, deleteRemote: boolean): Promise<void>;
  syncNow(vaultId: string): Promise<VaultSyncStatus>;
  syncCheckUpdates(serverUrl: string, userId: string): Promise<VaultSyncStatus[]>;
  syncBackground(
    vaultId: string,
    serverUrl: string,
    userId: string,
    remoteId: string,
    revision: number,
  ): Promise<VaultSyncStatus | null>;
  syncAll(): Promise<VaultSyncStatus[]>;
  syncRevisions(vaultId: string): Promise<RemoteRevision[]>;
  syncRestore(vaultId: string, revision: number): Promise<VaultSyncStatus>;
}

const tauriApi: Api = {
  applyBulk: (request) => invoke<VaultSnapshot>("apply_bulk", { request }),
  backupRetention: () => invoke<number>("get_backup_retention"),
  setBackupRetention: (retention) => invoke<void>("set_backup_retention", { retention }),
  checkpointEditor: (id, session, sequence, editor) => invoke<void>("checkpoint_editor", { id, session, sequence, editor }),
  updateInfo: () => invoke("update_info"),
  checkUpdate: () => invoke("check_update"),
  installUpdate: (version) => invoke("install_update", { version }),
  listVaults: () => invoke<VaultInfo[]>("list_vaults"),
  addVault: (path) => invoke<VaultInfo>("add_vault", { path }),
  createKeyFile: (path) => invoke<string>("create_key_file", { path }),
  renameVault: (id, name) => invoke<VaultSnapshot>("rename_vault", { id, name }),
  revealVault: (id) => invoke<void>("reveal_vault", { id }),
  changeVaultCredentials: (id, credentials) => invoke<VaultInfo>("change_vault_credentials", {
    id, ...credentials, currentPassword: credentials.currentPassword || null, newPassword: credentials.newPassword || null,
  }),
  createVault: (path, password, name, keyFile, osEpoch = 0) =>
    invoke<VaultSnapshot>("create_vault", { path, password: password || null, name, keyFile, osEpoch }),
  removeVault: (id) => invoke<VaultInfo[]>("remove_vault", { id }),
  unlockVault: (id, password, keyFile, osEpoch = 0) =>
    invoke<VaultSnapshot>("unlock_vault", { id, password: password || null, keyFile, osEpoch }),
  touchIdStatus: (id) => invoke<TouchIdStatus>("touch_id_status", { id }),
  enableTouchId: (id, password, epoch) => invoke<void>("enable_touch_id", { id, password, epoch, language: getLanguage() }),
  disableTouchId: (id) => invoke<void>("disable_touch_id", { id }),
  unlockVaultTouchId: (id, epoch) => invoke<VaultSnapshot>("unlock_vault_touch_id", { id, epoch, language: getLanguage() }),
  cancelTouchId: () => invoke<void>("cancel_touch_id"),
  lockVault: (id, discardChanges = false) => invoke<VaultInfo>("lock_vault", { id, discardChanges }),
  idleLock: (editorId, editor) => invoke<VaultInfo[]>("idle_lock", { editorId, editor }),
  osSessionStatus: (observedEpoch) => invoke("os_session_status", { observedEpoch }),
  osSessionSeal: (epoch, editor) => invoke("os_session_seal", { epoch, editor }),
  lockAllVaults: (discardChanges = false) => invoke<VaultInfo[]>("lock_all_vaults", { discardChanges }),
  vaultSnapshot: (id) => invoke<VaultSnapshot>("vault_snapshot", { id }),
  passwordReport: () => invoke<PasswordFinding[]>("password_report"),
  setFavorite: (vaultId, entryId, favorite) => invoke<void>("set_favorite", { vaultId, entryId, favorite }),
  copyEntryField: (vaultId, entryId, accessId, field, clearAfterSecs, expected) =>
    invoke<void>("copy_entry_field", { vaultId, entryId, accessId, field, clearAfterSecs, expected }),
  entryDetail: (vaultId, entryId) => invoke<EntryDetail>("entry_detail", { vaultId, entryId }),
  createEntry: (vaultId, groupId, input, editorCheckpoint) =>
    invoke<EntryDetail>("create_entry", { vaultId, groupId, input, ...(editorCheckpoint && { editorCheckpoint }) }),
  updateEntry: (vaultId, entryId, input, groupId, editorCheckpoint) =>
    invoke<EntryDetail>("update_entry", { vaultId, entryId, input, groupId, ...(editorCheckpoint && { editorCheckpoint }) }),
  deleteEntry: (vaultId, entryId) => invoke<void>("delete_entry", { vaultId, entryId }),
  moveEntry: (vaultId, entryId, groupId) => invoke<EntryDetail>("move_entry", { vaultId, entryId, groupId }),
  restoreEntry: (vaultId, entryId, index) => invoke<EntryDetail>("restore_entry", { vaultId, entryId, index }),
  createGroup: (vaultId, parentId, name) => invoke<VaultSnapshot>("create_group", { vaultId, parentId, name }),
  renameGroup: (vaultId, groupId, name) => invoke<VaultSnapshot>("rename_group", { vaultId, groupId, name }),
  restoreGroup: (vaultId, groupId, parentId) => invoke<VaultSnapshot>("restore_group", { vaultId, groupId, parentId }),
  deleteGroup: (vaultId, groupId) => invoke<VaultSnapshot>("delete_group", { vaultId, groupId }),
  saveVault: (id, allowUpgrade) => invoke<VaultInfo>("save_vault", { id, allowUpgrade }),
  saveVaultAs: (id, path) => invoke<VaultInfo>("save_vault_as", { id, path }),
  searchEntries: (query, filters) => invoke<SearchHit[]>("search_entries", { query, filters }),
  totpCode: (vaultId, entryId, accessId) => invoke<TotpCode>("totp_code", { vaultId, entryId, accessId }),
  totpFromSecret: (secret) => invoke<TotpCode>("totp_from_secret", { secret }),
  generateTotpSecret: () => invoke<string>("generate_totp_secret"),
  walletAddresses: (phrase, index) => invoke<WalletAddress[]>("wallet_addresses", { phrase, index }),
  addAttachment: (vaultId, entryId, path) => invoke<EntryDetail>("add_attachment", { vaultId, entryId, path }),
  exportAttachment: (vaultId, entryId, name, path) =>
    invoke<void>("export_attachment", { vaultId, entryId, name, path }),
  removeAttachment: (vaultId, entryId, name) => invoke<EntryDetail>("remove_attachment", { vaultId, entryId, name }),
  generatePassword: (options) => invoke<string>("generate_password", { options }),
  copySecret: (text, clearAfterSecs) => invoke<void>("copy_secret", { text, clearAfterSecs }),
  openUrl: (url) => invoke<void>("open_url", { url }),
  quit: (discardChanges) => invoke<void>("quit_app", discardChanges ? { discardChanges } : undefined),
  syncConfig: () => invoke<SyncConfigInfo>("sync_config"),
  syncSetServer: (url) => invoke<SyncConfigInfo>("sync_set_server", { url }),
  syncServerConfig: () => invoke<SyncServerConfig>("sync_server_config"),
  syncRegister: (email, password) => invoke<AuthStatus>("sync_register", { email, password }),
  syncLogin: (email, password) => invoke<AuthStatus>("sync_login", { email, password }),
  syncUnlock: (serverUrl, userId) => invoke<void>("sync_unlock", { serverUrl, userId }),
  syncLogout: () => invoke<void>("sync_logout"),
  syncVerifyEmail: (email, code) => invoke<void>("sync_verify_email", { email, code }),
  syncResendCode: (email) => invoke<void>("sync_resend_code", { email }),
  syncAccount: () => invoke<AccountInfo>("sync_account"),
  syncDeleteAccount: () => invoke<void>("sync_delete_account"),
  syncDevices: () => invoke<DeviceInfo[]>("sync_devices"),
  syncRenameDevice: (deviceId, name) => invoke<void>("sync_rename_device", { deviceId, name }),
  syncRevokeDevice: (deviceId) => invoke<void>("sync_revoke_device", { deviceId }),
  syncRevokeOthers: () => invoke<void>("sync_revoke_others"),
  syncLink: (vaultId) => invoke<VaultSyncStatus>("sync_link", { vaultId }),
  syncDownload: (remoteId, path) => invoke<VaultSyncStatus>("sync_download", { remoteId, path }),
  syncConflictPreview: (vaultId, remoteId, revision) =>
    invoke<ConflictPreview>("sync_conflict_preview", { vaultId, remoteId, revision }),
  syncResolve: (vaultId, useRemote, token) => invoke<VaultSyncStatus>("sync_resolve", { vaultId, useRemote, token }),
  syncKeepBoth: (vaultId, token) => invoke<VaultSyncStatus>("sync_keep_both", { vaultId, token }),
  syncAttach: (vaultId, remoteId) => invoke<VaultSyncStatus>("sync_attach", { vaultId, remoteId }),
  syncRemoteVaults: () => invoke<RemoteVault[]>("sync_remote_vaults"),
  syncUnlink: (vaultId, deleteRemote) => invoke<void>("sync_unlink", { vaultId, deleteRemote }),
  syncNow: (vaultId) => invoke<VaultSyncStatus>("sync_now", { vaultId }),
  syncCheckUpdates: (serverUrl, userId) => invoke<VaultSyncStatus[]>("sync_check_updates", { serverUrl, userId }),
  syncBackground: (vaultId, serverUrl, userId, remoteId, revision) =>
    invoke<VaultSyncStatus | null>("sync_background", { vaultId, serverUrl, userId, remoteId, revision }),
  syncAll: () => invoke<VaultSyncStatus[]>("sync_all"),
  syncRevisions: (vaultId) => invoke<RemoteRevision[]>("sync_revisions", { vaultId }),
  syncRestore: (vaultId, revision) => invoke<VaultSyncStatus>("sync_restore", { vaultId, revision }),
};

/**
 * В обычном браузере (vite dev без Tauri) подключается мок-бэкенд с демо-данными,
 * чтобы интерфейс можно было разрабатывать и проверять без запуска приложения.
 * В production-сборке мок вырезается.
 */
const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isMock = import.meta.env.DEV && !isTauri;

export const api: Api = isMock ? createMockApi() : tauriApi;

const KDBX_FILTER = [{ get name() { return t("База KeePass"); }, extensions: ["kdbx"] }];

export const dialogs = {
  /** Выбор одного или нескольких файлов .kdbx. */
  async pickVaultFiles(): Promise<string[]> {
    if (isMock) return ["/Users/demo/Documents/Работа.kdbx"];
    const result = await open({ multiple: true, directory: false, filters: KDBX_FILTER });
    if (!result) return [];
    return Array.isArray(result) ? result : [result];
  },

  /** Путь для сохранения базы или вложения. */
  async pickSavePath(defaultPath: string, kdbx = false): Promise<string | null> {
    if (isMock) return defaultPath;
    return save({ defaultPath, filters: kdbx ? KDBX_FILTER : undefined });
  },

  /** Выбор произвольного файла (для вложений). */
  async pickFile(): Promise<string | null> {
    if (isMock) return "/Users/demo/Documents/recovery-codes.txt";
    const result = await open({ multiple: false, directory: false });
    return typeof result === "string" ? result : null;
  },
};
