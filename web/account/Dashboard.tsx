import { useState } from "react";
import { Cloud, FolderLock, Laptop, Monitor, ClipboardCopy, RefreshCw, Plus, ChevronUp } from "lucide-react";
import { SecurityForm } from "./SecurityForm";
import type { Overview, SecurityAction } from "./api";

const date = (text: string) => {
  const parsed = new Date(text);
  return Number.isNaN(parsed.getTime())
    ? "неизвестно"
    : parsed.toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" });
};
const size = (n: number) =>
  n < 1024 ? n + " Б" : n < 1048576 ? (n / 1024).toFixed(1) + " КиБ" : (n / 1048576).toFixed(1) + " МиБ";
const count = (n: number, limit: number) => (limit > 0 ? n + " из " + limit : n);

interface DashboardProps {
  account: Overview;
  restored: boolean;
  onUpdated: (data: Overview) => void;
  onSignedOut: () => void;
  onRefresh: () => void;
}

export function Dashboard({ account, restored, onUpdated, onSignedOut, onRefresh }: DashboardProps) {
  const [pending, setPending] = useState<{ action: SecurityAction; title: string } | null>(null);
  const [message, setMessage] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [showSetup, setShowSetup] = useState(false);
  const firstDevice = !account.devices.length;
  async function copyAddress() {
    try {
      await navigator.clipboard.writeText(location.origin);
      setCopyStatus("Адрес скопирован");
    } catch {
      setCopyStatus("Выделите адрес и скопируйте вручную.");
    }
  }
  return (
    <div className="dashboard wrap">
      <div className="platform">
        <Cloud size={18} /> Личный кабинет
      </div>
      <h1>{account.email}</h1>
      <p>Содержимое баз доступно только в приложении Passmanager.</p>
      <div className="actions account-actions">
        {!firstDevice && (
          <button type="button" className="btn primary" aria-expanded={showSetup} onClick={() => setShowSetup(!showSetup)}>
            {showSetup ? <ChevronUp size={16} aria-hidden /> : <Plus size={16} aria-hidden />}
            {showSetup ? "Скрыть инструкцию" : "Подключить ещё один компьютер"}
          </button>
        )}
        <button type="button" className="btn quiet" disabled={Boolean(pending)} onClick={onRefresh}>
          <RefreshCw size={15} aria-hidden /> Обновить списки
        </button>
      </div>
      {(firstDevice || showSetup) && (
        <div className="setup">
          <h2>{firstDevice ? "Подключите первый компьютер" : "Подключение к облаку"}</h2>
          <ol>
            <li>Откройте «Облако» в приложении и сверьте адрес сервера с указанным ниже.</li>
            <li>Если адрес отличается, выберите «Собственный сервер» и вставьте адрес из кабинета.</li>
            <li>Войдите с этой почтой и паролем аккаунта.</li>
            <li>
              {account.vaults.length
                ? "Выберите базу и нажмите «Скачать в новый файл»."
                : "Привяжите базу для синхронизации."}
            </li>
          </ol>
          <div className="copy-address">
            <input
              aria-label="Адрес облачного сервера"
              readOnly
              value={location.origin}
              onFocus={(event) => event.currentTarget.select()}
            />
            <button type="button" className="btn quiet" onClick={() => void copyAddress()}>
              <ClipboardCopy size={17} aria-hidden /> Скопировать
            </button>
          </div>
          {copyStatus && <p role="status">{copyStatus}</p>}
        </div>
      )}
      {restored && Boolean(account.devices.length + account.vaults.length) && (
        <p className="tip">
          После обновления страницы названия скрыты. Повторный вход или подтверждение операции расшифрует их.
        </p>
      )}
      {message && (
        <p className="tip" role="status">
          {message}
        </p>
      )}
      {pending && (
        <SecurityForm
          email={account.email}
          action={pending.action}
          title={pending.title}
          onCancel={() => setPending(null)}
          onSignedOut={onSignedOut}
          onRefresh={onRefresh}
          onUpdated={(data) => {
            setPending(null);
            setMessage(pending.action.type === "revokeDevices" ? "Все устройства отозваны." : "Устройство отозвано.");
            onUpdated(data);
          }}
        />
      )}
      <div className="lists">
        <section>
          <h2>
            <FolderLock />
            Базы <span>{count(account.vaults.length, account.maxVaults)}</span>
          </h2>
          {!account.vaults.length && <p>Привяжите базу в разделе «Облако» приложения.</p>}
          {account.vaults.map((v, i) => (
            <div className="row" key={i}>
              <strong>{v.name || "База " + (i + 1)}</strong>
              <small>
                {size(v.size)} · Версия {v.revision} · Обновлено {date(v.updated)}
              </small>
            </div>
          ))}
        </section>
        <section>
          <h2>
            <Laptop />
            Устройства <span>{count(account.devices.length, account.maxDevices)}</span>
          </h2>
          {!account.devices.length && <p>Войдите в аккаунт из настольного приложения.</p>}
          {account.devices.map((d, i) => (
            <div className="row device-row" key={d.id}>
              <div>
                <strong>{d.name || "Устройство " + (i + 1)}</strong>
                <small>
                  <Monitor size={14} aria-hidden />
                  {d.platform || "Компьютер"}
                </small>
                <small>Последняя активность · {date(d.seen)}</small>
              </div>
              <button
                type="button"
                className="btn quiet"
                disabled={Boolean(pending)}
                aria-label={`Отозвать устройство ${d.name || i + 1}`}
                onClick={() => {
                  setMessage("");
                  setPending({
                    action: { type: "revokeDevice", id: d.id },
                    title: `Отозвать «${d.name || "Устройство " + (i + 1)}»?`,
                  });
                }}
              >
                Отозвать
              </button>
            </div>
          ))}
          {account.devices.length > 0 && (
            <button
              className="btn quiet"
              disabled={Boolean(pending)}
              onClick={() => {
                setMessage("");
                setPending({ action: { type: "revokeDevices" }, title: "Отозвать все устройства?" });
              }}
            >
              Отозвать все устройства
            </button>
          )}
        </section>
      </div>
      <section className="account-security">
        <h2>Последние входы</h2>
        <p>До 10 последних входов с правильным паролем. Доступ из приложения зависит от лимита устройств.</p>
        {account.logins.length === 0 && <p>История пока пуста.</p>}
        {account.logins.map((login, index) => (
          <div className="row" key={index}>
            <strong>{login.type === "app" ? "Приложение" : "Личный кабинет"}</strong>
            <small>
              <time dateTime={login.date}>{date(login.date)}</time>
            </small>
          </div>
        ))}
      </section>
      <section className="account-security">
        <h2>Веб-сессии</h2>
        <p>Если входили в кабинет на чужом компьютере, завершите все веб-сессии.</p>
        <button
          className="btn quiet"
          disabled={Boolean(pending)}
          onClick={() => {
            setMessage("");
            setPending({ action: { type: "logoutAll" }, title: "Завершить все веб-сессии?" });
          }}
        >
          Завершить все веб-сессии
        </button>
      </section>
    </div>
  );
}
