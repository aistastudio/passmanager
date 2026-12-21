import { SEED_PHRASE_KEY } from "./types";

/**
 * Типы записей: каждый тип задаёт набор полей, которые показываются в редакторе.
 * Поля хранятся как обычные пользовательские поля KDBX с фиксированными ключами,
 * поэтому остаются видимыми в KeePassXC и KeePass.
 */
export type EntryKind = "login" | "card" | "address" | "crypto" | "note" | "server";

export type TypedFieldFormat = "text" | "cardNumber" | "expiry" | "cvv" | "pin" | "seed";

export interface TypedField {
  /** Ключ поля в базе. */
  key: string;
  label: string;
  placeholder?: string;
  /** Значение всегда сохраняется защищённым. */
  protected?: boolean;
  multiline?: boolean;
  /** Поле занимает всю ширину формы. */
  wide?: boolean;
  format?: TypedFieldFormat;
}

export interface EntryKindDefinition {
  id: EntryKind;
  label: string;
  description: string;
  fields: TypedField[];
}

const CARD_FIELDS: TypedField[] = [
  {
    key: "Card number",
    label: "Номер карты",
    placeholder: "4276 3800 0000 0000",
    protected: true,
    format: "cardNumber",
    wide: true,
  },
  { key: "Expiry", label: "Срок действия", placeholder: "MM/YY", format: "expiry" },
  { key: "CVV", label: "CVV", placeholder: "123", protected: true, format: "cvv" },
  { key: "Cardholder", label: "Имя владельца", placeholder: "IVAN IVANOV" },
  { key: "Bank", label: "Банк", placeholder: "Т-Банк" },
  { key: "PIN", label: "PIN", placeholder: "1234", protected: true, format: "pin" },
];

const ADDRESS_FIELDS: TypedField[] = [
  { key: "Full name", label: "Имя и фамилия", placeholder: "Иван Иванов", wide: true },
  { key: "Address line 1", label: "Адрес, строка 1", placeholder: "ул. Тверская, д. 1", wide: true },
  { key: "Address line 2", label: "Адрес, строка 2", placeholder: "кв. 10", wide: true },
  { key: "City", label: "Город", placeholder: "Москва" },
  { key: "State/Region", label: "Область / штат", placeholder: "Московская область" },
  { key: "Postal code", label: "Почтовый индекс", placeholder: "125009" },
  { key: "Country", label: "Страна", placeholder: "Россия" },
  { key: "Phone", label: "Телефон", placeholder: "+7 900 000-00-00" },
];

const CRYPTO_FIELDS: TypedField[] = [
  {
    key: SEED_PHRASE_KEY,
    label: "Seed-фраза",
    placeholder: "witch collapse practice feed shame open despair creek road again ice least",
    protected: true,
    multiline: true,
    format: "seed",
    wide: true,
  },
  {
    key: "Wallet address",
    label: "Адрес кошелька",
    placeholder: "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
    wide: true,
  },
  { key: "Derivation path", label: "Путь деривации", placeholder: "m/44'/501'/0'/0'" },
];

export const KIND_FIELDS: Record<EntryKind, TypedField[]> = {
  login: [],
  server: [],
  card: CARD_FIELDS,
  address: ADDRESS_FIELDS,
  crypto: CRYPTO_FIELDS,
  note: [],
};

export const ENTRY_KINDS: EntryKindDefinition[] = [
  { id: "login", label: "Логин", description: "Сайт, логин, пароль, TOTP", fields: [] },
  { id: "server", label: "Сервер / сеть", description: "Пользователи и SSH-ключи", fields: [] },
  { id: "card", label: "Карта", description: "Номер, срок, CVV, PIN", fields: CARD_FIELDS },
  { id: "address", label: "Адрес", description: "Данные для биллинга", fields: ADDRESS_FIELDS },
  { id: "crypto", label: "Кошелёк", description: "Seed-фраза и адрес", fields: CRYPTO_FIELDS },
  { id: "note", label: "Заметка", description: "Только текст", fields: [] },
];

