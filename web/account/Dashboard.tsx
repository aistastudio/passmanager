import { accountMessage } from "./message";
import { locale } from "../../i18n/language";
import { t, messageKey } from "../i18n";
import { useState } from "react";
import { Cloud, FolderLock, Laptop, Monitor, ClipboardCopy, RefreshCw, Plus, ChevronUp } from "lucide-react";
import { SecurityForm } from "./SecurityForm";
import type { Overview, SecurityAction } from "./api";

const date = (text: string) => {
  const parsed = new Date(text);
  return Number.isNaN(parsed.getTime())
    ? t("неизвестно")
    : parsed.toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" });
};
const size = (n: number) =>
  n < 1024 ? n + t(" Б") : n < 1048576 ? (n / 1024).toFixed(1) + t(" КиБ") : (n / 1048576).toFixed(1) + t(" МиБ");
const count = (n: number, limit: number) => (limit > 0 ? n + t(" из ") + limit : n);

interface DashboardProps {
  account: Overview;
  restored: boolean;
  onUpdated: (data: Overview) => void;
  onSignedOut: () => void;
  onRefresh: () => void;
}

export function Dashboard({ account, restored, onUpdated, onSignedOut, onRefresh }: DashboardProps) {
  const [pending, setPending] = useState<{ action: SecurityAction; title: () => string } | null>(null);
  const [message, setMessage] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [showSetup, setShowSetup] = useState(false);
  const firstDevice = !account.devices.length;
  async function copyAddress() {
    try {
      await navigator.clipboard.writeText(location.origin);
      setCopyStatus(messageKey("Адрес скопирован"));
    } catch {
      setCopyStatus(messageKey("Выделите адрес и скопируйте вручную."));
    }
  }
  return (
    <div className="dashboard wrap">
      <div className="platform">
        <Cloud size={18} /> {t("Личный кабинет")}
      </div>
      <h1>{account.email}</h1>
      <p>{t("Содержимое баз доступно только в приложении Passmanager.")}</p>
      <div className="actions account-actions">
        {!firstDevice && (
          <button type="button" className="btn primary" aria-expanded={showSetup} onClick={() => setShowSetup(!showSetup)}>
            {showSetup ? <ChevronUp size={16} aria-hidden /> : <Plus size={16} aria-hidden />}
            {showSetup ? t("Скрыть инструкцию") : t("Подключить ещё один компьютер")}
          </button>
        )}
        <button type="button" className="btn quiet" disabled={Boolean(pending)} onClick={onRefresh}>
          <RefreshCw size={15} aria-hidden /> {t("Обновить списки")}
        </button>
      </div>
      {(firstDevice || showSetup) && (
        <div className="setup">
          <h2>{firstDevice ? t("Подключите первый компьютер") : t("Подключение к облаку")}</h2>
          <ol>
            <li>{t("Откройте «Облако» в приложении и сверьте адрес сервера с указанным ниже.")}</li>
            <li>{t("Если адрес отличается, выберите «Собственный сервер» и вставьте адрес из кабинета.")}</li>
            <li>{t("Войдите с этой почтой и паролем аккаунта.")}</li>
            <li>
              {account.vaults.length
                ? t("Выберите базу и нажмите «Скачать в новый файл».")
                : t("Привяжите базу для синхронизации.")}
            </li>
          </ol>
          <div className="copy-address">
            <input
              aria-label={t("Адрес облачного сервера")}
              readOnly
              value={location.origin}
              onFocus={(event) => event.currentTarget.select()}
            />
            <button type="button" className="btn quiet" onClick={() => void copyAddress()}>
              <ClipboardCopy size={17} aria-hidden /> {t("Скопировать")}
            </button>
          </div>
          {copyStatus && <p role="status">{accountMessage(copyStatus)}</p>}
        </div>
      )}
      {restored && Boolean(account.devices.length + account.vaults.length) && (
        <p className="tip">
          {t("После обновления страницы названия скрыты. Повторный вход или подтверждение операции расшифрует их.")}
        </p>
      )}
      {message && (
        <p className="tip" role="status">
          {accountMessage(message)}
        </p>
      )}
      {pending && (
        <SecurityForm
          email={account.email}
          action={pending.action}
          title={pending.title()}
          onCancel={() => setPending(null)}
          onSignedOut={onSignedOut}
          onRefresh={onRefresh}
          onUpdated={(data) => {
            setPending(null);
            setMessage(pending.action.type === "revokeDevices" ? messageKey("Все устройства отозваны.") : messageKey("Устройство отозвано."));
            onUpdated(data);
          }}
        />
      )}
      <div className="lists">
        <section>
          <h2>
            <FolderLock />
            {t("Базы")} <span>{count(account.vaults.length, account.maxVaults)}</span>
          </h2>
          {!account.vaults.length && <p>{t("Привяжите базу в разделе «Облако» приложения.")}</p>}
          {account.vaults.map((v, i) => (
            <div className="row" key={i}>
              <strong>{v.name || t("База ") + (i + 1)}</strong>
              <small>
                {size(v.size)} {t("· Версия")} {v.revision} {t("· Обновлено")} {date(v.updated)}
              </small>
            </div>
          ))}
        </section>
        <section>
          <h2>
            <Laptop />
            {t("Устройства")} <span>{count(account.devices.length, account.maxDevices)}</span>
          </h2>
          {!account.devices.length && <p>{t("Войдите в аккаунт из настольного приложения.")}</p>}
          {account.devices.map((d, i) => (
            <div className="row device-row" key={d.id}>
              <div>
                <strong>{d.name || t("Устройство ") + (i + 1)}</strong>
                <small>
                  <Monitor size={14} aria-hidden />
                  {d.platform || t("Компьютер")}
                </small>
                <small>{t("Последняя активность ·")} {date(d.seen)}</small>
              </div>
              <button
                type="button"
                className="btn quiet"
                disabled={Boolean(pending)}
                aria-label={t("Отозвать устройство {0}", d.name || i + 1)}
                onClick={() => {
                  setMessage("");
                  setPending({
                    action: { type: "revokeDevice", id: d.id },
                    title: () => t("Отозвать «{0}»?", d.name || t("Устройство ") + (i + 1)),
                  });
                }}
              >
                {t("Отозвать")}
              </button>
            </div>
          ))}
          {account.devices.length > 0 && (
            <button
              className="btn quiet"
              disabled={Boolean(pending)}
              onClick={() => {
                setMessage("");
                setPending({ action: { type: "revokeDevices" }, title: () => t("Отозвать все устройства?") });
              }}
            >
              {t("Отозвать все устройства")}
            </button>
          )}
        </section>
      </div>
      <section className="account-security">
        <h2>{t("Последние входы")}</h2>
        <p>{t("До 10 последних входов с правильным паролем. Доступ из приложения зависит от лимита устройств.")}</p>
        {account.logins.length === 0 && <p>{t("История пока пуста.")}</p>}
        {account.logins.map((login, index) => (
          <div className="row" key={index}>
            <strong>{login.type === "app" ? t("Приложение") : t("Личный кабинет")}</strong>
            <small>
              <time dateTime={login.date}>{date(login.date)}</time>
            </small>
          </div>
        ))}
      </section>
      <section className="account-security">
        <h2>{t("Веб-сессии")}</h2>
        <p>{t("Если входили в кабинет на чужом компьютере, завершите все веб-сессии.")}</p>
        <button
          className="btn quiet"
          disabled={Boolean(pending)}
          onClick={() => {
            setMessage("");
            setPending({ action: { type: "logoutAll" }, title: () => t("Завершить все веб-сессии?") });
          }}
        >
          {t("Завершить все веб-сессии")}
        </button>
      </section>
    </div>
  );
}
