/**
 * Мок-бэкенд для разработки интерфейса в браузере (vite dev без Tauri).
 * Данные хранятся в памяти и повторяют поведение настоящих команд.
 */
import { type Account, accessTotpId, isDeviceField, isDeviceSecret, readDevice } from "./device";
import type { Api } from "./api";
import { urlAliasesError } from "./urlAliases";
import type {
  AccessMatch,
  CustomField,
  EntryDetail,
  EntryInput,
  EntrySummary,
  GroupDto,
  HistoryItem,
  PasswordOptions,
  PasswordFinding,
  SearchHit,
  TotpCode,
  VaultInfo,
  VaultSnapshot,
} from "./types";

interface MockGroup {
  id: string;
  name: string;
  parentId: string | null;
  isRecycleBin: boolean;
}

interface MockEntry {
  favorite?: boolean;
  id: string;
  groupId: string;
  title: string;
  username: string;
  password: string;
  url: string;
  urlAliases?: string[];
  notes: string;
  totp: string | null;
  tags: string[];
  custom: CustomField[];
  attachments: { name: string; size: number; data: string }[];
  created: number;
  modified: number;
  history: HistoryItem[];
  kind?: string | null;
  expiresAt?: number;
}

interface MockVault {
  info: VaultInfo;
  groups: MockGroup[];
  entries: MockEntry[];
}

const NOW = Math.floor(Date.now() / 1000);
const DAY = 86_400;

