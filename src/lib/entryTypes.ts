import { getLanguage } from "../../i18n/language";
import { t } from "../i18n";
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
    get label() { return t("Номер карты"); },
    placeholder: "4276 3800 0000 0000",
    protected: true,
    format: "cardNumber",
    wide: true,
  },
  { key: "Expiry", get label() { return t("Срок действия"); }, placeholder: "MM/YY", format: "expiry" },
  { key: "CVV", label: "CVV", placeholder: "123", protected: true, format: "cvv" },
  { key: "Cardholder", get label() { return t("Имя владельца"); }, placeholder: "IVAN IVANOV" },
  { key: "Bank", get label() { return t("Банк"); }, get placeholder() { return t("Т-Банк"); } },
  { key: "PIN", label: "PIN", placeholder: "1234", protected: true, format: "pin" },
];

const ADDRESS_FIELDS: TypedField[] = [
  { key: "Full name", get label() { return t("Имя и фамилия"); }, get placeholder() { return t("Иван Иванов"); }, wide: true },
  { key: "Address line 1", get label() { return t("Адрес, строка 1"); }, get placeholder() { return t("ул. Тверская, д. 1"); }, wide: true },
  { key: "Address line 2", get label() { return t("Адрес, строка 2"); }, get placeholder() { return t("кв. 10"); }, wide: true },
  { key: "City", get label() { return t("Город"); }, get placeholder() { return t("Москва"); } },
  { key: "State/Region", get label() { return t("Область / штат"); }, get placeholder() { return t("Московская область"); } },
  { key: "Postal code", get label() { return t("Почтовый индекс"); }, placeholder: "125009" },
  { key: "Country", get label() { return t("Страна"); }, get placeholder() { return t("Россия"); } },
  { key: "Phone", get label() { return t("Телефон"); }, placeholder: "+7 900 000-00-00" },
];

const CRYPTO_FIELDS: TypedField[] = [
  {
    key: SEED_PHRASE_KEY,
    get label() { return t("Seed-фраза"); },
    placeholder: "witch collapse practice feed shame open despair creek road again ice least",
    protected: true,
    multiline: true,
    format: "seed",
    wide: true,
  },
  {
    key: "Wallet address",
    get label() { return t("Адрес кошелька"); },
    placeholder: "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
    wide: true,
  },
  { key: "Derivation path", get label() { return t("Путь деривации"); }, placeholder: "m/44'/501'/0'/0'" },
];

export const KIND_FIELDS: Record<EntryKind, TypedField[]> = {
  login: [],
  server: [],
  card: CARD_FIELDS,
  address: ADDRESS_FIELDS,
  crypto: CRYPTO_FIELDS,
  note: [],
};

export function loginKindLabel() {
  return getLanguage() === "en" ? "Login" : t("Логин");
}

export const ENTRY_KINDS: EntryKindDefinition[] = [
  { id: "login", get label() { return loginKindLabel(); }, get description() { return t("Сайт, логин, пароль, TOTP"); }, fields: [] },
  { id: "server", get label() { return t("Сервер / сеть"); }, get description() { return t("Пользователи и SSH-ключи"); }, fields: [] },
  { id: "card", get label() { return t("Карта"); }, get description() { return t("Номер, срок, CVV, PIN"); }, fields: CARD_FIELDS },
  { id: "address", get label() { return t("Адрес"); }, get description() { return t("Данные для биллинга"); }, fields: ADDRESS_FIELDS },
  { id: "crypto", get label() { return t("Кошелёк"); }, get description() { return t("Seed-фраза и адрес"); }, fields: CRYPTO_FIELDS },
  { id: "note", get label() { return t("Заметка"); }, get description() { return t("Только текст"); }, fields: [] },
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
      return digits.length >= 13 && digits.length <= 19 ? null : t("Номер карты должен содержать от 13 до 19 цифр");
    }
    case "expiry":
      return /^(0[1-9]|1[0-2])\/\d{2}$/.test(value) ? null : t("Срок действия указывается в формате MM/YY");
    case "cvv":
      return /^\d{3,4}$/.test(value) ? null : t("CVV — это 3 или 4 цифры");
    case "pin":
      return /^\d{4,8}$/.test(value) ? null : t("PIN — от 4 до 8 цифр");
    case "seed": {
      const words = value.split(/\s+/).filter(Boolean).length;
      return [12, 15, 18, 21, 24].includes(words) ? null : t("Seed-фраза обычно состоит из 12, 15, 18, 21 или 24 слов");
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
