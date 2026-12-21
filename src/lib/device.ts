import type { CustomField } from "./types";

export const DEVICE_TYPES = [
  "Сервер",
  "Маршрутизатор",
  "Коммутатор",
  "Точка доступа",
  "Межсетевой экран",
  "Хранилище",
  "Другое",
];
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
  /** Ошибка импорта только в черновике, в KDBX не записывается. */
  keyError?: string;
}

export interface Device {
  type: string;
  accounts: Account[];
}

export function newAccount(username = "", password = ""): Account {
  return { id: crypto.randomUUID(), username, password, protocol: "SSH", port: "22", privateKey: "", passphrase: "" };
}

const DEVICE_TYPE = "Passmanager.DeviceType";
const ACCESS = /^Passmanager\.Access\.([1-9]\d*)\.(Username|Password|Protocol|Port|PrivateKey|Passphrase)$/;

export function isDeviceField(key: string) {
  return key === DEVICE_TYPE || ACCESS.test(key);
}

export function isDeviceSecret(key: string) {
  return /^Passmanager\.Access\.\d+\.(Password|PrivateKey|Passphrase)$/i.test(key);
}

// Основная учётная запись остаётся доступной обычным клиентам KeePass.
// Номера служат только для группировки полей внутри одной версии записи.
export function readDevice(username: string, password: string, fields: CustomField[]): Device {
  const values = new Map(fields.map((f) => [f.key, f.value]));
  const numbers = new Set(["1"]);
  for (const field of fields) {
    const match = ACCESS.exec(field.key);
    if (match) numbers.add(match[1]);
  }
  const accounts = [...numbers]
    .sort((a, b) => Number(a) - Number(b))
    .map((n) => {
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
      };
    });
  return { type: values.get(DEVICE_TYPE) || DEVICE_TYPES[0], accounts };
}

export function deviceFields(device: Device): CustomField[] {
  const fields: CustomField[] = [{ key: DEVICE_TYPE, value: device.type, protected: false }];
  device.accounts.forEach((user, index) => {
    const add = (name: string, value: string) => {
      if (!value) return;
      const key = `Passmanager.Access.${index + 1}.${name}`;
      fields.push({ key, value, protected: isDeviceSecret(key) });
    };
    add("Protocol", user.protocol);
    add("Port", user.port);
    if (index > 0) {
      add("Username", user.username);
      add("Password", user.password);
    }
    add("PrivateKey", user.privateKey);
    add("Passphrase", user.passphrase);
  });
  return fields;
}

export function accountError(account: Account): string | undefined {
  if (!account.username.trim()) return "Укажите логин";
  if (!account.port || !/^\d{1,5}$/.test(account.port) || Number(account.port) < 1 || Number(account.port) > 65535)
    return "Укажите порт от 1 до 65535";
  if (account.keyError) return account.keyError;
  if (!account.password && !account.privateKey)
    return account.protocol === "SSH"
      ? "Введите пароль или добавьте приватный SSH-ключ"
      : "Введите пароль пользователя";
  if (account.passphrase && !account.privateKey) return "Парольная фраза требует SSH-ключа";
}

export const KEY_LIMIT = 128 * 1024;
export function importError(value: string): string | undefined {
  if (new TextEncoder().encode(value).length > KEY_LIMIT) return "Размер ключа превышает 128 КиБ";
  if (value.includes("\0") || value.includes("\uFFFD")) return "Нужен текстовый ключ в UTF-8";
  if (
    !/^-----BEGIN ((?:[A-Z0-9]+ )*PRIVATE KEY)-----\r?\n[\s\S]+\r?\n-----END \1-----$/.test(value.trim()) &&
    !/^PuTTY-User-Key-File-[23]: .+\r?\n[\s\S]+Private-Lines: \d+/.test(value.trim())
  ) {
    return "Выберите приватный ключ OpenSSH, PEM или PuTTY. Публичный .pub не подходит.";
  }
}

export function accessLabel(user: Account) {
  if (!user.privateKey) return user.password ? "Пароль" : "Нет пароля или ключа";
  return user.password ? "Пароль и ключ" : "SSH-ключ";
}
