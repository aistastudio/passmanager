import { useDisclosure } from "../hooks/useDisclosure";
import { useState, type FormEvent } from "react";
import { Eye, EyeOff, Lock, Trash2 } from "lucide-react";

import type { VaultInfo } from "../lib/types";
import { Button } from "./ui/Button";
import { Field, Input } from "./ui/Input";

interface UnlockPanelProps {
  vault: VaultInfo;
  onUnlock: (password: string) => Promise<string | null>;
  onRemove: () => void;
}

export function UnlockPanel({ vault, onUnlock, onRemove }: UnlockPanelProps) {
  const [password, setPassword] = useState("");
  const [revealed, setRevealed] = useDisclosure();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    const message = await onUnlock(password);
    setBusy(false);
    if (message) {
      setError(message);
    } else {
      setPassword("");
    }
  };

  return (
    <div className="flex flex-1 items-center justify-center p-6">
      <form onSubmit={submit} className="w-full max-w-sm space-y-5" aria-busy={busy}>
        <div className="space-y-2 text-center">
          <span className="mx-auto flex h-11 w-11 items-center justify-center rounded-full bg-secondary text-muted-foreground">
            <Lock className="h-5 w-5" aria-hidden="true" />
          </span>
          <h1 className="text-lg font-semibold tracking-tight">{vault.name}</h1>
          <p className="truncate text-xs text-muted-foreground" title={vault.path}>
            {vault.path}
          </p>
          {vault.dirty && (
            <p className="text-sm text-warning">
              Есть зашифрованный черновик. Разблокируйте базу и сохраните изменения до выхода.
            </p>
          )}
          {vault.format ? <p className="font-mono text-[11px] text-muted-foreground">{vault.format}</p> : null}
        </div>

        {vault.missing ? (
          <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
            Файл не найден по этому пути. Подключите его заново или уберите из списка.
          </p>
        ) : null}

        <Field label="Мастер-пароль" htmlFor="unlock-password" error={error}>
          <div className="relative">
            <Input
              id="unlock-password"
              type={revealed ? "text" : "password"}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="current-password"
              autoFocus
              spellCheck={false}
              aria-invalid={error ? "true" : undefined}
              aria-describedby={error ? "unlock-password-error" : undefined}
              className="pr-10"
            />
            <button
              type="button"
              onClick={() => setRevealed((current) => !current)}
              aria-label={revealed ? "Скрыть пароль" : "Показать пароль"}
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

        <Button
          type="submit"
          variant="primary"
          className="w-full"
          disabled={busy || password.length === 0}
          aria-busy={busy}
        >
          {busy ? "Расшифровываем…" : "Разблокировать"}
        </Button>

        <div className="text-center">
          <Button variant="ghost" size="sm" onClick={onRemove} className="text-muted-foreground">
            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
            Убрать из списка
          </Button>
        </div>
      </form>
    </div>
  );
}
