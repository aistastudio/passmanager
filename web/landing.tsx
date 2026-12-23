import { getLanguage } from "../i18n/language";
import { useLanguage, LanguageSelect } from "../i18n/LanguageSelect";
import { t } from "./i18n";
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowDown,
  ArrowRight,
  Globe,
  Server,
  CreditCard,
  Mail,
  Cloud,
  LockKeyhole,
  ChevronDown,
  Fingerprint,
  CircleCheck,
  FolderLock,
  Laptop,
  Eye,
  EyeOff,
} from "lucide-react";
import { Engraving } from "../design/Identity";
import { Brand } from "./Brand";
import { accountAvailability, type AccountAvailability } from "./account/api";
import { AvailabilityNotice, SignupLink } from "./account/Availability";

const examples = [
  {
    icon: Mail,
    get title() { return t("Рабочая почта"); },
    detail: "alex@example.com",
    get kind() { return getLanguage() === "en" ? "Login" : t("Логин"); },
    secret: "demo-password",
    get extra() { return t("Код TOTP"); },
    value: "842 196",
  },
  {
    icon: Server,
    get title() { return t("Веб-сервер"); },
    detail: "web.example.com",
    get kind() { return t("Сервер / сеть"); },
    secret: "demo-ssh-password",
    get extra() { return t("Пользователи"); },
    value: "admin · deploy",
  },
  {
    icon: Globe,
    get title() { return t("Личный сайт"); },
    detail: "example.com",
    get kind() { return getLanguage() === "en" ? "Login" : t("Логин"); },
    secret: "demo-site-password",
    get extra() { return t("Логин"); },
    value: "alex",
  },
  {
    icon: CreditCard,
    get title() { return t("Основная карта"); },
    detail: "•••• 4821",
    get kind() { return t("Карта"); },
    secret: "000",
    get extra() { return t("Срок действия"); },
    value: "12 / 29",
  },
];

