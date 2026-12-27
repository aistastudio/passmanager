import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { translator } from "../../i18n/language";

export type BrowserStatus = { enabled: boolean; paired: number; cleanup: boolean };

type BrowserChoice = { id: string; title: string; username: string; vault: string; path: string; group: string };

export type BrowserRequest = { id: string; secondsLeft: number } & (
  | { action: "pair"; origin: null; choices: [] }
  | { action: "login" | "totp"; origin: string; choices: BrowserChoice[] }
);

export const browserAccess = {
  available: () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window,
  status: () => invoke<BrowserStatus>("browser_status"),
  enable: (enabled: boolean) => invoke<BrowserStatus>("browser_enable", { enabled }),
  revoke: () => invoke<BrowserStatus>("browser_revoke"),
  pending: () => invoke<BrowserRequest | null>("browser_pending"),
  respond: (id: string, choice: string | null, code: string | null) =>
    invoke<void>("browser_respond", { id, choice, code }),
  onChange: (callback: () => void) => listen("browser-request", callback),
};

export const browserText = translator({
  "Доступ из браузера": "Browser access",
  "Локальная связь с расширением Passmanager для Chrome, Edge и Brave. Изменения вступают в силу сразу.":
    "Connects the Passmanager extension for Chrome, Edge and Brave to this app on your computer. Changes take effect immediately.",
  "Включить доступ": "Enable browser access",
  "Отключить доступ": "Disable browser access",
  "Повторить удаление": "Retry removal",
  "Доступ из браузера выключен. Требуется завершить удаление настроек связи.":
    "Browser access is off. Finish removing the browser registration.",
  "Связанных сеансов браузера: {0}": "Paired browser sessions: {0}",
  "Отозвать все связи": "Revoke all pairings",
  "Загружаем настройки доступа…": "Loading browser access settings…",
  "Не удалось загрузить настройки доступа из браузера.": "Could not load browser access settings.",
  "Не удалось изменить доступ из браузера.": "Could not change browser access.",
  "Связать расширение Passmanager": "Pair the Passmanager extension",
  "Введите код из шести символов, который показан в открытом вами расширении Passmanager.":
    "Enter the six-character code shown in the Passmanager extension you opened.",
  "Код связывания": "Pairing code",
  "Подтвердить связь": "Confirm pairing",
  "Код не совпал или срок запроса истёк. Начните связывание заново в расширении.":
    "The code did not match or the request expired. Start pairing again in the extension.",
  "Заполнить логин и пароль": "Fill username and password",
  "Заполнить одноразовый код (TOTP)": "Fill one-time code (TOTP)",
  "Выберите запись для этого сайта.": "Choose an entry for this site.",
  "Запись": "Entry",
  "Без названия": "Untitled",
  "Разблокируйте базу, чтобы продолжить.": "Unlock a vault to continue.",
  "В открытых базах нет подходящих записей.": "No matching entries in the unlocked vaults.",
  "Просмотреть запрос": "Review request",
  "Отклонить": "Deny",
  "Разрешить заполнение": "Allow fill",
  "Не удалось обработать запрос. Повторите действие в расширении.":
    "Could not process the request. Try the action again in the extension.",
  "Скрыть сообщение": "Dismiss message",
});
