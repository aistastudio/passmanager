import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { translator } from "../../i18n/language";

export type BrowserStatus = {
  enabled: boolean;
  paired: number;
  cleanup: boolean;
  repair?: boolean;
  storageUnavailable?: boolean;
  devices?: { id: string; client: string | null; persistent: boolean; lastUsed: number }[];
  grants?: { id: string; deviceId: string; title?: string; username?: string; origin: string; vault: string; action: "login" | "totp" | "entries"; part?: "username" | "password" | null }[];
};

type BrowserChoice = { id: string; title: string; username: string; vault: string; path: string; group: string };

export type BrowserRequest = { id: string; secondsLeft: number; vaultId?: string | null } & (
  | { action: "pair"; client?: string | null; origin: null; choices: [] }
  | { action: "login" | "totp" | "entries" | "create"; part?: "username" | "password" | null; fillAfterCreate?: boolean; targeted?: boolean; origin: string; choices: BrowserChoice[] }
);

export const browserAccess = {
  available: () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window,
  status: () => invoke<BrowserStatus>("browser_status"),
  enable: (enabled: boolean) => invoke<BrowserStatus>("browser_enable", { enabled }),
  revoke: () => invoke<BrowserStatus>("browser_revoke"),
  revokeDevice: (id: string) => invoke<BrowserStatus>("browser_revoke_device", { id }),
  revokeGrant: (id: string) => invoke<BrowserStatus>("browser_revoke_grant", { id }),
  pending: () => invoke<BrowserRequest | null>("browser_pending"),
  respond: (id: string, choice: string | null, code: string | null, remember = false) =>
    invoke<void>("browser_respond", { id, choice, code, remember }),
  onChange: (callback: () => void) => listen("browser-request", callback),
};

export const browserText = translator({
  "Доступ из браузера": "Browser access",
  "Локальная связь с расширением Passmanager для Chrome, Edge и Brave. Связанное расширение видит названия баз и состояние блокировки.":
    "Connects the Passmanager extension for Chrome, Edge and Brave to this app on your computer. The paired extension can see vault names and lock status.",
  "Включить доступ": "Enable browser access",
  "Восстановить доступ": "Restore browser access",
  "Удалить настройки связи": "Remove browser integration",
  "Браузер не подключён к этой копии Passmanager. Если вы переместили или переустановили приложение, восстановите доступ и проверьте связь в расширении.":
    "The browser is not connected to this copy of Passmanager. If you moved or reinstalled the app, restore browser access and check the connection in the extension.",
  "Отключить доступ": "Disable browser access",
  "Повторить удаление": "Retry removal",
  "Доступ из браузера выключен. Требуется завершить удаление настроек связи.":
    "Browser access is off. Finish removing the browser registration.",
  "Связанных сеансов браузера: {0}": "Paired browser sessions: {0}",
  "Отозвать все связи": "Revoke all pairings",
  "Загружаем настройки доступа…": "Loading browser access settings…",
  "Не удалось загрузить настройки доступа из браузера.": "Could not load browser access settings.",
  "Не удалось изменить доступ из браузера.": "Could not change browser access.",
  "Хранилище ключей недоступно. Проверьте сохранённые связи после разблокировки системы.": "Key storage unavailable. Check saved pairings after unlocking your system.",
  "До перезапуска": "Session only",
  "Повторить подключение": "Retry connection",
  "Постоянная связь": "Persistent pairing",
  "Последний запрос": "Last request",
  "Отключить браузер": "Disconnect browser",
  "Отозвать": "Revoke",
  "Логин и пароль": "Login and password",
  "Заполнить только логин": "Fill username only",
  "Заполнить только пароль": "Fill password only",
  "Показать записи в расширении": "Show entries in the extension",
  "Добавить запись для сайта": "Add an entry for this site",
  "Открыть редактор": "Open editor",
  "База «{0}»": "Vault “{0}”",
  "Сообщить расширению": "Notify extension",
  "Для этого сайта нет подходящих записей в выбранных открытых базах. Сообщить об этом расширению?": "No matching entries for this site in the selected unlocked vaults. Notify the extension?",
  "Разрешить показ": "Allow display",
  "После создания логин и пароль будут переданы этой странице. Отмена или смена вкладки прервёт заполнение.": "After creation, the username and password will be sent to this page. Cancelling or switching tabs stops the fill.",
  "Выберите группу и создайте запись. Данные не будут отправлены на страницу.": "Choose a group and create an entry. No data will be sent to the page.",
  "До блокировки расширение увидит названия, логины и наличие TOTP. Для этого сайта можно запомнить выбор аккаунта. Заполнение требует отдельного разрешения.": "Until lock, the extension can see titles, usernames and whether TOTP is available. You can remember an account for this site. Filling requires separate approval.",
  "Список записей": "Entry list",
  "Сохранить связь с {0} после перезапуска": "Keep {0} paired after restart",
  "Разрешения на заполнение и показ записей сбрасываются при блокировке.": "Fill and entry list permissions are cleared on lock.",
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
  "Разблокируйте базу «{0}», чтобы продолжить.": "Unlock “{0}” to continue.",
  "В выбранной базе нет подходящих записей. Отклоните запрос и смените базу в расширении.": "No matching entries in the selected vault. Deny this request and switch vaults in the extension.",
  "Не спрашивать снова до блокировки": "Don’t ask again until lock",
  "Только для этой записи, сайта и действия. Расширение не сохраняет пароли и коды.": "Only for this entry, site and action. The extension never stores passwords or codes.",
  "Просмотреть запрос": "Review request",
  "Отклонить": "Deny",
  "Разрешить заполнение": "Allow fill",
  "Не удалось обработать запрос. Повторите действие в расширении.":
    "Could not process the request. Try the action again in the extension.",
  "Скрыть сообщение": "Dismiss message",
});
