import { useState } from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowDown,
  ArrowRight,
  ShieldCheck,
  Globe,
  Server,
  CreditCard,
  Mail,
  KeyRound,
  Cloud,
  LockKeyhole,
  ChevronDown,
  Fingerprint,
  CircleCheck,
  FolderLock,
  Laptop,
  Search,
  Eye,
  EyeOff,
} from "lucide-react";
import { Brand } from "./Brand";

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
              <Search size={15} />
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
                <span className="avatar">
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
            <span className="avatar">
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
      <div className="seal" aria-hidden>
        <ShieldCheck size={24} /> База зашифрована
      </div>
    </div>
  );
}

const features = [
  [KeyRound, "Пароли и коды", "Создавайте сложные пароли и копируйте коды TOTP прямо из карточки сайта."],
  [Server, "Серверы и сеть", "Храните несколько логинов, паролей и SSH-ключей в одной карточке устройства."],
  [
    Cloud,
    "Синхронизация",
    "Подключите облако, чтобы работать с одной базой на разных компьютерах и сохранять историю версий.",
  ],
] as const;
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
    "Как создать аккаунт?",
    "Откройте раздел «Облако» в приложении, укажите адрес этого сервера и выберите регистрацию. После регистрации войдите на сайте с почтой и паролем аккаунта, чтобы посмотреть подключённые устройства и базы.",
  ],
];

function Landing() {
  return (
    <>
      <header className="wrap between">
        <Brand />
        <nav>
          <a href="#features">Возможности</a>
          <a href="#security">Безопасность</a>
        </nav>
        <a className="btn quiet" href="/account/">
          Личный кабинет <ArrowRight size={17} />
        </a>
      </header>
      <main>
        <div className="hero wrap">
          <div className="intro">
            <div className="platform">
              <Laptop size={18} /> Для macOS и Windows
            </div>
            <h1>
              Пароли и ключи
              <br />
              <span>под рукой</span>
            </h1>
            <p>
              Храните доступы к сайтам, серверам и сетевым устройствам в зашифрованной базе KeePass на своём компьютере.
            </p>
            <div className="actions">
              <a className="btn primary" href="/account/">
                Войти в кабинет <ArrowRight size={18} />
              </a>
              <a className="link" href="#features">
                Возможности <ArrowDown size={16} />
              </a>
            </div>
          </div>
          <Preview />
        </div>
        <section id="features" className="band">
          <div className="wrap features">
            <h2 className="sr">Возможности Passmanager</h2>
            {features.map(([Icon, title, description]) => (
              <article key={title}>
                <Icon className="accent" size={27} />
                <h3>{title}</h3>
                <p>{description}</p>
              </article>
            ))}
          </div>
        </section>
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
              <CircleCheck size={18} /> Автоблокировка через 10 минут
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
        <a href="/account/" className="link">
          Личный кабинет <ArrowRight size={16} />
        </a>
      </footer>
    </>
  );
}
createRoot(document.getElementById("root")!).render(<Landing />);