function uid(prefix: string): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 10)}`;
}

function fail(code: string, message: string): never {
  throw { code, message };
}

function makeVault(
  id: string,
  name: string,
  format: string,
  unlocked: boolean,
  groups: MockGroup[],
  entries: MockEntry[],
): MockVault {
  return {
    info: {
      id,
      path: `/Users/demo/Documents/${name}.kdbx`,
      name,
      locked: !unlocked,
      dirty: false,
      format,
      canSave: true,
      needsUpgrade: false,
      missing: false,
      entryCount: unlocked ? entries.length : null,
      groupCount: unlocked ? groups.length : null,
    },
    groups,
    entries,
  };
}

function initialVaults(): MockVault[] {
  const personal = makeVault(
    "vault-personal",
    "Личное",
    "KDBX4.1",
    true,
    [
      { id: "g-root", name: "Root", parentId: null, isRecycleBin: false },
      { id: "g-social", name: "Соцсети", parentId: "g-root", isRecycleBin: false },
      { id: "g-finance", name: "Финансы", parentId: "g-root", isRecycleBin: false },
      { id: "g-bin", name: "Recycle Bin", parentId: "g-root", isRecycleBin: true },
    ],
    [
      {
        id: "e-github",
        groupId: "g-social",
        title: "GitHub",
        username: "octocat",
        password: "hunter2",
        url: "https://github.com",
        notes: "Основной аккаунт.\nВосстановление через резервные коды во вложении.",
        totp: "otpauth://totp/GitHub:octocat?secret=JBSWY3DPEHPK3PXP&digits=6&period=30",
        tags: ["dev", "important"],
        custom: [
          { key: "Region", value: "eu-west", protected: false },
          { key: "PIN", value: "1234", protected: true },
        ],
        attachments: [{ name: "recovery-codes.txt", size: 312, data: "demo" }],
        created: NOW - 400 * DAY,
        modified: NOW - 3 * DAY,
        history: [
          { index: 0, modified: NOW - 30 * DAY, title: "GitHub" },
          { index: 1, modified: NOW - 120 * DAY, title: "GitHub" },
        ],
      },
      {
        id: "e-telegram",
        groupId: "g-social",
        title: "Telegram",
        username: "@egor",
        password: "tg-pass-01",
        url: "https://telegram.org",
        notes: "",
        totp: "otpauth://totp/Telegram?secret=JBSWY3DPEHPK3PXP&digits=6&period=30",
        tags: [],
        custom: [],
        attachments: [],
        created: NOW - 300 * DAY,
        modified: NOW - 20 * DAY,
        history: [],
      },
      {
        id: "e-bank",
        expiresAt: NOW + 14 * DAY,
        groupId: "g-finance",
        title: "Т-Банк",
        username: "client",
        password: "money-please",
        url: "https://tbank.ru",
        notes: "Горячая линия: 8 800 555-55-50",
        totp: "otpauth://totp/Bank?secret=JBSWY3DPEHPK3PXP&digits=6&period=30",
        tags: ["finance"],
        custom: [{ key: "Счёт", value: "40817 •••• 1234", protected: false }],
        attachments: [],
        created: NOW - 500 * DAY,
        modified: NOW - 10 * DAY,
        history: [{ index: 0, modified: NOW - 60 * DAY, title: "Т-Банк" }],
      },
      {
        id: "e-gosuslugi",
        expiresAt: NOW - 10 * DAY,
        groupId: "g-finance",
        title: "Госуслуги",
        username: "snils",
        password: "expired-pass",
        url: "https://gosuslugi.ru",
        notes: "Пароль просрочен — сменить при следующем входе.",
        totp: null,
        tags: [],
        custom: [],
        attachments: [],
        created: NOW - 600 * DAY,
        modified: NOW - 200 * DAY,
        history: [],
      },
      {
        id: "e-mail",
        groupId: "g-root",
        title: "Почта",
        username: "egor@example.com",
        password: "mail-pass-99",
        url: "https://mail.example.com",
        notes: "",
        totp: null,
        tags: ["mail"],
        custom: [],
        attachments: [],
        created: NOW - 700 * DAY,
        modified: NOW - 5 * DAY,
        history: [],
      },
      {
        id: "e-draft",
        groupId: "g-bin",
        title: "Черновик",
        username: "",
        password: "draft",
        url: "",
        notes: "Удалённая запись.",
        totp: null,
        tags: [],
        custom: [],
        attachments: [],
        created: NOW - 100 * DAY,
        modified: NOW - 40 * DAY,
        history: [],
      },
    ],
  );

  const work = makeVault(
    "vault-work",
    "Работа",
    "KDBX4.1",
    false,
    [
      { id: "w-root", name: "Root", parentId: null, isRecycleBin: false },
      { id: "w-servers", name: "Серверы", parentId: "w-root", isRecycleBin: false },
      { id: "w-clients", name: "Клиенты", parentId: "w-root", isRecycleBin: false },
    ],
    [
      {
        id: "w-prod",
        groupId: "w-servers",
        title: "Прод-сервер",
        kind: "server",
        username: "deploy",
        password: "prod-ssh-pass",
        url: "prod.example.com",
        notes: "Демонстрационная запись с двумя пользователями.",
        totp: "otpauth://totp/Prod?secret=JBSWY3DPEHPK3PXP&digits=6&period=30",
        tags: ["infra"],
        custom: [
          { key: "Passmanager.DeviceType", value: "Сервер", protected: false },
          { key: "Passmanager.Access.1.Protocol", value: "SSH", protected: false },
          { key: "Passmanager.Access.1.Port", value: "22", protected: false },
          { key: "Passmanager.Access.2.Username", value: "monitor", protected: false },
          { key: "Passmanager.Access.2.Protocol", value: "HTTPS", protected: false },
          { key: "Passmanager.Access.2.Port", value: "443", protected: false },
          { key: "Passmanager.Access.2.Password", value: "demo-monitor", protected: true },
        ],
        attachments: [],
        created: NOW - 250 * DAY,
        modified: NOW - 2 * DAY,
        history: [],
      },
      {
        id: "w-client",
        groupId: "w-clients",
        title: "ООО «Ромашка»",
        username: "manager",
        password: "client-pass",
        url: "https://crm.example.com",
        notes: "",
        totp: null,
        tags: ["crm"],
        custom: [],
        attachments: [],
        created: NOW - 150 * DAY,
        modified: NOW - 15 * DAY,
        history: [],
      },
    ],
  );

  return [personal, work];
}

function projectAccess(user: Account, entry: MockEntry, protectedAddresses: Set<string>) {
  const safe = (key: string, value: string) => (user.protectedFields?.includes(key) ? "" : value);
  return {
    hasTotp: !!user.totp,
    hasPassword: !!user.password,
    id: user.id,
    username: safe("Username", user.username),
    protocol: safe("Protocol", user.protocol),
    port: safe("Port", user.port),
    role: safe("Role", user.role),
    environment: safe("Environment", user.environment),
    address: protectedAddresses.has(user.address) ? "" : safe("Address", user.address || entry.url),
  };
}

export function createMockApi(): Api {
  const vaults = initialVaults();

  const find = (id: string): MockVault => {
    const vault = vaults.find((item) => item.info.id === id);
    if (!vault) fail("not_found", "Не найдено: база");
    return vault;
  };

  const unlocked = (id: string): MockVault => {
    const vault = find(id);
    if (vault.info.locked) fail("locked", "База заблокирована");
    return vault;
  };

  const entryOf = (vault: MockVault, entryId: string): MockEntry => {
    const entry = vault.entries.find((item) => item.id === entryId);
    if (!entry) fail("not_found", "Не найдено: запись");
    return entry;
  };

  const groupPath = (vault: MockVault, groupId: string): string[] => {
    const path: string[] = [];
    let current = vault.groups.find((group) => group.id === groupId);
    while (current && current.parentId !== null) {
      path.unshift(current.name);
      current = vault.groups.find((group) => group.id === current?.parentId);
    }
    return path;
  };

  const inBin = (vault: MockVault, groupId: string): boolean => {
    let current = vault.groups.find((group) => group.id === groupId);
    while (current) {
      if (current.isRecycleBin) return true;
      current = vault.groups.find((group) => group.id === current?.parentId);
    }
    return false;
  };

  const buildTree = (vault: MockVault, parentId: string | null): GroupDto[] =>
    vault.groups
      .filter((group) => group.parentId === parentId)
      .map((group) => {
        const children = buildTree(vault, group.id);
        const own = vault.entries.filter((entry) => entry.groupId === group.id).length;
        const total = own + children.reduce((sum, child) => sum + child.entryCount, 0);
        return {
          id: group.id,
          name: group.name,
          notes: null,
          isRecycleBin: group.isRecycleBin,
          entryCount: total,
          children,
        };
      });

  const summary = (vault: MockVault, entry: MockEntry): EntrySummary => ({
    id: entry.id,
    favorite: entry.favorite ?? false,
    kind: entry.kind ?? "login",
    groupId: entry.groupId,
    groupPath: groupPath(vault, entry.groupId),
    title: entry.title,
    username: entry.username,
    url: entry.url,
    tags: entry.tags,
    hasPassword: !!entry.password,
    hasTotp:
      entry.totp !== null ||
      (entry.kind === "server" && entry.custom.some((f) => accessTotpId(f.key) && f.value.trim())),
    accessCount:
      entry.kind === "server" ? readDevice(entry.username, entry.password, entry.custom).accounts.length : undefined,
    attachmentCount: entry.attachments.length,
    modified: entry.modified,
    expired: entry.expiresAt !== undefined && entry.expiresAt < Date.now() / 1000,
  });

  const detail = (vault: MockVault, entry: MockEntry): EntryDetail => ({
    id: entry.id,
    favorite: entry.favorite ?? false,
    kind: entry.kind ?? "login",
    groupId: entry.groupId,
    groupPath: groupPath(vault, entry.groupId),
    inRecycleBin: inBin(vault, entry.groupId),
    title: entry.title,
    username: entry.username,
    password: entry.password,
    url: entry.url,
    ...(entry.urlAliases?.length ? { urlAliases: [...entry.urlAliases] } : {}),
    notes: entry.notes,
    totp: entry.totp,
    tags: entry.tags,
    customFields: entry.custom,
    attachments: entry.attachments.map((attachment) => ({
      name: attachment.name,
      size: attachment.size,
    })),
    created: entry.created,
    modified: entry.modified,
    expiresAt: entry.expiresAt ?? null,
    expired: entry.expiresAt !== undefined && entry.expiresAt < Date.now() / 1000,
    history: entry.history,
  });

  const snapshot = (vault: MockVault): VaultSnapshot => {
    vault.info.entryCount = vault.entries.filter((entry) => !inBin(vault, entry.groupId)).length;
    vault.info.groupCount = vault.groups.length;
    const [root] = buildTree(vault, null);
    const bin = root.children.find((child) => child.isRecycleBin);
    if (bin) root.entryCount -= bin.entryCount;
    return {
      vault: vault.info,
      root,
      entries: vault.entries.map((entry) => summary(vault, entry)),
      recycleBinEnabled: Boolean(bin),
      recycleBinId: vault.groups.find((group) => group.isRecycleBin)?.id ?? null,
    };
  };

  const touch = (vault: MockVault) => {
    vault.info.dirty = true;
  };

  const apply = (entry: MockEntry, input: EntryInput) => {
    if (input.urlAliases?.length) {
      if (input.kind?.trim() !== "login") {
        fail("invalid_input", "Дополнительные сайты доступны только для записей типа «Логин»");
      }
      const problem = urlAliasesError(input.url, input.urlAliases);
      if (problem) fail("invalid_input", problem.message);
    }
    if (input.expiresAt !== undefined) entry.expiresAt = input.expiresAt ?? undefined;
    entry.title = input.title;
    entry.username = input.username;
    entry.password = input.password;
    entry.url = input.url;
    if (input.urlAliases !== undefined) entry.urlAliases = input.urlAliases.map((alias) => alias.trim());
    entry.notes = input.notes;
    entry.totp = input.totp && input.totp.trim() !== "" ? input.totp : null;
    entry.tags = input.tags;
    entry.custom = input.customFields
      .filter((field) => field.key.trim() !== "")
      .map((field) => ({
        key: field.key,
        value: field.value,
        protected: field.protected || isDeviceSecret(field.key),
      }));
    entry.modified = Math.floor(Date.now() / 1000);
    entry.kind = input.kind ?? null;
  };

  const drafts = new Map<string, string>();
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

  let retention = 10;
  const mock: Api = {
    backupRetention: async () => retention,
    setBackupRetention: async (value) => { retention = value; },
    checkpointEditor: async () => {},
    updateInfo: async () => ({ current: "demo", enabled: false }),
    checkUpdate: async () => null,
    installUpdate: async () => { throw new Error("Только в приложении"); },
    passwordReport: async () => {
      const rows: (PasswordFinding & { password: string; key: string })[] = [];
      const counts = new Map<string, number>();
      const keys = new Map<string, number>();
      const now = Math.floor(Date.now() / 1000);
      const today = new Date();
      today.setHours(0, 0, 0, 0);
      const limit = new Date(today);
      limit.setDate(limit.getDate() + 30);
      for (const vault of vaults) {
        if (vault.info.locked) continue;
        for (const entry of vault.entries) {
          if (inBin(vault, entry.groupId)) continue;
          const expired = entry.expiresAt !== undefined && entry.expiresAt < now;
          const accounts = entry.kind === "server"
            ? readDevice(entry.username, entry.password, entry.custom).accounts
            : [{ id: null, password: entry.password, rotateAt: "", privateKey: "", totp: entry.totp }];
          for (const { id, password, rotateAt, privateKey, totp } of accounts) {
            const key = privateKey.trim().replace(/\r\n/g, "\n");
            if (password) counts.set(password, (counts.get(password) ?? 0) + 1);
            if (key) keys.set(key, (keys.get(key) ?? 0) + 1);
            const rotation = new Date(rotateAt + "T00:00:00");
            rows.push({
              vaultId: vault.info.id, entryId: entry.id, accessId: id, password, key,
              weak: !!password && ([...password].length < 12 || /^(.)\1+$|^(password|qwerty|123456)+[0-9!]*$/i.test(password)),
              reused: false, expired, sshKeyReused: false,
              rotationOverdue: rotation <= today,
              rotationUpcoming: rotation > today && rotation <= limit,
              stale: !!password && now - entry.modified >= 365 * DAY,
              missingTotp: entry.tags.some((tag) => tag.toLowerCase() === "2fa-required") && !totp,
            });
          }
        }
      }
      return rows
        .map(({ password, key, ...row }) => ({ ...row, reused: (counts.get(password) ?? 0) > 1, sshKeyReused: (keys.get(key) ?? 0) > 1 }))
        .filter((row) => row.weak || row.reused || row.expired || row.rotationOverdue || row.rotationUpcoming ||
          row.stale || row.sshKeyReused || row.missingTotp);
    },
    setFavorite: async (vaultId, entryId, favorite) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      if (inBin(vault, entry.groupId)) fail("invalid_input", "Запись в корзине");
      if (Boolean(entry.favorite) === favorite) return;
      entry.favorite = favorite;
      entry.history = [{ index: 0, modified: entry.modified, title: entry.title }, ...entry.history].map(
        (item, index) => ({ ...item, index }),
      );
      entry.modified = Math.floor(Date.now() / 1000);
      touch(vault);
    },
    copyEntryField: async (vaultId, entryId, accessId, field, seconds, expected) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      if (inBin(vault, entry.groupId)) fail("invalid_input", "Запись в корзине");
      let user: Account | MockEntry = entry;
      if (accessId) {
        const device = readDevice(entry.username, entry.password, entry.custom);
        const addresses = new Set(device.protectedAddresses?.map((i) => device.addresses[i]));
        const current = device.accounts.find((a) => a.id === accessId);
        if (!current || !expected || entry.kind !== "server") return fail("stale", "Обновите результаты поиска");
        const identity = (a: AccessMatch) => [a.username, a.protocol, a.port, a.address, a.role, a.environment];
        const same = (a: AccessMatch, b: AccessMatch) => identity(a).every((v, i) => v === identity(b)[i]);
        const actual = projectAccess(current, entry, addresses);
        if (
          expected.id !== accessId ||
          !same(actual, expected) ||
          actual.hasPassword !== expected.hasPassword ||
          actual.hasTotp !== expected.hasTotp ||
          device.accounts.some((a) => a.id !== accessId && same(projectAccess(a, entry, addresses), actual))
        ) {
          return fail("stale", "Обновите результаты поиска");
        }
        user = current;
      }
      const value =
        field === "totp" ? (await mock.totpCode(vaultId, entryId, accessId ?? undefined)).code : user[field];
      if (!value) return fail("not_found", "Поле не заполнено");
      return mock.copySecret(value, seconds);
    },
    listVaults: async () => vaults.map((vault) => copy(vault.info)),

    addVault: async (path) => {
      const existing = vaults.find((vault) => vault.info.path === path);
      if (existing) return copy(existing.info);
      const name =
        path
          .split("/")
          .pop()
          ?.replace(/\.kdbx$/i, "") ?? "База";
      const vault = makeVault(
        uid("vault"),
        name,
        "KDBX4.1",
        false,
        [{ id: uid("g"), name: "Root", parentId: null, isRecycleBin: false }],
        [],
      );
      vault.info.path = path;
      vaults.push(vault);
      return copy(vault.info);
    },

    createKeyFile: async (path) => path,
    revealVault: async () => fail("desktop_only", "Только в приложении"),
    renameVault: async (id, name) => {
      const vault = unlocked(id);
      vault.info.name = name;
      vault.info.dirty = true;
      return snapshot(vault);
    },
    changeVaultCredentials: async (id, keys) => {
      const vault = unlocked(id);
      if (!keys.currentPassword && !keys.currentKeyFile) fail("wrong_password", "Неверный пароль");
      vault.info.usesKeyFile = !!keys.newKeyFile;
      vault.info.needsUpgrade = false;
      return copy(vault.info);
    },
    createVault: async (path, _password, name, keyFile) => {
      const vault = makeVault(
        uid("vault"),
        name || "Новая база",
        "KDBX4.1",
        true,
        [{ id: uid("g"), name: "Root", parentId: null, isRecycleBin: false }],
        [],
      );
      vault.info.path = path;
      vault.info.usesKeyFile = !!keyFile;
      vaults.push(vault);
      return snapshot(vault);
    },

    removeVault: async (id) => {
      const index = vaults.findIndex((vault) => vault.info.id === id);
      if (index === -1) fail("not_found", "Не найдено: база");
      vaults.splice(index, 1);
      return vaults.map((vault) => copy(vault.info));
    },

    unlockVault: async (id, password, keyFile) => {
      const vault = find(id);
      if (!keyFile && (vault.info.usesKeyFile || password.trim() === "")) fail("wrong_password", "Неверный пароль");
      vault.info.locked = false;
      const editorDraft = drafts.get(id);
      drafts.delete(id);
      return { ...snapshot(vault), editorDraft };
    },

    touchIdStatus: async () => ({ supported: false, available: false, enabled: false, reason: null, epoch: "" }),
    enableTouchId: async () => fail("touch_id_unavailable", "Touch ID недоступен"),
    disableTouchId: async () => fail("touch_id_unavailable", "Touch ID недоступен"),
    unlockVaultTouchId: async () => fail("touch_id_unavailable", "Touch ID недоступен"),
    cancelTouchId: async () => {},

    lockVault: async (id, discardChanges) => {
      const vault = find(id);
      if (!vault.info.locked && vault.info.dirty && !discardChanges) fail("dirty", "Сначала сохраните изменения базы");
      if (!vault.info.locked) vault.info.dirty = false;
      vault.info.locked = true;
      return copy(vault.info);
    },

    osSessionStatus: async () => ({ epoch: 0, revision: 0, blocked: false, sealed: true, failed: false, needsAck: false }),
    osSessionSeal: async (epoch) => ({ epoch, revision: 0, blocked: false, sealed: true, failed: false, needsAck: false }),
    idleLock: async (id, editor) => {
      if (id && editor) {
        drafts.set(id, editor);
        find(id).info.dirty = true;
      }
      for (const vault of vaults) vault.info.locked = true;
      return vaults.map((vault) => copy(vault.info));
    },

    lockAllVaults: async (discardChanges) => {
      if (!discardChanges && vaults.some((v) => v.info.dirty && !v.info.locked))
        fail("dirty", "Сначала сохраните изменения баз");
      for (const vault of vaults) {
        if (!vault.info.locked) vault.info.dirty = false;
        vault.info.locked = true;
      }
      return vaults.map((vault) => copy(vault.info));
    },

    vaultSnapshot: async (id) => snapshot(unlocked(id)),

    entryDetail: async (vaultId, entryId) => detail(unlocked(vaultId), entryOf(find(vaultId), entryId)),

    createEntry: async (vaultId, groupId, input) => {
      const vault = unlocked(vaultId);
      if (!vault.groups.some((group) => group.id === groupId)) fail("not_found", "Не найдено: группа");
      if (inBin(vault, groupId)) fail("invalid", "Выберите группу вне корзины");
      const entry: MockEntry = {
        id: uid("e"),
        groupId,
        title: "",
        username: "",
        password: "",
        url: "",
        notes: "",
        totp: null,
        tags: [],
        custom: [],
        attachments: [],
        created: Math.floor(Date.now() / 1000),
        modified: Math.floor(Date.now() / 1000),
        history: [],
      };
      apply(entry, input);
      vault.entries.push(entry);
      touch(vault);
      return detail(vault, entry);
    },

    updateEntry: async (vaultId, entryId, input, groupId) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      if (groupId) {
        if (!vault.groups.some((group) => group.id === groupId)) fail("not_found", "Не найдено: группа");
        if (inBin(vault, groupId)) fail("invalid", "Выберите группу вне корзины");
      }
      const previous = {
        index: 0,
        modified: entry.modified,
        title: entry.title,
      };
      apply(entry, input);
      if (groupId) entry.groupId = groupId;
      entry.history.unshift(previous);
      entry.history = entry.history.map((item, index) => ({ ...item, index }));
      touch(vault);
      return detail(vault, entry);
    },

    deleteEntry: async (vaultId, entryId) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      const bin = vault.groups.find((group) => group.isRecycleBin);
      if (bin && !inBin(vault, entry.groupId)) {
        entry.groupId = bin.id;
      } else {
        vault.entries = vault.entries.filter((item) => item.id !== entryId);
      }
      touch(vault);
    },

    moveEntry: async (vaultId, entryId, groupId) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      if (!vault.groups.some((group) => group.id === groupId)) fail("not_found", "Не найдено: группа");
      if (inBin(vault, groupId)) fail("invalid", "Выберите группу вне корзины");
      entry.groupId = groupId;
      touch(vault);
      return detail(vault, entry);
    },

    applyBulk: async ({ vaultId, entryIds, action }) => {
      const source = unlocked(vaultId);
      if (!entryIds.length || new Set(entryIds).size !== entryIds.length) fail("invalid_input", "Некорректный выбор");
      const entries = entryIds.map((id) => entryOf(source, id));
      if (entries.some((entry) => inBin(source, entry.groupId))) fail("invalid_input", "Запись находится в корзине");
      const target = action.kind === "copy" ? unlocked(action.targetVaultId) : source;
      if (action.kind === "copy" && target === source) fail("invalid_input", "Выберите другую открытую базу");
      if ("groupId" in action
          && (!target.groups.some((group) => group.id === action.groupId) || inBin(target, action.groupId))) {
        fail("invalid_input", "Выберите группу вне корзины");
      }

      switch (action.kind) {
        case "move":
          entries.forEach((entry) => { entry.groupId = action.groupId; });
          break;
        case "tags":
          for (const entry of entries) {
            for (const raw of action.tags) {
              const tag = raw.trim();
              if (tag && !entry.tags.some((existing) => existing.toLowerCase() === tag.toLowerCase())) entry.tags.push(tag);
            }
          }
          break;
        case "copy":
          target.entries.push(...entries.map((entry) => ({
            ...copy(entry), id: uid("e"), groupId: action.groupId,
          })));
          break;
        case "delete": {
          const bin = source.groups.find((group) => group.isRecycleBin);
          if (action.permanent !== !bin) fail("stale", "Режим удаления изменился");
          if (bin) entries.forEach((entry) => { entry.groupId = bin.id; });
          else source.entries = source.entries.filter((entry) => !entryIds.includes(entry.id));
          break;
        }
      }
      touch(target);
      return snapshot(target);
    },

    restoreEntry: async (vaultId, entryId, index) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      if (!entry.history[index]) fail("not_found", "Не найдено: версия истории");
      entry.history.splice(index, 1);
      touch(vault);
      return detail(vault, entry);
    },

    createGroup: async (vaultId, parentId, name) => {
      const vault = unlocked(vaultId);
      if (inBin(vault, parentId)) fail("invalid", "Выберите группу вне корзины");
      vault.groups.push({ id: uid("g"), name, parentId, isRecycleBin: false });
      touch(vault);
      return snapshot(vault);
    },

    renameGroup: async (vaultId, groupId, name) => {
      const vault = unlocked(vaultId);
      const group = vault.groups.find((item) => item.id === groupId);
      if (!group) fail("not_found", "Не найдено: группа");
      group.name = name;
      touch(vault);
      return snapshot(vault);
    },

    restoreGroup: async (vaultId, groupId, parentId) => {
      const vault = unlocked(vaultId);
      const group = vault.groups.find((item) => item.id === groupId);
      if (!group || group.isRecycleBin || !inBin(vault, groupId)) fail("invalid", "Выберите удалённую группу");
      if (inBin(vault, parentId) || !vault.groups.some((g) => g.id === parentId))
        fail("invalid", "Выберите группу вне корзины");
      group.parentId = parentId;
      touch(vault);
      return snapshot(vault);
    },

    deleteGroup: async (vaultId, groupId) => {
      const vault = unlocked(vaultId);
      const bin = vault.groups.find((group) => group.isRecycleBin);
      const group = vault.groups.find((item) => item.id === groupId);
      if (!group) fail("not_found", "Не найдено: группа");
      if (group.isRecycleBin) fail("invalid", "Саму корзину удалить нельзя");
      if (bin && !inBin(vault, groupId)) {
        group.parentId = bin.id;
      } else {
        const removeIds = new Set<string>([groupId]);
        let grew = true;
        while (grew) {
          grew = false;
          for (const item of vault.groups) {
            if (item.parentId && removeIds.has(item.parentId) && !removeIds.has(item.id)) {
              removeIds.add(item.id);
              grew = true;
            }
          }
        }
        vault.groups = vault.groups.filter((item) => !removeIds.has(item.id));
        vault.entries = vault.entries.filter((entry) => !removeIds.has(entry.groupId));
      }
      touch(vault);
      return snapshot(vault);
    },

    saveVault: async (id) => {
      const vault = unlocked(id);
      vault.info.dirty = false;
      return copy(vault.info);
    },

    saveVaultAs: async (id, path) => {
      const vault = unlocked(id);
      const name =
        path
          .split("/")
          .pop()
          ?.replace(/\.kdbx$/i, "") ?? "Копия";
      const copyVault = makeVault(uid("vault"), name, "KDBX4.1", true, copy(vault.groups), copy(vault.entries));
      copyVault.info.path = path;
      vaults.push(copyVault);
      return copy(copyVault.info);
    },

    searchEntries: async (query, filters = {}) => {
      const needle = query.trim().toLowerCase();
      if (!needle && !Object.values(filters).some(Boolean)) return [];
      const hits: SearchHit[] = [];
      const now = Math.floor(Date.now() / 1000);
      const includes = (value: string) => value.toLowerCase().includes(needle);
      for (const vault of vaults) {
        if (vault.info.locked || (filters.vaultId && vault.info.id !== filters.vaultId)) continue;
        for (const entry of vault.entries) {
          if (inBin(vault, entry.groupId)) continue;
          if (filters.kind && filters.kind !== (entry.kind ?? "login")) continue;
          if (filters.tag && !entry.tags.some((tag) => tag.toLowerCase() === filters.tag?.toLowerCase())) continue;
          const expiry = entry.expiresAt;
          if (filters.expiry === "expired" && (expiry === undefined || expiry >= now)) continue;
          if (filters.expiry === "valid" && (expiry === undefined || expiry < now)) continue;
          if (filters.expiry === "soon" && (expiry === undefined || expiry < now || expiry > now + 30 * DAY)) continue;
          if (filters.expiry === "none" && expiry !== undefined) continue;
          const device = entry.kind === "server" ? readDevice(entry.username, entry.password, entry.custom) : null;
          if (filters.protocol && !device) continue;
          const common = [entry.title, entry.url, entry.notes, ...entry.tags];
          if ((entry.kind ?? "login") === "login" && entry.urlAliases) common.push(...entry.urlAliases);
          if (!device) common.push(entry.username);
          for (const field of entry.custom) {
            const name =
              field.key
                .split(".")
                .pop()
                ?.replace(/[^a-z0-9]/gi, "") ?? "";
            if (
              field.protected ||
              isDeviceSecret(field.key) ||
              (device && isDeviceField(field.key)) ||
              /^Passmanager\.(Access|Address)\./i.test(field.key) ||
              /^(password|passphrase|privatekey|sshprivatekey|secretkey|apikey|secret|clientsecret|token|authtoken|accesstoken|refreshtoken|bearertoken|seedphrase|mnemonic|pin|cvv|cvc|cardnumber|otp|totp|otpsecret|totpseed|totpsettings|totpsecret|recoverycodes?|recoverykey|securitycode)$/i.test(
                name,
              ) ||
              /^(otpauth:\/\/|-----BEGIN .*PRIVATE KEY-----|PuTTY-User-Key-File-)/i.test(field.value.trim())
            )
              continue;
            common.push(field.key, field.value);
          }
          const matches: AccessMatch[] = [];
          if (device) {
            if (!device.protectedType) common.push(device.type);
            const protectedAddresses = new Set(device.protectedAddresses?.map((i) => device.addresses[i]));
            for (const address of device.addresses) {
              if (!protectedAddresses.has(address) && !device.accounts.some((user) => user.address === address))
                common.push(address);
            }
            const sharedMatch = common.some(includes);
            for (const user of device.accounts) {
              const access = projectAccess(user, entry, protectedAddresses);
              if (filters.protocol && access.protocol.toLowerCase() !== filters.protocol.toLowerCase()) continue;
              if (
                (filters.protocol && sharedMatch) ||
                (needle &&
                  [
                    access.username,
                    access.protocol,
                    access.port,
                    access.role,
                    access.environment,
                    user.address ? access.address : "",
                  ].some(includes))
              )
                matches.push(access);
            }
          }
          if (!matches.length && (filters.protocol || !common.some(includes))) continue;
          const result = { vaultId: vault.info.id, vaultName: vault.info.name, entry: summary(vault, entry) };
          for (const access of matches.length ? matches : [null]) {
            hits.push({ ...result, access });
            if (hits.length >= 300) return hits;
          }
        }
      }
      return hits;
    },

    totpCode: async (vaultId, entryId, accessId) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      const key = `Passmanager.Access.${accessId}.Totp`;
      const secret = accessId
        ? (
            entry.custom.find((field) => field.key === key) ??
            entry.custom.find((field) => field.key.toLowerCase() === key.toLowerCase())
          )?.value
        : entry.totp;
      if (!secret) fail("no_totp", "У записи нет TOTP");
      const period = 30;
      const now = Math.floor(Date.now() / 1000);
      const counter = Math.floor(now / period);
      const seed = secret.split("").reduce((sum, char) => sum + char.charCodeAt(0), 0);
      const code = String((counter * 7919 + seed * 104_729) % 1_000_000).padStart(6, "0");
      return { code, remaining: period - (now % period), period } satisfies TotpCode;
    },

    totpFromSecret: async (secret) => {
      const trimmed = secret.trim();
      if (trimmed === "" || /[^A-Za-z2-7\s-]/.test(trimmed)) {
        fail("invalid_input", "Секрет TOTP должен быть в формате Base32 (A–Z, 2–7) или otpauth://-ссылкой");
      }
      const period = 30;
      const now = Math.floor(Date.now() / 1000);
      const counter = Math.floor(now / period);
      const seed = trimmed.split("").reduce((sum, char) => sum + char.charCodeAt(0), 0);
      const code = String((counter * 7919 + seed * 104_729) % 1_000_000).padStart(6, "0");
      return { code, remaining: period - (now % period), period } satisfies TotpCode;
    },

    walletAddresses: async () => fail("desktop_only", "Расчёт адресов доступен в приложении для компьютера."),
    generateTotpSecret: async () => {
      const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
      const bytes = new Uint32Array(32);
      crypto.getRandomValues(bytes);
      return Array.from(bytes, (value) => alphabet[value % alphabet.length]).join("");
    },

    addAttachment: async (vaultId, entryId, path) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      const name = path.split("/").pop() ?? "file";
      entry.attachments.push({ name, size: 1024 + name.length * 37, data: "demo" });
      touch(vault);
      return detail(vault, entry);
    },

    exportAttachment: async () => {
      // В браузере файл не сохраняется.
    },

    removeAttachment: async (vaultId, entryId, name) => {
      const vault = unlocked(vaultId);
      const entry = entryOf(vault, entryId);
      entry.attachments = entry.attachments.filter((attachment) => attachment.name !== name);
      touch(vault);
      return detail(vault, entry);
    },

    generatePassword: async (options: PasswordOptions) => {
      let charset = "";
      if (options.lowercase) charset += "abcdefghijkmnopqrstuvwxyz";
      if (options.uppercase) charset += "ABCDEFGHJKLMNPQRSTUVWXYZ";
      if (options.digits) charset += "23456789";
      if (options.symbols) charset += "!@#$%^&*-_=+?";
      if (charset === "") fail("invalid_input", "Выберите хотя бы один набор символов");
      const bytes = new Uint32Array(options.length);
      crypto.getRandomValues(bytes);
      return Array.from(bytes, (value) => charset[value % charset.length]).join("");
    },

    copySecret: async (text) => {
      await navigator.clipboard?.writeText(text);
    },

    openUrl: async (url) => {
      window.open(url, "_blank", "noopener,noreferrer");
    },

    quit: async () => {
      // В браузере закрывать нечего.
    },

    // Облачной синхронизации в демо-режиме нет: настоящего сервера и файлов здесь не существует.
    syncConfig: async () => ({ serverUrl: null, account: null, deviceId: "mock-device", vaults: [] }),
    syncSetServer: async () => fail("sync_network", "Облачная синхронизация доступна только в приложении"),
    syncServerConfig: async () => ({
      apiVersion: 1,
      registration: "open",
      emailVerification: false,
      plansEnabled: false,
      maintenance: false,
    }),
    syncRegister: async () => fail("sync_network", "Облачная синхронизация доступна только в приложении"),
    syncLogin: async () => fail("sync_network", "Облачная синхронизация доступна только в приложении"),
    syncUnlock: async () => undefined,
    syncLogout: async () => {
      // Нечего делать.
    },
    syncVerifyEmail: async () => fail("sync_network", "Облачная синхронизация доступна только в приложении"),
    syncResendCode: async () => fail("sync_network", "Облачная синхронизация доступна только в приложении"),
    syncAccount: async () => fail("sync_not_logged_in", "Облачная синхронизация доступна только в приложении"),
    syncDeleteAccount: async () => {
      // Нечего удалять.
    },
    syncDevices: async () => [],
    syncRenameDevice: async () => {
      // Устройств нет.
    },
    syncRevokeDevice: async () => {
      // Устройств нет.
    },
    syncRevokeOthers: async () => {
      // Устройств нет.
    },
    syncLink: async () => fail("sync_not_configured", "Облачная синхронизация доступна только в приложении"),
    syncConflictPreview: async () => fail("sync_network", "Только в приложении"),
    syncKeepBoth: async () => fail("sync_network", "Только в приложении"),
    syncResolve: async () => fail("sync_network", "Только в приложении"),
    syncDownload: async () => fail("sync_network", "Только в приложении"),
    syncAttach: async () => fail("sync_not_configured", "Облачная синхронизация доступна только в приложении"),
    syncRemoteVaults: async () => [],
    syncUnlink: async () => {
      // Нечего отвязывать.
    },
    syncNow: async () => fail("sync_not_configured", "Облачная синхронизация доступна только в приложении"),
    syncCheckUpdates: async () => [],
    syncBackground: async () => null,
    syncAll: async () => [],
    syncRevisions: async () => [],
    syncRestore: async () => fail("sync_not_configured", "Облачная синхронизация доступна только в приложении"),
  };
  return mock;
}
