import { biometricLabel } from "../lib/biometrics";
import { KeyFileField } from "./KeyFileField";
import { backendMessage } from "../../i18n/messages";
import { t } from "../i18n";
import { useDisclosure } from "../hooks/useDisclosure";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Eye, EyeOff, Fingerprint, Lock, Trash2 } from "lucide-react";

import type { TouchIdStatus, VaultInfo } from "../lib/types";
import { Button } from "./ui/Button";
import { Field, Input } from "./ui/Input";

interface UnlockPanelProps {
  vault: VaultInfo;
  touchId?: TouchIdStatus;
  onUnlock: (password: string, keyFile?: string) => Promise<string | null>;
  onUnlockTouchId: () => Promise<string | null>;
  onRemove: () => void;
  onDiscardDraft?: () => void;
}

export function UnlockPanel({ vault, touchId, onUnlock, onUnlockTouchId, onRemove, onDiscardDraft }: UnlockPanelProps) {
  const [keyFile, setKeyFile] = useState<string>();
  const [picking, setPicking] = useState(false);
  const [password, setPassword] = useState("");
  const [revealed, setRevealed] = useDisclosure();
  const [error, setError] = useState<string | null>(null);
  const [touchIdError, setTouchIdError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"password" | "touchId" | null>(null);
  const request = useRef(false);
  const passwordInput = useRef<HTMLInputElement>(null);
  const canUseTouchId = !keyFile && !vault.usesKeyFile && (!vault.missing || vault.dirty) && touchId?.supported && touchId.available && touchId.enabled;

  const unlock = async (method: "password" | "touchId") => {
    if (picking || request.current || (method === "touchId" && !canUseTouchId)) return;
    request.current = true;
    setBusy(method);
    setError(null);
    setTouchIdError(null);
    const message = await (method === "touchId" ? onUnlockTouchId() : onUnlock(password, keyFile));
    request.current = false;
    setBusy(null);
    if (message) {
      if (method === "touchId") setTouchIdError(message);
      else setError(message);
    } else {
      setPassword("");
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (password.length > 0 || keyFile) void unlock("password");
  };

  useEffect(() => {
    if (touchIdError && !busy) passwordInput.current?.focus();
  }, [touchIdError, busy]);

  return (
    <div className="unlock-screen flex min-w-0 flex-1 overflow-y-auto p-5">
      <form onSubmit={submit} className="m-auto w-full max-w-[410px] space-y-4 rounded-xl border border-border bg-card p-7 shadow-sm" aria-busy={!!busy}>
        <div className="space-y-2 text-center">
          <span className="mx-auto flex h-11 w-11 items-center justify-center rounded-xl bg-secondary text-primary">
            <Lock className="h-5 w-5" aria-hidden="true" />
          </span>
          <h1 className="display-title text-[30px] font-medium break-words">{vault.name}</h1>
          <p className="truncate text-xs text-muted-foreground" title={vault.path}>
            {vault.path}
          </p>
          {vault.dirty && (
            <p className="text-sm text-warning">
              {vault.volatileDraft
                ? t("Последние правки защищены только в памяти. Разблокируйте базу и сохраните их до выхода.")
                : t("Есть зашифрованный черновик. Разблокируйте базу, чтобы продолжить работу.")}
            </p>
          )}
          {vault.format ? <p className="font-mono text-[11px] text-muted-foreground">{vault.format}</p> : null}
        </div>

        {vault.missing ? (
          <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {vault.dirty
              ? t("Файл не найден по этому пути. Разблокируйте черновик и сохраните базу через «Сохранить как…».")
              : t("Файл не найден по этому пути. Подключите его заново или уберите из списка.")}
          </p>
        ) : null}

        <Field
          label={t("Мастер-пароль")}
          htmlFor="unlock-password"
          error={error && backendMessage(error)}
          hint={t("Для базы только с ключ-файлом оставьте пароль пустым.")}
        >
          <div className="relative">
            <Input
              id="unlock-password"
              ref={passwordInput}
              type={revealed ? "text" : "password"}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="current-password"
              autoFocus
              spellCheck={false}
              aria-invalid={error ? "true" : undefined}
              aria-describedby={error ? "unlock-password-error" : undefined}
              className="h-10 pr-10"
            />
            <button
              type="button"
              onClick={() => setRevealed((current) => !current)}
              aria-label={revealed ? t("Скрыть пароль") : t("Показать пароль")}
              className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded-sm p-1.5 text-muted-foreground transition-colors duration-100 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              {revealed ? (
                <EyeOff className="h-4 w-4" aria-hidden="true" />
              ) : (
                <Eye className="h-4 w-4" aria-hidden="true" />
              )}
            </button>
          </div>
        </Field>

        <KeyFileField value={keyFile} onBusy={setPicking} disabled={!!busy || picking}
          onChange={(file) => { setKeyFile(file); setError(null); }} />
        {vault.usesKeyFile && !keyFile && <p className="text-xs text-muted-foreground">
          {t("При последнем открытии использовался ключ-файл.")}
        </p>}
        <Button
          type="submit"
          variant="primary"
          className="w-full"
          disabled={!!busy || picking || (!keyFile && password.length === 0)}
          aria-busy={busy === "password"}
        >
          {busy === "password" ? t("Расшифровываем…") : t("Разблокировать")}
        </Button>

        {(canUseTouchId || busy === "touchId") && (
          <Button
            type="button"
            className="w-full"
            disabled={!!busy}
            aria-busy={busy === "touchId"}
            onClick={() => void unlock("touchId")}
          >
            <Fingerprint className="h-4 w-4" aria-hidden="true" />
            {busy === "touchId" ? biometricLabel("Ожидаем Touch ID…") : biometricLabel("Разблокировать с Touch ID")}
          </Button>
        )}
        {touchIdError && (
          <p role="alert" className="text-xs text-destructive">
            {touchIdError}
          </p>
        )}

        <div className="flex flex-wrap justify-center gap-1">
          {vault.dirty && onDiscardDraft && (
            <Button type="button" variant="ghost" size="sm" disabled={!!busy} onClick={onDiscardDraft}>
              {t("Удалить черновик")}
            </Button>
          )}
          <Button variant="ghost" size="sm" disabled={!!busy} onClick={onRemove} className="text-muted-foreground">
            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
            {t("Убрать из списка")}
          </Button>
        </div>
      </form>
    </div>
  );
}
