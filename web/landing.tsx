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
    title: "Рабочая почта",
    detail: "alex@example.com",
    kind: "Логин",
    secret: "demo-password",
    extra: "Код TOTP",
    value: "842 196",
  },
  {
    icon: Server,
    title: "Веб-сервер",
    detail: "web.example.com",
    kind: "Сервер / сеть",
    secret: "demo-ssh-password",
    extra: "Пользователи",
    value: "admin · deploy",
  },
  {
    icon: Globe,
    title: "Личный сайт",
    detail: "example.com",
    kind: "Логин",
    secret: "demo-site-password",
    extra: "Логин",
    value: "alex",
  },
  {
    icon: CreditCard,
    title: "Основная карта",
    detail: "•••• 4821",
    kind: "Карта",
    secret: "000",
    extra: "Срок действия",
    value: "12 / 29",
  },
];

function Preview() {
  const [selected, select] = useState(0);
  const [reveal, show] = useState(false);
  const entry = examples[selected];
  return (
    <div className="preview" aria-label="Интерактивный пример базы с вымышленными данными" role="group">
      <div className="window">
        <div className="toolbar">
          <i />
          <i />
          <i />
          <span>
            <FolderLock size={15} /> Моя база.kdbx
          </span>
          <LockKeyhole size={15} />
        </div>
        <div className="panes">
          <div className="items">
            <div className="items-heading">
              Все записи
              <span>{examples.length}</span>
            </div>
            {examples.map((item, index) => (
              <button
                type="button"
                aria-pressed={index === selected}
                key={item.title}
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
              <small>{["Логин", "Хост", "Сайт", "Номер карты"][selected]}</small>
              {entry.detail}
            </div>
            <div className="example-row">
              <small>{selected === 3 ? "CVV" : "Пароль"}</small>
              <div className="between">
                <span>{reveal ? entry.secret : selected === 3 ? "•••" : "••••••••••"}</span>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => show(!reveal)}
                  aria-label={reveal ? "Скрыть пример секрета" : "Показать пример секрета"}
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

const questions = [
  [
    "Где хранятся мои данные?",
    "Вы выбираете папку для файла KDBX на компьютере. Базы можно открывать и редактировать без интернета и без регистрации.",
  ],
  [
    "Что видит сервер при синхронизации?",
    "Сервер хранит зашифрованные файлы и названия баз. Для синхронизации ему доступны размер файла, номер версии и время обновления. Мастер-пароль остаётся в приложении.",
  ],
  [
    "Как подключить компьютер к облаку?",
    "Откройте «Облако» и сверьте адрес с личным кабинетом. Если адрес другой, выберите «Собственный сервер» и вставьте адрес из кабинета. Войдите с почтой и паролем аккаунта. Выберите базу для синхронизации. На втором компьютере войдите в тот же аккаунт и скачайте базу.",
  ],
];

function AccountPreview({ availability }: { availability: AccountAvailability | null }) {
  return (
    <section id="account" className="wrap benefits">
      <div>
        <div className="platform">
          <Cloud size={18} /> Личный кабинет
        </div>
        <h2>Какие устройства имеют доступ?</h2>
        <p>В кабинете видно, с каких компьютеров вы входили в облако. Если потеряете ноутбук, отзовите его доступ и завершите веб-сессии.</p>
        <p>
          Для каждой базы можно проверить дату обновления, размер файла и номер версии.
        </p>
        <p>Мастер-пароль нужен только в приложении.</p>
        <div className="actions">
          <SignupLink availability={availability} />
          {availability === "open" && (
            <a className="link" href="/account/">
              Уже есть аккаунт? Войти
            </a>
          )}
        </div>
        <AvailabilityNotice availability={availability} />
      </div>
      <div className="sample" role="group" aria-label="Пример личного кабинета с вымышленными данными">
        <div className="between sample-head">
          <strong>alex@example.com</strong>
          <span>Пример</span>
        </div>
        <h3>
          <FolderLock size={19} /> Базы
        </h3>
        <div className="between">
          <strong>Рабочая база</strong>
          <span>Версия 18</span>
        </div>
        <small>2,4 МиБ · Обновлена сегодня в 10:42</small>
        <h3>
          <Laptop size={19} /> Устройства
        </h3>
        <div className="between">
          <strong>Личный ноутбук</strong>
          <span>macOS</span>
        </div>
        <small>Последняя активность сегодня в 10:42</small>
        <div className="between">
          <strong>Рабочий ПК</strong>
          <span>Windows</span>
        </div>
        <small>Последняя активность вчера в 18:20</small>
      </div>
    </section>
  );
}

export function Landing() {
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
          <a href="#features">Возможности</a>
          <a href="#account">Личный кабинет</a>
          <a href="#security">Безопасность</a>
        </nav>
        <a className="btn quiet" href={canLogin ? "/account/" : "#account"}>
          {canLogin ? "Войти" : "Личный кабинет"} <ArrowRight size={17} />
        </a>
      </header>
      <main>
        <div className="hero wrap">
          <div className="intro">
            <div className="platform">
              <Laptop size={18} /> macOS и Windows
            </div>
            <h1>
              Пароли и ключи
              <br />
              <em>в одном файле</em>
            </h1>
            <p>
              Passmanager хранит пароли, коды и SSH‑ключи в зашифрованной базе KeePass на вашем компьютере. Аккаунт нужен только для синхронизации.
            </p>
            <div className="actions">
              <SignupLink availability={availability} />
              <a className="link" href="#features">
                Как это работает <ArrowDown size={16} />
              </a>
            </div>
            <AvailabilityNotice availability={availability} />
          </div>
          <Engraving />
        </div>
        <section id="features" className="band">
          <div className="wrap features">
            <div>
              <h2>Что внутри базы</h2>
              <p>Откройте запись в примере и нажмите на значок глаза, чтобы увидеть пароль. Все данные вымышлены.</p>
              <dl className="capabilities">
                <dt>Сайты и приложения</dt>
                <dd>Скопируйте пароль или одноразовый код TOTP прямо из записи.</dd>
                <dt>Серверы и сеть</dt>
                <dd>Храните логины и SSH-ключи нескольких пользователей в одной карточке сервера.</dd>
                <dt>Синхронизация</dt>
                <dd>Подключите облако для работы с разных компьютеров и хранения версий базы.</dd>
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
              Как защищены
              <br />
              ваши данные
            </h2>
            <p>
              <CircleCheck size={18} /> Формат KeePass KDBX
            </p>
            <p>
              <CircleCheck size={18} /> Автоблокировка по таймеру
            </p>
          </div>
          <div>
            {questions.map(([question, answer], i) => (
              <details key={question} open={i === 0}>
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
          Личный кабинет <ArrowRight size={16} />
        </a>
      </footer>
    </>
  );
}
const root = document.getElementById("root");
if (root) createRoot(root).render(<Landing />);
