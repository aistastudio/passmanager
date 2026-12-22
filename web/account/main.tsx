import { useEffect, useRef, useState, type FormEvent } from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowLeft,
  ArrowRight,
  Cloud,
  Eye,
  EyeOff,
  FolderLock,
  Laptop,
  LockKeyhole,
  LogOut,
  Monitor,
} from "lucide-react";
import { Brand } from "../Brand";
import { api, ApiError, overview, type Overview } from "./api";

function LoginForm({ onSuccess, notice }: { onSuccess: (account: Overview) => void; notice: string }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [visible, show] = useState(false);
  const task = useRef<Worker | null>(null);
  useEffect(() => () => task.current?.terminate(), []);
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = event.currentTarget;
    const input = form.elements.namedItem("password") as HTMLInputElement;
    const email = (form.elements.namedItem("email") as HTMLInputElement).value.trim();
    setBusy(true);
    setError("");
    show(false);
    function finish(message: string) {
      task.current?.terminate();
      task.current = null;
      setBusy(false);
      setError(message);
      if (message) requestAnimationFrame(() => input.focus());
    }
    try {
      const worker = new Worker(new URL("./login.worker.ts", import.meta.url), { type: "module" });
      task.current = worker;
      worker.onmessage = ({ data }) => {
        finish(data.error || "");
        if (data.account) onSuccess(data.account);
      };
      worker.onerror = () => finish("Не удалось загрузить модуль входа. Обновите страницу.");
      worker.postMessage({ email, password: input.value });
    } catch {
      finish("Не удалось запустить модуль входа. Обновите страницу.");
    } finally {
      input.value = "";
    }
  }
  return (
    <div className="login-box">
      <span className="avatar">
        <LockKeyhole size={23} />
      </span>
      <h1>Личный кабинет</h1>
      <p>Войдите с паролем облачного аккаунта. Мастер-пароль базы здесь не нужен.</p>
      <form onSubmit={submit} method="post" aria-busy={busy}>
        <label htmlFor="email">Электронная почта</label>
        <input
          required
          disabled={busy}
          type="email"
          autoComplete="username"
          spellCheck={false}
          name="email"
          id="email"
          maxLength={254}
          placeholder="name@example.com"
        />
        <label htmlFor="password">Пароль аккаунта</label>
        <div className="password">
          <input
            required
            disabled={busy}
            type={visible ? "text" : "password"}
            autoComplete="current-password"
            spellCheck={false}
            id="password"
            name="password"
          />
          <button
            className="icon-btn"
            type="button"
            disabled={busy}
            onClick={() => show(!visible)}
            aria-label={visible ? "Скрыть пароль" : "Показать пароль"}
          >
            {visible ? <EyeOff size={19} /> : <Eye size={19} />}
          </button>
        </div>
        {error ? <p role="alert">{error}</p> : notice && <p role="status">{notice}</p>}
        <button className="btn primary" disabled={busy}>
          {busy ? (
            "Проверяем данные…"
          ) : (
            <>
              Войти <ArrowRight size={17} />
            </>
          )}
        </button>
      </form>
      <p className="tip">Создать аккаунт можно в разделе «Облако» настольного приложения.</p>
    </div>
  );
}
const date = (text: string) => new Date(text).toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" });
const size = (n: number) =>
  n < 1024 ? n + " Б" : n < 1048576 ? (n / 1024).toFixed(1) + " КиБ" : (n / 1048576).toFixed(1) + " МиБ";
const count = (n: number, limit: number) => (limit > 0 ? n + " из " + limit : n);

