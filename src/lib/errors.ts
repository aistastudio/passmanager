import { biometricLabel } from "./biometrics";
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
      return biometricLabel("Запрос Touch ID отменён. Введите мастер-пароль.");
    case "touch_id_unavailable":
      return biometricLabel("Touch ID недоступен. Введите мастер-пароль.");
    case "touch_id_invalidated":
      return biometricLabel("Привязка Touch ID недействительна. Введите мастер-пароль и настройте Touch ID заново.");
    case "wrong_password":
      return biometricLabel("Пароль базы изменился. Введите мастер-пароль и настройте Touch ID заново.");
    default:
      return biometricLabel("Не удалось выполнить проверку Touch ID. Введите мастер-пароль.");
  }
}