/** Все поля типизированных записей. */
export const TYPED_FIELDS: TypedField[] = [...CARD_FIELDS, ...ADDRESS_FIELDS, ...CRYPTO_FIELDS];

const TYPED_KEYS = new Set(TYPED_FIELDS.map((field) => field.key));

export function isTypedFieldKey(key: string): boolean {
  return TYPED_KEYS.has(key);
}

export function fieldByKey(key: string): TypedField | undefined {
  return TYPED_FIELDS.find((field) => field.key === key);
}

export function fieldsForKind(kind: EntryKind): TypedField[] {
  return KIND_FIELDS[kind];
}

/** К какой группе относится поле: card, address, crypto или null. */
export function groupOfKey(key: string): EntryKind | null {
  for (const kind of ["card", "address", "crypto"] as const) {
    if (KIND_FIELDS[kind].some((field) => field.key === key)) return kind;
  }
  return null;
}

export function isEntryKind(value: string | null | undefined): value is EntryKind {
  return (
    value === "server" ||
    value === "login" ||
    value === "card" ||
    value === "address" ||
    value === "crypto" ||
    value === "note"
  );
}

/** Приводит значение к каноническому виду: номер карты по 4 цифры, срок MM/YY, seed в нижнем регистре. */
export function normalizeTypedValue(field: TypedField, raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";

  switch (field.format) {
    case "cardNumber":
      return formatCardNumber(trimmed);
    case "expiry": {
      const digits = trimmed.replace(/\D/g, "");
      if (digits.length === 4 || digits.length === 6) {
        return `${digits.slice(0, 2)}/${digits.slice(-2)}`;
      }
      return trimmed;
    }
    case "cvv":
    case "pin":
      return trimmed.replace(/\D/g, "");
    case "seed":
      return trimmed.split(/\s+/).filter(Boolean).join(" ").toLowerCase();
    default:
      return trimmed;
  }
}

/** Проверяет значение поля; пустое значение ошибкой не считается. */
export function validateTypedValue(field: TypedField, value: string): string | null {
  if (!value) return null;

  switch (field.format) {
    case "cardNumber": {
      const digits = value.replace(/\D/g, "");
      return digits.length >= 13 && digits.length <= 19 ? null : "Номер карты должен содержать от 13 до 19 цифр";
    }
    case "expiry":
      return /^(0[1-9]|1[0-2])\/\d{2}$/.test(value) ? null : "Срок действия указывается в формате MM/YY";
    case "cvv":
      return /^\d{3,4}$/.test(value) ? null : "CVV — это 3 или 4 цифры";
    case "pin":
      return /^\d{4,8}$/.test(value) ? null : "PIN — от 4 до 8 цифр";
    case "seed": {
      const words = value.split(/\s+/).filter(Boolean).length;
      return [12, 15, 18, 21, 24].includes(words) ? null : "Seed-фраза обычно состоит из 12, 15, 18, 21 или 24 слов";
    }
    default:
      return null;
  }
}

export function formatCardNumber(value: string): string {
  const digits = value.replace(/\D/g, "");
  return digits.replace(/(\d{4})(?=\d)/g, "$1 ").trim();
}

/** Маска номера карты: видны только последние 4 цифры. */
export function maskCardNumber(value: string): string {
  const digits = value.replace(/\D/g, "");
  if (digits.length <= 4) return "•".repeat(digits.length);
  const hidden = "•".repeat(digits.length - 4);
  return `${hidden}${digits.slice(-4)}`.replace(/(.{4})(?=.)/g, "$1 ").trim();
}

/** Адрес одной строкой для копирования в форму оплаты. */
export function formatAddress(values: Record<string, string>): string {
  const lines = [
    values["Full name"],
    values["Address line 1"],
    values["Address line 2"],
    [values["City"], values["State/Region"], values["Postal code"]].filter(Boolean).join(", "),
    values["Country"],
    values["Phone"],
  ];
  return lines.filter(Boolean).join("\n");
}
