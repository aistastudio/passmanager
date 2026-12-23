import { t } from "../i18n";
import type { CustomField } from "./types";

export const DEVICE_TYPES = [
  "Сервер",
  "Маршрутизатор",
  "Коммутатор",
  "Точка доступа",
  "Межсетевой экран",
  "Хранилище",
  "Другое",
] as const;

// These values are stored in KDBX. Only translate their display labels.
export function deviceTypeLabel(value: string) {
  const type = DEVICE_TYPES.find((item) => item === value);
  return type ? t(type) : value;
}

export function protocolLabel(value: string) {
  return value === "Другой" ? t("Другой") : value;
}

export const PORTS: Record<string, string> = {
  SSH: "22",
  HTTPS: "443",
  RDP: "3389",
  WinBox: "8291",
  HTTP: "80",
  VNC: "5900",
  Другой: "",
};

export interface Account {
  id: string;
  username: string;
  password: string;
  protocol: string;
  port: string;
  privateKey: string;
  passphrase: string;
  address: string;
  role: string;
  environment: string;
  totp: string;
  rotateAt: string;
  /** Суффиксы полей, уже защищённых в базе (включая метаданные). */
  protectedFields?: string[];
  /** Ошибка импорта только в черновике, в KDBX не записывается. */
  keyError?: string;
}

export interface Device {
  type: string;
  addresses: string[];
  accounts: Account[];
  protectedType?: boolean;
  /** Индексы защищённых адресов в addresses, начиная с нуля. */
  protectedAddresses?: number[];
}

export function newAccount(username = "", password = ""): Account {
  return {
    id: crypto.randomUUID(),
    username,
    password,
    protocol: "SSH",
    port: "22",
    privateKey: "",
    passphrase: "",
    address: "",
    role: "",
    environment: "",
    totp: "",
    rotateAt: "",
  };
}

const DEVICE_TYPE = "Passmanager.DeviceType";
const ADDRESS = /^Passmanager\.Address\.([1-9]\d*)$/;
const ACCESS =
  /^Passmanager\.Access\.([1-9]\d*)\.(Username|Password|Protocol|Port|PrivateKey|Passphrase|Address|Role|Environment|Totp|RotateAt)$/;
const ACCESS_TOTP = /^Passmanager\.Access\.([1-9]\d*)\.Totp$/i;

export function accessTotpId(key: string) {
  return ACCESS_TOTP.exec(key)?.[1];
}

export function isPrimaryCredentialField(key: string) {
  return /^Passmanager\.Access\.1\.(Username|Password)$/.test(key);
}

function accessField(key: string): [string, string] | undefined {
  const totpId = accessTotpId(key);
  if (totpId) return [totpId, "Totp"];
  const match = ACCESS.exec(key);
  if (match && !isPrimaryCredentialField(key)) return [match[1], match[2]];
}

export function isDeviceField(key: string) {
  return key === DEVICE_TYPE || ADDRESS.test(key) || Boolean(accessField(key));
}

export function isDeviceSecret(key: string) {
  return /^Passmanager\.Access\.[^.]*\.(Password|PrivateKey|Passphrase|Totp)$/i.test(key);
}

// Сравниваем десятичные номера с любой разрядностью, как при чтении в Rust.
const compareNumber = (a: string, b: string) => a.length - b.length || a.localeCompare(b);

// Основная учётная запись остаётся доступной обычным клиентам KeePass.
// Номера служат только для группировки полей внутри одной версии записи.
export function readDevice(username: string, password: string, fields: CustomField[]): Device {
  const values = new Map(fields.map((f) => [f.key, f.value]));
  const numbers = new Set(["1"]);
  const totps = new Map<string, string>();
  const addressFields = fields
    .filter((f) => ADDRESS.test(f.key))
    .sort((a, b) => compareNumber(ADDRESS.exec(a.key)![1], ADDRESS.exec(b.key)![1]));
  for (const field of fields) {
    const match = accessField(field.key);
    if (!match) continue;
    const [number, name] = match;
    numbers.add(number);
    if (name === "Totp" && (!totps.has(number) || field.key === `Passmanager.Access.${number}.Totp`))
      totps.set(number, field.value);
  }
  const accounts = [...numbers].sort(compareNumber).map((n) => {
    const get = (name: string) => values.get(`Passmanager.Access.${n}.${name}`);
    const protocol = get("Protocol") || "SSH";
    return {
      id: n,
      username: n === "1" ? username : (get("Username") ?? ""),
      password: n === "1" ? password : (get("Password") ?? ""),
      protocol,
      port: get("Port") ?? PORTS[protocol] ?? "",
      privateKey: get("PrivateKey") ?? "",
      passphrase: get("Passphrase") ?? "",
      address: get("Address") ?? "",
      role: get("Role") ?? "",
      environment: get("Environment") ?? "",
      totp: totps.get(n) ?? "",
      rotateAt: get("RotateAt") ?? "",
      protectedFields: fields.flatMap((f) => {
        const match = accessField(f.key);
        return match?.[0] === n && f.protected ? [match[1]] : [];
      }),
    };
  });
  return {
    type: values.get(DEVICE_TYPE) || DEVICE_TYPES[0],
    addresses: addressFields.map((f) => f.value),
    accounts,
    protectedType: Boolean(fields.find((f) => f.key === DEVICE_TYPE)?.protected),
    protectedAddresses: addressFields.flatMap((f, index) => (f.protected ? [index] : [])),
  };
}

