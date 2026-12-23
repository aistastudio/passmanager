import { accountMessage } from "./message";
import { t, messageKey } from "../i18n";
import { useEffect, useRef, useState, type FormEvent } from "react";
import type { Overview, SecurityAction } from "./api";

interface Props {
  email: string;
  action: SecurityAction;
  title: string;
  onCancel: () => void;
  onUpdated: (data: Overview) => void;
  onSignedOut: () => void;
  onRefresh: () => void;
}

export function SecurityForm({ email, action, title, onCancel, onUpdated, onSignedOut, onRefresh }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const task = useRef<Worker | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
    return () => task.current?.terminate();
  }, []);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const input = inputRef.current;
    if (!input || busy || task.current || !input.value) return;
    const password = input.value;
    input.value = "";
    setBusy(true);
    setError("");

    function finish(message: string) {
      task.current?.terminate();
      task.current = null;
      setBusy(false);
      if (message) {
        setError(message);
        requestAnimationFrame(() => inputRef.current?.focus());
      }
    }

    try {
      const worker = new Worker(new URL("./login.worker.ts", import.meta.url), { type: "module" });
      task.current = worker;
      worker.onmessage = ({ data }) => {
        finish(data.error || "");
        if (data.signedOut) onSignedOut();
        else if (data.refresh) onRefresh();
        else if (data.account) onUpdated(data.account);
        else if (!data.error) setError(messageKey("Не удалось подтвердить результат. Обновите страницу."));
      };
      worker.onerror = () => finish(messageKey("Не удалось подтвердить результат. Проверьте соединение и обновите страницу."));
      worker.postMessage({ email, password, register: false, securityAction: action });
    } catch {
      finish(messageKey("Не удалось запустить модуль подтверждения. Повторите попытку."));
    }
  }

  return (
    <section className="security-prompt" aria-labelledby="security-title">
      <h2 id="security-title">{title}</h2>
      <p>
        {action.type === "logoutAll"
          ? t("Вход потребуется заново во всех браузерах, включая этот. Приложения продолжат синхронизацию.")
          : t("Отозванные устройства потеряют доступ к облаку. Ранее скачанные файлы останутся на компьютерах.")}
      </p>
      <form method="post" onSubmit={submit} aria-busy={busy}>
        <label htmlFor="security-password">{t("Подтвердите пароль аккаунта")}</label>
        <input
          ref={inputRef}
          required
          disabled={busy}
          id="security-password"
          name="password"
          type="password"
          autoComplete="current-password"
        />
        {error && (
          <>
            <p role="alert">{accountMessage(error)}</p>
            <button type="button" className="text-action" onClick={onRefresh}>
              {t("Обновить страницу")}
            </button>
          </>
        )}
        <div className="actions">
          <button type="button" className="btn quiet" onClick={onCancel} disabled={busy}>
            {t("Отмена")}
          </button>
          <button className="btn danger" disabled={busy}>
            {busy ? t("Подтверждаем…") : t("Подтвердить")}
          </button>
        </div>
      </form>
    </section>
  );
}
