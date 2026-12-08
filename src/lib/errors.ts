import { isAppError } from "./format";

/** Текст ошибки для показа пользователю. */
export function errorMessage(cause: unknown): string {
  if (isAppError(cause)) return cause.message;
  if (cause instanceof Error) return cause.message;
  if (typeof cause === "string") return cause;
  return "Неизвестная ошибка";
}