function Dashboard({ account, restored }: { account: Overview; restored: boolean }) {
  return (
    <div className="dashboard wrap">
      <div className="platform">
        <Cloud size={18} /> Личный кабинет
      </div>
      <h1>{account.email}</h1>
      <p>Содержимое баз доступно только в приложении Passmanager.</p>
      {restored && Boolean(account.devices.length + account.vaults.length) && (
        <p className="tip">Чтобы расшифровать названия после обновления страницы, выйдите и войдите снова.</p>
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
                {size(v.size)} · Версия {v.revision} · {date(v.updated)}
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
            <div className="row" key={i}>
              <strong>{d.name || "Устройство " + (i + 1)}</strong>
              <small>
                <Monitor size={14} />
                {d.platform || "Компьютер"} · {date(d.seen)}
              </small>
            </div>
          ))}
        </section>
      </div>
    </div>
  );
}

function AccountPage() {
  const [account, setAccount] = useState<Overview | null>(null);
  const [restored, setRestored] = useState(false);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");
  const [leaving, setLeaving] = useState(false);
  const [retryLogout, setRetryLogout] = useState(false);
  const channel = useRef<BroadcastChannel | null>(null);
  useEffect(() => {
    if (!("BroadcastChannel" in window)) return;
    const sessions = new BroadcastChannel("passmanager-web-session");
    channel.current = sessions;
    sessions.onmessage = () => location.reload();
    return () => sessions.close();
  }, []);
  useEffect(() => {
    async function load() {
      if (!window.isSecureContext) {
        setProblem("Для входа откройте сайт через HTTPS.");
        setLoading(false);
        return;
      }
      try {
        const data = await overview();
        // Нельзя показывать шифротексты как имена после перезагрузки вкладки.
        for (const entry of [...data.devices, ...data.vaults]) entry.name = "";
        setRestored(true);
        setAccount(data);
      } catch (e) {
        if (!(e instanceof ApiError && e.status === 401))
          setProblem(e instanceof ApiError ? e.message : "Не удалось связаться с сервером.");
      } finally {
        setLoading(false);
      }
    }
    void load();
    const restore = (event: PageTransitionEvent) => {
      if (event.persisted) window.location.reload();
    };
    window.addEventListener("pageshow", restore);
    return () => window.removeEventListener("pageshow", restore);
  }, []);
  useEffect(() => {
    if (!account) return;
    const end = Date.now() + account.expiresIn * 1000;
    const lock = () => {
      setAccount(null);
      setNotice("Сессия истекла. Войдите снова.");
    };
    const timer = setTimeout(lock, account.expiresIn * 1000);
    const check = () => {
      if (Date.now() >= end) lock();
    };
    document.addEventListener("visibilitychange", check);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [account]);
  async function logout() {
    setLeaving(true);
    setAccount(null);
    setRetryLogout(false);
    try {
      await api("/account/api/logout", {});
      channel.current?.postMessage("logout");
      setNotice("Вы вышли из аккаунта.");
      setProblem("");
    } catch {
      setRetryLogout(true);
      setProblem("Сервер не подтвердил выход. Проверьте соединение и повторите попытку.");
    } finally {
      setLeaving(false);
    }
  }
  return (
    <div className="account">
      <header className="wrap between">
        <Brand />
        {account || leaving ? (
          <button disabled={leaving} className="btn quiet" onClick={logout}>
            <LogOut size={17} />
            Выйти
          </button>
        ) : (
          <a className="link" href="/">
            <ArrowLeft size={16} /> На главную
          </a>
        )}
      </header>
      <main className={account ? "" : "center"}>
        {loading || leaving ? (
          <div role="status" className="login-box skeleton">
            {leaving ? "Завершаем сеанс…" : "Проверяем сессию…"}
          </div>
        ) : problem ? (
          <div className="login-box">
            <p role="alert">{problem}</p>
            <button className="btn quiet" onClick={retryLogout ? logout : () => location.reload()}>
              Повторить
            </button>
          </div>
        ) : account ? (
          <Dashboard account={account} restored={restored} />
        ) : (
          <LoginForm
            notice={notice}
            onSuccess={(data) => {
              channel.current?.postMessage("login");
              setRestored(false);
              setAccount(data);
            }}
          />
        )}
      </main>
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<AccountPage />);
