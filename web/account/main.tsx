import { accountMessage } from "./message";
import { useLanguage, LanguageSelect } from "../../i18n/LanguageSelect";
import { t, messageKey } from "../i18n";
import { Engraving } from "../../design/Identity";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { ArrowLeft, LogOut } from "lucide-react";
import { Brand } from "../Brand";
import { api, ApiError, overview, accountAvailability, type Overview } from "./api";
import { AuthForm } from "./AuthForm";
import { Dashboard } from "./Dashboard";

const reloadPage = () => window.location.reload();

export function AccountPage({ reload = reloadPage }: { reload?: () => void } = {}) {
  const language = useLanguage();
  const [account, setAccount] = useState<Overview | null>(null);
  const [open, setOpen] = useState(false);
  const [restored, setRestored] = useState(false);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");
  const [leaving, setLeaving] = useState(false);
  const [retryLogout, setRetryLogout] = useState(false);
  useEffect(() => {
    if (account || loading || problem || leaving) document.title = t("Личный кабинет — Passmanager");
  }, [language, account, loading, problem, leaving]);
  const channel = useRef<BroadcastChannel | null>(null);
  async function loadAvailability() {
    const availability = await accountAvailability();
    setOpen(availability === "open");
    if (availability === "maintenance") setProblem(messageKey("Сервер на обслуживании."));
    else if (availability === "disabled") setProblem(messageKey("Личный кабинет отключён администратором."));
    else if (availability === "unavailable")
      setProblem(messageKey("Не удалось проверить доступность кабинета. Повторите попытку."));
    else setProblem("");
  }
  useEffect(() => {
    if (!("BroadcastChannel" in window)) return;
    const sessions = new BroadcastChannel("passmanager-web-session");
    channel.current = sessions;
    sessions.onmessage = reload;
    return () => sessions.close();
  }, [reload]);
  useEffect(() => {
    async function load() {
      if (!window.isSecureContext) {
        setProblem(messageKey("Для входа откройте сайт через HTTPS."));
        setLoading(false);
        return;
      }
      try {
        const data = await overview();
        void accountAvailability().then((value) => setOpen(value === "open"));
        // Нельзя показывать шифротексты как имена после перезагрузки вкладки.
        for (const entry of [...data.devices, ...data.vaults]) entry.name = "";
        history.replaceState(null, "", "/account/");
        setRestored(true);
        setAccount(data);
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) await loadAvailability();
        else setProblem(e instanceof ApiError ? e.message : messageKey("Не удалось связаться с сервером."));
      } finally {
        setLoading(false);
      }
    }
    void load();
    const restore = (event: PageTransitionEvent) => {
      if (event.persisted) reload();
    };
    window.addEventListener("pageshow", restore);
    return () => window.removeEventListener("pageshow", restore);
  }, [reload]);
  // Проверка при возврате должна быть подключена уже к первому показу кабинета.
  useLayoutEffect(() => {
    if (!account) return;
    const email = account.email;
    const end = Date.now() + account.expiresIn * 1000;
    let disposed = false;
    let checking = false;
    const lock = (message = messageKey("Сессия истекла. Войдите снова.")) => {
      setAccount(null);
      setNotice(message);
    };
    const timer = setTimeout(() => lock(), account.expiresIn * 1000);
    async function check() {
      if (Date.now() >= end) {
        lock();
        return;
      }
      if (checking || document.visibilityState === "hidden") return;
      checking = true;
      try {
        const fresh = await overview();
        if (!disposed && fresh.email !== email) reload();
      } catch (e) {
        if (!disposed && e instanceof ApiError && (e.status === 401 || e.status === 403)) {
          lock(messageKey("Сессия завершена. Войдите снова."));
          void loadAvailability();
        }
      } finally {
        checking = false;
      }
    }
    // Проверяем аннулирование сессии из другого браузера при возврате к окну
    // и пока пользователь смотрит на кабинет. Названия остаются расшифрованными.
    const heartbeat = setInterval(() => void check(), 30000);
    const onFocus = () => {
      if (!disposed) void check();
    };
    document.addEventListener("visibilitychange", onFocus);
    window.addEventListener("focus", onFocus);
    return () => {
      disposed = true;
      clearTimeout(timer);
      clearInterval(heartbeat);
      document.removeEventListener("visibilitychange", onFocus);
      window.removeEventListener("focus", onFocus);
    };
  }, [account, reload]);
  async function logout() {
    setLeaving(true);
    setAccount(null);
    setRetryLogout(false);
    try {
      await api("/account/api/logout", {});
      channel.current?.postMessage("logout");
      await loadAvailability();
      setNotice(messageKey("Вы вышли из аккаунта."));
    } catch {
      setRetryLogout(true);
      setProblem(messageKey("Сервер не подтвердил выход. Проверьте соединение и повторите попытку."));
    } finally {
      setLeaving(false);
    }
  }
  return (
    <div className="account">
      <header className="wrap between">
        <Brand />
        <LanguageSelect />
        {account || leaving ? (
          <button disabled={leaving} className="btn quiet" onClick={logout}>
            <LogOut size={17} />
            {t("Выйти")}
          </button>
        ) : (
          <a className="link" href="/">
            <ArrowLeft size={16} /> {t("На главную")}
          </a>
        )}
      </header>
      <main className={account ? "" : "center"}>
        {!account && <Engraving />}
        {loading || leaving ? (
          <div role="status" className="login-box skeleton">
            {leaving ? t("Завершаем сеанс…") : t("Проверяем сессию…")}
          </div>
        ) : problem ? (
          <div className="login-box">
            <p role="alert">{accountMessage(problem)}</p>
            <button className="btn quiet" onClick={retryLogout ? logout : reload}>
              {t("Повторить")}
            </button>
          </div>
        ) : account ? (
          <Dashboard
            account={account}
            restored={restored}
            onUpdated={(data) => {
              channel.current?.postMessage("devices");
              setRestored(false);
              setAccount(data);
            }}
            onRefresh={reload}
            onSignedOut={() => {
              channel.current?.postMessage("logout");
              setAccount(null);
              setNotice(messageKey("Все веб-сессии завершены."));
              void loadAvailability();
            }}
          />
        ) : (
          <AuthForm
            registrationOpen={open}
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
const root = document.getElementById("root");
if (root) createRoot(root).render(<AccountPage />);