export function deviceFields(device: Device): CustomField[] {
  const fields: CustomField[] = [{ key: DEVICE_TYPE, value: device.type, protected: Boolean(device.protectedType) }];
  const addresses = device.addresses ?? [];
  const protectedAddresses = new Set(
    addresses.filter((_, index) => device.protectedAddresses?.includes(index)).map((address) => address.trim()),
  );
  addresses.forEach((address, index) => {
    if (!address.trim()) return;
    fields.push({
      key: `Passmanager.Address.${index + 1}`,
      value: address.trim(),
      protected: protectedAddresses.has(address.trim()),
    });
  });
  device.accounts.forEach((user, index) => {
    const add = (name: string, value?: string) => {
      if (!value) return;
      const key = `Passmanager.Access.${index + 1}.${name}`;
      fields.push({
        key,
        value,
        protected:
          isDeviceSecret(key) ||
          Boolean(user.protectedFields?.includes(name)) ||
          (name === "Address" && protectedAddresses.has(value)),
      });
    };
    add("Protocol", user.protocol);
    add("Port", user.port);
    if (index > 0) {
      add("Username", user.username);
      add("Password", user.password);
    }
    add("PrivateKey", user.privateKey);
    add("Passphrase", user.passphrase);
    add("Address", user.address?.trim());
    add("Role", user.role);
    add("Environment", user.environment);
    add("Totp", user.totp?.trim());
    add("RotateAt", user.rotateAt);
  });
  return fields;
}

export function hostError(host: string): string | undefined {
  if (!host.trim() || /[\s@/?#\\]/.test(host.trim()))
    return t("Укажите только IP-адрес или имя хоста без логина, пароля и пути");
}

export function addressesError(host: string, addresses: string[]): string | undefined {
  const seen = new Set([host.trim().toLowerCase()]);
  for (const address of addresses) {
    const invalid = hostError(address);
    if (invalid) return invalid;
    const value = address.trim().toLowerCase();
    if (seen.has(value)) return t("Адреса устройства должны различаться");
    seen.add(value);
  }
}

export function totpError(secret: string): string | undefined {
  const value = secret.trim();
  if (value && !value.toLowerCase().startsWith("otpauth://") && !/^[A-Za-z2-7\s-]+$/.test(value))
    return t("Введите otpauth://-ссылку или секрет в формате Base32 (A–Z, 2–7)");
}

export function accountError(account: Account, addresses?: string[]): string | undefined {
  if (!account.username.trim()) return t("Укажите логин");
  if (!account.port || !/^\d{1,5}$/.test(account.port) || Number(account.port) < 1 || Number(account.port) > 65535)
    return t("Укажите порт от 1 до 65535");
  if (account.keyError) return account.keyError;
  if (!account.password && !account.privateKey)
    return account.protocol === "SSH"
      ? t("Введите пароль или добавьте приватный SSH-ключ")
      : t("Введите пароль пользователя");
  if (account.passphrase && !account.privateKey) return t("Парольная фраза требует SSH-ключа");
  if (account.address && addresses && !addresses.includes(account.address))
    return t("Выберите адрес из списка адресов устройства");
  if (account.totp) {
    const invalid = totpError(account.totp);
    if (invalid) return invalid;
  }
  if (account.rotateAt) {
    const date = new Date(account.rotateAt);
    if (
      !/^\d{4}-\d{2}-\d{2}$/.test(account.rotateAt) ||
      !Number.isFinite(date.getTime()) ||
      date.toISOString().slice(0, 10) !== account.rotateAt
    )
      return t("Укажите дату ротации в формате ГГГГ-ММ-ДД");
  }
}

export const KEY_LIMIT = 128 * 1024;
export function importError(value: string): string | undefined {
  if (new TextEncoder().encode(value).length > KEY_LIMIT) return t("Размер ключа превышает 128 КиБ");
  if (value.includes("\0") || value.includes("\uFFFD")) return t("Нужен текстовый ключ в UTF-8");
  if (
    !/^-----BEGIN ((?:[A-Z0-9]+ )*PRIVATE KEY)-----\r?\n[\s\S]+\r?\n-----END \1-----$/.test(value.trim()) &&
    !/^PuTTY-User-Key-File-[23]: .+\r?\n[\s\S]+Private-Lines: \d+/.test(value.trim())
  ) {
    return t("Выберите приватный ключ OpenSSH, PEM или PuTTY. Публичный .pub не подходит.");
  }
}

export function accessLabel(user: Account) {
  if (!user.privateKey) return user.password ? t("Пароль") : t("Нет пароля или ключа");
  return user.password ? t("Пароль и ключ") : t("SSH-ключ");
}
