import { backendMessage } from "../../i18n/messages";
import { t } from "../i18n";
import { isAppError } from "./format";

/** Текст ошибки для показа пользователю. */
export function errorMessage(cause: unknown): string {
  if (isAppError(cause)) return backendMessage(cause.message);
  if (cause instanceof Error) return backendMessage(cause.message);
  if (typeof cause === "string") return backendMessage(cause);
  return t("Неизвестная ошибка");
}

export function touchIdUnlockMessage(cause: unknown): string {
  const code = isAppError(cause) ? cause.code : null;
  switch (code) {
    case "touch_id_cancelled":
      return t("Запрос Touch ID отменён. Введите мастер-пароль.");
    case "touch_id_unavailable":
      return t("Touch ID недоступен. Введите мастер-пароль.");
    case "touch_id_invalidated":
      return t("Привязка Touch ID недействительна. Введите мастер-пароль и настройте Touch ID заново.");
    case "wrong_password":
      return t("Пароль базы изменился. Введите мастер-пароль и настройте Touch ID заново.");
    default:
      return t("Не удалось выполнить проверку Touch ID. Введите мастер-пароль.");
  }
}
