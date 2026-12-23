import { getLanguage } from "../../i18n/language";
import { t } from "../i18n";

const dateFormatter = (language: string) => new Intl.DateTimeFormat(language, {
  day: "numeric",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

const dates = { ru: dateFormatter("ru-RU"), en: dateFormatter("en-US") };

export function formatDate(seconds: number | null): string {
  if (seconds === null) return "—";
  return dates[getLanguage()].format(new Date(seconds * 1000));
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return t("{0} Б", bytes);
  if (bytes < 1024 * 1024) return t("{0} КБ", (bytes / 1024).toFixed(1));
  return t("{0} МБ", (bytes / (1024 * 1024)).toFixed(1));
}

/** Русское склонение: 1 запись, 2 записи, 5 записей. */
export function pluralize(count: number, forms: [string, string, string]): string {
  if (getLanguage() === "en") return Math.abs(count) === 1 ? forms[0] : forms[2];
  const mod100 = Math.abs(count) % 100;
  const mod10 = mod100 % 10;
  if (mod100 > 10 && mod100 < 20) return forms[2];
  if (mod10 > 1 && mod10 < 5) return forms[1];
  if (mod10 === 1) return forms[0];
  return forms[2];
}

export function groupPathLabel(path: string[], vaultName: string): string {
  return [vaultName, ...path].filter(Boolean).join(" / ");
}

/** Код TOTP группами по три цифры: 123 456. */
export function formatTotp(code: string): string {
  if (code.length === 6) return `${code.slice(0, 3)} ${code.slice(3)}`;
  return code;
}

export function isAppError(value: unknown): value is AppErrorShape {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    "message" in value &&
    typeof (value as { code: unknown }).code === "string" &&
    typeof (value as { message: unknown }).message === "string"
  );
}

interface AppErrorShape {
  code: string;
  message: string;
}