function Preview() {
  const [selected, select] = useState(0);
  const [reveal, show] = useState(false);
  const entry = examples[selected];
  return (
    <div className="preview" aria-label={t("Интерактивный пример базы с вымышленными данными")} role="group">
      <div className="window">
        <div className="toolbar">
          <i />
          <i />
          <i />
          <span>
            <FolderLock size={15} /> {t("Моя база.kdbx")}
          </span>
          <LockKeyhole size={15} />
        </div>
        <div className="panes">
          <div className="items">
            <div className="items-heading">
              {t("Все записи")}
              <span>{examples.length}</span>
            </div>
            {examples.map((item, index) => (
              <button
                type="button"
                aria-pressed={index === selected}
                key={item.detail}
                onClick={() => {
                  select(index);
                  show(false);
                }}
              >
                <span className="avatar" data-kind={index}>
                  <item.icon size={16} />
                </span>
                <span>
                  {item.title}
                  <small>{item.detail}</small>
                </span>
              </button>
            ))}
          </div>
          <div className="details" aria-live="polite">
            <span className="avatar" data-kind={selected}>
              <entry.icon size={23} />
            </span>
            <strong>{entry.title}</strong>
            <small>{entry.kind}</small>
            <div className="example-row">
              <small>{[t("Логин"), t("Хост"), t("Сайт"), t("Номер карты")][selected]}</small>
              {entry.detail}
            </div>
            <div className="example-row">
              <small>{selected === 3 ? "CVV" : t("Пароль")}</small>
              <div className="between">
                <span>{reveal ? entry.secret : selected === 3 ? "•••" : "••••••••••"}</span>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => show(!reveal)}
                  aria-label={reveal ? t("Скрыть пример секрета") : t("Показать пример секрета")}
                >
                  {reveal ? <EyeOff size={16} /> : <Eye size={16} />}
                </button>
              </div>
            </div>
            <div className="example-row accent">
              <small>{entry.extra}</small>
              {entry.value}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

const questions = () => [
  [
    t("Где хранятся мои данные?"),
    t("Вы выбираете папку для файла KDBX на компьютере. Базы можно открывать и редактировать без интернета и без регистрации."),
  ],
  [
    t("Что видит сервер при синхронизации?"),
    t("Сервер хранит зашифрованные файлы и названия баз. Для синхронизации ему доступны размер файла, номер версии и время обновления. Мастер-пароль остаётся в приложении."),
  ],
  [
    t("Как подключить компьютер к облаку?"),
    t("Откройте «Облако» и сверьте адрес с личным кабинетом. Если адрес другой, выберите «Собственный сервер» и вставьте адрес из кабинета. Войдите с почтой и паролем аккаунта. Выберите базу для синхронизации. На втором компьютере войдите в тот же аккаунт и скачайте базу."),
  ],
];

function AccountPreview({ availability }: { availability: AccountAvailability | null }) {
  return (
    <section id="account" className="wrap benefits">
      <div>
        <div className="platform">
          <Cloud size={18} /> {t("Личный кабинет")}
        </div>
        <h2>{t("Какие устройства имеют доступ?")}</h2>
        <p>{t("В кабинете видно, с каких компьютеров вы входили в облако. Если потеряете ноутбук, отзовите его доступ и завершите веб-сессии.")}</p>
        <p>
          {t("Для каждой базы можно проверить дату обновления, размер файла и номер версии.")}
        </p>
        <p>{t("Мастер-пароль нужен только в приложении.")}</p>
        <div className="actions">
          <SignupLink availability={availability} />
          {availability === "open" && (
            <a className="link" href="/account/">
              {t("Уже есть аккаунт? Войти")}
            </a>
          )}
        </div>
        <AvailabilityNotice availability={availability} />
      </div>
      <div className="sample" role="group" aria-label={t("Пример личного кабинета с вымышленными данными")}>
        <div className="between sample-head">
          <strong>alex@example.com</strong>
          <span>{t("Пример")}</span>
        </div>
        <h3>
          <FolderLock size={19} /> {t("Базы")}
        </h3>
        <div className="between">
          <strong>{t("Рабочая база")}</strong>
          <span>{t("Версия 18")}</span>
        </div>
        <small>{t("2,4 МиБ · Обновлена сегодня в 10:42")}</small>
        <h3>
          <Laptop size={19} /> {t("Устройства")}
        </h3>
        <div className="between">
          <strong>{t("Личный ноутбук")}</strong>
          <span>macOS</span>
        </div>
        <small>{t("Последняя активность сегодня в 10:42")}</small>
        <div className="between">
          <strong>{t("Рабочий ПК")}</strong>
          <span>Windows</span>
        </div>
        <small>{t("Последняя активность вчера в 18:20")}</small>
      </div>
    </section>
  );
}

export function Landing() {
  const language = useLanguage();
  useEffect(() => {
    document.title = language === "en"
      ? "Passmanager — Password manager for macOS and Windows"
      : "Passmanager — менеджер паролей для macOS и Windows";
    const description = document.querySelector<HTMLMetaElement>('meta[name="description"]');
    if (description) description.content = language === "en"
      ? "Passmanager for macOS and Windows. Store passwords, TOTP codes and SSH keys in a local KeePass vault and sync it across devices."
      : "Passmanager для macOS и Windows. Храните пароли, коды TOTP и SSH-ключи в локальной базе KeePass и синхронизируйте её между устройствами.";
  }, [language]);
  const [availability, setAvailability] = useState<AccountAvailability | null>(null);
  useEffect(() => {
    void accountAvailability().then(setAvailability);
  }, []);
  const canLogin = availability === "open" || availability === "closed";
  return (
    <>
      <header className="wrap between">
        <Brand />
        <nav>
          <a href="#features">{t("Возможности")}</a>
          <a href="#account">{t("Личный кабинет")}</a>
          <a href="#security">{t("Безопасность")}</a>
        </nav>
        <LanguageSelect />
        <a className="btn quiet" href={canLogin ? "/account/" : "#account"}>
          {canLogin ? t("Войти") : t("Личный кабинет")} <ArrowRight size={17} />
        </a>
      </header>
      <main>
        <div className="hero wrap">
          <div className="intro">
            <div className="platform">
              <Laptop size={18} /> {t("macOS и Windows")}
            </div>
            <h1>
              {t("Пароли и ключи")}
              <br />
              <em>{t("в одном файле")}</em>
            </h1>
            <p>
              {t("Passmanager хранит пароли, коды и SSH‑ключи в зашифрованной базе KeePass на вашем компьютере. Аккаунт нужен только для синхронизации.")}
            </p>
            <div className="actions">
              <SignupLink availability={availability} />
              <a className="link" href="#features">
                {t("Как это работает")} <ArrowDown size={16} />
              </a>
            </div>
            <AvailabilityNotice availability={availability} />
          </div>
          <Engraving />
        </div>
        <section id="features" className="band">
          <div className="wrap features">
            <div>
              <h2>{t("Что внутри базы")}</h2>
              <p>{t("Откройте запись в примере и нажмите на значок глаза, чтобы увидеть пароль. Все данные вымышлены.")}</p>
              <dl className="capabilities">
                <dt>{t("Сайты и приложения")}</dt>
                <dd>{t("Скопируйте пароль или одноразовый код TOTP прямо из записи.")}</dd>
                <dt>{t("Серверы и сеть")}</dt>
                <dd>{t("Храните логины и SSH-ключи нескольких пользователей в одной карточке сервера.")}</dd>
                <dt>{t("Синхронизация")}</dt>
                <dd>{t("Подключите облако для работы с разных компьютеров и хранения версий базы.")}</dd>
              </dl>
            </div>
            <Preview />
          </div>
        </section>
        <AccountPreview availability={availability} />
        <section id="security" className="wrap security">
          <div>
            <Fingerprint size={34} className="accent" />
            <h2>
              {t("Как защищены")}
              <br />
              {t("ваши данные")}
            </h2>
            <p>
              <CircleCheck size={18} /> {t("Формат KeePass KDBX")}
            </p>
            <p>
              <CircleCheck size={18} /> {t("Автоблокировка по таймеру")}
            </p>
          </div>
          <div>
            {questions().map(([question, answer], i) => (
              <details key={i} open={i === 0}>
                <summary className="between">
                  {question}
                  <ChevronDown size={19} />
                </summary>
                <p>{answer}</p>
              </details>
            ))}
          </div>
        </section>
      </main>
      <footer className="wrap between">
        <Brand />
        <a href={canLogin ? "/account/" : "#account"} className="link">
          {t("Личный кабинет")} <ArrowRight size={16} />
        </a>
      </footer>
    </>
  );
}
const root = document.getElementById("root");
if (root) createRoot(root).render(<Landing />);
