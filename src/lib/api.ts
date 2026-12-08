import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

import { createMockApi } from "./mock";
import type {
  EntryDetail,
  EntryInput,
  PasswordOptions,
  RemoteRevision,
  RemoteVault,
  SearchHit,
  SyncConfigInfo,
  TotpCode,
  VaultInfo,
  VaultSnapshot,
  VaultSyncStatus,
} from "./types";

export interface Api {
  listVaults(): Promise<VaultInfo[]>;
  addVault(path: string): Promise<VaultInfo>;
  createVault(path: string, password: string, name: string): Promise<VaultSnapshot>;
  removeVault(id: string): Promise<VaultInfo[]>;
  unlockVault(id: string, password: string): Promise<VaultSnapshot>;
  lockVault(id: string): Promise<VaultInfo>;
  lockAllVaults(): Promise<VaultInfo[]>;
  vaultSnapshot(id: string): Promise<VaultSnapshot>;
  entryDetail(vaultId: string, entryId: string): Promise<EntryDetail>;
  createEntry(vaultId: string, groupId: string, input: EntryInput): Promise<EntryDetail>;
  updateEntry(vaultId: string, entryId: string, input: EntryInput): Promise<EntryDetail>;
  deleteEntry(vaultId: string, entryId: string): Promise<void>;
  moveEntry(vaultId: string, entryId: string, groupId: string): Promise<EntryDetail>;
  restoreEntry(vaultId: string, entryId: string, index: number): Promise<EntryDetail>;
  createGroup(vaultId: string, parentId: string, name: string): Promise<VaultSnapshot>;
  renameGroup(vaultId: string, groupId: string, name: string): Promise<VaultSnapshot>;
  deleteGroup(vaultId: string, groupId: string): Promise<VaultSnapshot>;
  saveVault(id: string, allowUpgrade: boolean): Promise<VaultInfo>;
  saveVaultAs(id: string, path: string): Promise<VaultInfo>;
  searchEntries(query: string): Promise<SearchHit[]>;
  totpCode(vaultId: string, entryId: string): Promise<TotpCode>;
  totpFromSecret(secret: string): Promise<TotpCode>;
  generateTotpSecret(): Promise<string>;
  addAttachment(vaultId: string, entryId: string, path: string): Promise<EntryDetail>;
  exportAttachment(vaultId: string, entryId: string, name: string, path: string): Promise<void>;
  removeAttachment(vaultId: string, entryId: string, name: string): Promise<EntryDetail>;
  generatePassword(options: PasswordOptions): Promise<string>;
  copySecret(text: string, clearAfterSecs?: number): Promise<void>;
  openUrl(url: string): Promise<void>;
  quit(): Promise<void>;
  syncConfig(): Promise<SyncConfigInfo>;
  syncSetServer(url: string, token: string): Promise<SyncConfigInfo>;
  syncLink(vaultId: string): Promise<VaultSyncStatus>;
  syncAttach(vaultId: string, remoteId: string): Promise<VaultSyncStatus>;
  syncRemoteVaults(): Promise<RemoteVault[]>;
  syncUnlink(vaultId: string, deleteRemote: boolean): Promise<void>;
  syncNow(vaultId: string): Promise<VaultSyncStatus>;
  syncAll(): Promise<VaultSyncStatus[]>;
  syncRevisions(vaultId: string): Promise<RemoteRevision[]>;
  syncRestore(vaultId: string, revision: number): Promise<VaultSyncStatus>;
}

const tauriApi: Api = {
  listVaults: () => invoke<VaultInfo[]>("list_vaults"),
  addVault: (path) => invoke<VaultInfo>("add_vault", { path }),
  createVault: (path, password, name) => invoke<VaultSnapshot>("create_vault", { path, password, name }),
  removeVault: (id) => invoke<VaultInfo[]>("remove_vault", { id }),
  unlockVault: (id, password) => invoke<VaultSnapshot>("unlock_vault", { id, password }),
  lockVault: (id) => invoke<VaultInfo>("lock_vault", { id }),
  lockAllVaults: () => invoke<VaultInfo[]>("lock_all_vaults"),
  vaultSnapshot: (id) => invoke<VaultSnapshot>("vault_snapshot", { id }),
  entryDetail: (vaultId, entryId) => invoke<EntryDetail>("entry_detail", { vaultId, entryId }),
  createEntry: (vaultId, groupId, input) => invoke<EntryDetail>("create_entry", { vaultId, groupId, input }),
  updateEntry: (vaultId, entryId, input) => invoke<EntryDetail>("update_entry", { vaultId, entryId, input }),
  deleteEntry: (vaultId, entryId) => invoke<void>("delete_entry", { vaultId, entryId }),
  moveEntry: (vaultId, entryId, groupId) => invoke<EntryDetail>("move_entry", { vaultId, entryId, groupId }),
  restoreEntry: (vaultId, entryId, index) => invoke<EntryDetail>("restore_entry", { vaultId, entryId, index }),
  createGroup: (vaultId, parentId, name) => invoke<VaultSnapshot>("create_group", { vaultId, parentId, name }),
  renameGroup: (vaultId, groupId, name) => invoke<VaultSnapshot>("rename_group", { vaultId, groupId, name }),
  deleteGroup: (vaultId, groupId) => invoke<VaultSnapshot>("delete_group", { vaultId, groupId }),
  saveVault: (id, allowUpgrade) => invoke<VaultInfo>("save_vault", { id, allowUpgrade }),
  saveVaultAs: (id, path) => invoke<VaultInfo>("save_vault_as", { id, path }),
  searchEntries: (query) => invoke<SearchHit[]>("search_entries", { query }),
  totpCode: (vaultId, entryId) => invoke<TotpCode>("totp_code", { vaultId, entryId }),
  totpFromSecret: (secret) => invoke<TotpCode>("totp_from_secret", { secret }),
  generateTotpSecret: () => invoke<string>("generate_totp_secret"),
  addAttachment: (vaultId, entryId, path) => invoke<EntryDetail>("add_attachment", { vaultId, entryId, path }),
  exportAttachment: (vaultId, entryId, name, path) =>
    invoke<void>("export_attachment", { vaultId, entryId, name, path }),
  removeAttachment: (vaultId, entryId, name) =>
    invoke<EntryDetail>("remove_attachment", { vaultId, entryId, name }),
  generatePassword: (options) => invoke<string>("generate_password", { options }),
  copySecret: (text, clearAfterSecs) => invoke<void>("copy_secret", { text, clearAfterSecs }),
  openUrl: (url) => invoke<void>("open_url", { url }),
  quit: () => invoke<void>("quit_app"),
  syncConfig: () => invoke<SyncConfigInfo>("sync_config"),
  syncSetServer: (url, token) => invoke<SyncConfigInfo>("sync_set_server", { url, token }),
  syncLink: (vaultId) => invoke<VaultSyncStatus>("sync_link", { vaultId }),
  syncAttach: (vaultId, remoteId) => invoke<VaultSyncStatus>("sync_attach", { vaultId, remoteId }),
  syncRemoteVaults: () => invoke<RemoteVault[]>("sync_remote_vaults"),
  syncUnlink: (vaultId, deleteRemote) => invoke<void>("sync_unlink", { vaultId, deleteRemote }),
  syncNow: (vaultId) => invoke<VaultSyncStatus>("sync_now", { vaultId }),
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

const KDBX_FILTER = [{ name: "База KeePass", extensions: ["kdbx"] }];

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
