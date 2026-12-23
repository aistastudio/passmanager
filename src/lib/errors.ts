import { isAppError } from "./format";

/** Текст ошибки для показа пользователю. */
export function errorMessage(cause: unknown): string {
  if (isAppError(cause)) return cause.message;
  if (cause instanceof Error) return cause.message;
  if (typeof cause === "string") return cause;
  return "Неизвестная ошибка";
}

export function touchIdUnlockMessage(cause: unknown): string {
  const code = isAppError(cause) ? cause.code : null;
  switch (code) {
    case "touch_id_cancelled":
      return "Запрос Touch ID отменён. Введите мастер-пароль.";
    case "touch_id_unavailable":
      return "Touch ID недоступен. Введите мастер-пароль.";
    case "touch_id_invalidated":
      return "Привязка Touch ID недействительна. Введите мастер-пароль и настройте Touch ID заново.";
    case "wrong_password":
      return "Пароль базы изменился. Введите мастер-пароль и настройте Touch ID заново.";
    default:
      return "Не удалось выполнить проверку Touch ID. Введите мастер-пароль.";
  }
}
