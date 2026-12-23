import { backendMessage } from "../../i18n/messages";
import { en, messageKey, t } from "../i18n";

const created = messageKey("Аккаунт создан. Войдите с новым паролем. ");

function translate(value: string) {
  return Object.prototype.hasOwnProperty.call(en, value) ? t(value as keyof typeof en) : backendMessage(value);
}

export function accountMessage(value: string) {
  return value.startsWith(created) ? t(created) + translate(value.slice(created.length)) : translate(value);
}
