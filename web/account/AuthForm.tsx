import { accountMessage } from "./message";
import { t, messageKey } from "../i18n";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { ArrowRight, Eye, EyeOff, LockKeyhole, Mail, UserPlus } from "lucide-react";
import { api, ApiError, type Overview } from "./api";

type Mode = "login" | "register" | "verify";

interface Props {
  onSuccess: (account: Overview) => void;
  notice: string;
  registrationOpen: boolean;
}

export function AuthForm({ onSuccess, notice, registrationOpen }: Props) {
  const requested = new URLSearchParams(location.search).has("register");
  const [mode, setMode] = useState<Mode>(requested && registrationOpen ? "register" : "login");
  const [email, setEmail] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [info, setInfo] = useState(requested && !registrationOpen ? messageKey("Регистрация на этом сервере закрыта.") : notice);
  const [visible, show] = useState(false);
  const task = useRef<Worker | null>(null);
  const codeInput = useRef<HTMLInputElement>(null);
  const passwordInput = useRef<HTMLInputElement>(null);
  const register = mode === "register";
  const verify = mode === "verify";
  const Icon = verify ? Mail : register ? UserPlus : LockKeyhole;
  const title = verify ? t("Подтвердите почту") : register ? t("Создать аккаунт") : t("Личный кабинет");

  useEffect(() => () => task.current?.terminate(), []);
  useEffect(() => {
    document.title = title + " — Passmanager";
  }, [title]);
  useEffect(() => {
    if (verify) codeInput.current?.focus();
  }, [verify]);

  function change(next: Mode, message = "") {
    setMode(next);
    show(false);
    setError("");
    setInfo(message);
    history.replaceState(null, "", next === "register" ? "/account/?register" : "/account/");
  }

  async function checkCode(code?: string) {
    setError("");
    setInfo("");
    setBusy(true);
    try {
      if (code === undefined) {
        await api("/v1/auth/verify/resend", { email });
        if (codeInput.current) codeInput.current.value = "";
        setInfo(messageKey("Новый код отправлен. Используйте последнее письмо."));
      } else {
        await api("/v1/auth/verify", { email, code });
        change("login", messageKey("Почта подтверждена. Войдите с паролем аккаунта."));
      }
    } catch (e) {
      setError(e instanceof ApiError ? e.message : messageKey("Проверьте соединение и повторите попытку."));
    } finally {
      setBusy(false);
      requestAnimationFrame(() => (codeInput.current ?? passwordInput.current)?.focus());
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const field = (name: string) => event.currentTarget.elements.namedItem(name) as HTMLInputElement;
    if (verify) {
      void checkCode(field("code").value);
      return;
    }
    const input = field("password");
    if (register && input.value !== field("confirm").value) {
      setError(messageKey("Пароли не совпадают. Повторите пароль аккаунта."));
      field("confirm").select();
      return;
    }
    const address = field("email").value.trim();
    setEmail(address);
    setBusy(true);
    setError("");
    setInfo("");
    show(false);
    function finish(message = "") {
      task.current?.terminate();
      task.current = null;
      setBusy(false);
      setError(message);
      if (message) requestAnimationFrame(() => passwordInput.current?.focus());
    }
    try {
      const worker = new Worker(new URL("./login.worker.ts", import.meta.url), { type: "module" });
      task.current = worker;
      worker.onmessage = ({ data }) => {
        if (data.login) change("login");
        finish(data.error);
        if (data.verify) change("verify");
        if (data.account) {
          history.replaceState(null, "", "/account/");
          document.title = t("Личный кабинет — Passmanager");
          onSuccess(data.account);
        }
      };
      worker.onerror = () => finish(messageKey("Не удалось загрузить модуль входа. Обновите страницу."));
      worker.postMessage({ email: address, password: input.value, register });
    } catch {
      finish(messageKey("Не удалось запустить модуль входа. Обновите страницу."));
    } finally {
      input.value = "";
      if (register) field("confirm").value = "";
    }
  }

  return (
    <div className="login-box">
      <span className="avatar">
        <Icon size={23} />
      </span>
      <h1>{title}</h1>
      <p>
        {verify ? (
          <>
            {t("Введите шестизначный код из письма на")} <strong>{email}</strong>{t(". Код действует 15 минут.")}
          </>
        ) : register ? (
          t("Придумайте отдельный пароль для облака. Мастер-пароль базы оставьте только в приложении.")
        ) : (
          t("Войдите с паролем облачного аккаунта. Мастер-пароль базы здесь не нужен.")
        )}
      </p>
      <form key={mode} onSubmit={submit} method="post" aria-busy={busy}>
        {verify ? (
          <>
            <label htmlFor="code">{t("Код из письма")}</label>
            <input
              required
              disabled={busy}
              ref={codeInput}
              id="code"
              name="code"
              inputMode="numeric"
              autoComplete="one-time-code"
              pattern="[0-9]{6}"
              maxLength={6}
              placeholder="000000"
            />
          </>
        ) : (
          <>
            <label htmlFor="email">{t("Электронная почта")}</label>
            <input
              required
              disabled={busy}
              type="email"
              autoComplete="username"
              spellCheck={false}
              name="email"
              id="email"
              defaultValue={email}
              onChange={(event) => setEmail(event.currentTarget.value)}
              maxLength={254}
              placeholder="name@example.com"
            />
            <label htmlFor="password">{t("Пароль аккаунта")}</label>
            <div className="password">
              <input
                required
                disabled={busy}
                type={visible ? "text" : "password"}
                autoComplete={register ? "new-password" : "current-password"}
                spellCheck={false}
                ref={passwordInput}
                id="password"
                name="password"
                minLength={register ? 12 : undefined}
                aria-describedby={register ? "length" : undefined}
              />
              <button
                className="icon-btn"
                type="button"
                disabled={busy}
                onClick={() => show(!visible)}
                aria-label={visible ? t("Скрыть пароль") : t("Показать пароль")}
              >
                {visible ? <EyeOff size={19} /> : <Eye size={19} />}
              </button>
            </div>
            {register && (
              <>
                <small id="length">{t("Не менее 12 символов")}</small>
                <label htmlFor="confirm">{t("Повторите пароль")}</label>
                <input
                  required
                  disabled={busy}
                  type="password"
                  autoComplete="new-password"
                  id="confirm"
                  name="confirm"
                />
              </>
            )}
          </>
        )}
        {error ? <p role="alert">{accountMessage(error)}</p> : info && <p role="status">{accountMessage(info)}</p>}
        <button className="btn primary" disabled={busy}>
          {busy ? (
            register ? (
              t("Создаём аккаунт…")
            ) : (
              t("Проверяем данные…")
            )
          ) : (
            <>
              {verify ? t("Подтвердить") : register ? t("Создать аккаунт") : t("Войти")} <ArrowRight size={17} />
            </>
          )}
        </button>
        {verify && (
          <button className="btn quiet" type="button" disabled={busy} onClick={() => void checkCode()}>
            {t("Отправить код ещё раз")}
          </button>
        )}
      </form>
      {verify || register || registrationOpen ? (
        <p className="tip">
          {verify ? "" : register ? t("Уже есть аккаунт? ") : t("Нет аккаунта? ")}
          <button
            className="text-action"
            type="button"
            disabled={busy}
            onClick={() => change(verify || register ? "login" : "register")}
          >
            {verify ? t("Вернуться ко входу") : register ? t("Войти") : t("Создать аккаунт")}
          </button>
        </p>
      ) : null}
    </div>
  );
}
