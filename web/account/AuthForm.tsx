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
  const [info, setInfo] = useState(requested && !registrationOpen ? "Регистрация на этом сервере закрыта." : notice);
  const [visible, show] = useState(false);
  const task = useRef<Worker | null>(null);
  const codeInput = useRef<HTMLInputElement>(null);
  const passwordInput = useRef<HTMLInputElement>(null);
  const register = mode === "register";
  const verify = mode === "verify";
  const Icon = verify ? Mail : register ? UserPlus : LockKeyhole;
  const title = verify ? "Подтвердите почту" : register ? "Создать аккаунт" : "Личный кабинет";

  useEffect(() => () => task.current?.terminate(), []);
  useEffect(() => {
    document.title = title + " — Passmanager";
    if (verify) codeInput.current?.focus();
  }, [title, verify]);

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
        setInfo("Новый код отправлен. Используйте последнее письмо.");
      } else {
        await api("/v1/auth/verify", { email, code });
        change("login", "Почта подтверждена. Войдите с паролем аккаунта.");
      }
    } catch (e) {
      setError(e instanceof ApiError ? e.message : "Проверьте соединение и повторите попытку.");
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
      setError("Пароли не совпадают. Повторите пароль аккаунта.");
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
          document.title = "Личный кабинет — Passmanager";
          onSuccess(data.account);
        }
      };
      worker.onerror = () => finish("Не удалось загрузить модуль входа. Обновите страницу.");
      worker.postMessage({ email: address, password: input.value, register });
    } catch {
      finish("Не удалось запустить модуль входа. Обновите страницу.");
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
            Введите шестизначный код из письма на <strong>{email}</strong>. Код действует 15 минут.
          </>
        ) : register ? (
          "Придумайте отдельный пароль для облака. Мастер-пароль базы оставьте только в приложении."
        ) : (
          "Войдите с паролем облачного аккаунта. Мастер-пароль базы здесь не нужен."
        )}
      </p>
      <form key={mode} onSubmit={submit} method="post" aria-busy={busy}>
        {verify ? (
          <>
            <label htmlFor="code">Код из письма</label>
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
            <label htmlFor="email">Электронная почта</label>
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
            <label htmlFor="password">Пароль аккаунта</label>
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
                aria-label={visible ? "Скрыть пароль" : "Показать пароль"}
              >
                {visible ? <EyeOff size={19} /> : <Eye size={19} />}
              </button>
            </div>
            {register && (
              <>
                <small id="length">Не менее 12 символов</small>
                <label htmlFor="confirm">Повторите пароль</label>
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
        {error ? <p role="alert">{error}</p> : info && <p role="status">{info}</p>}
        <button className="btn primary" disabled={busy}>
          {busy ? (
            register ? (
              "Создаём аккаунт…"
            ) : (
              "Проверяем данные…"
            )
          ) : (
            <>
              {verify ? "Подтвердить" : register ? "Создать аккаунт" : "Войти"} <ArrowRight size={17} />
            </>
          )}
        </button>
        {verify && (
          <button className="btn quiet" type="button" disabled={busy} onClick={() => void checkCode()}>
            Отправить код ещё раз
          </button>
        )}
      </form>
      {verify || register || registrationOpen ? (
        <p className="tip">
          {verify ? "" : register ? "Уже есть аккаунт? " : "Нет аккаунта? "}
          <button
            className="text-action"
            type="button"
            disabled={busy}
            onClick={() => change(verify || register ? "login" : "register")}
          >
            {verify ? "Вернуться ко входу" : register ? "Войти" : "Создать аккаунт"}
          </button>
        </p>
      ) : null}
    </div>
  );
}
