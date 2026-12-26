import { KeyFileField, KeyOnlyOption } from "./KeyFileField";
import { t } from "../i18n";
import { useDisclosure } from "../hooks/useDisclosure";
import { useEffect, useState, type FormEvent } from "react";
import { Eye, EyeOff } from "lucide-react";

import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

interface NewVaultDialogProps {
  open: boolean;
  onClose: () => void;
  /** Возвращает текст ошибки или null, если база создана либо выбор файла отменён. */
  onCreate: (name: string, password: string, keyFile?: string) => Promise<string | null>;
}

const MIN_PASSWORD_LENGTH = 8;

export function NewVaultDialog({ open, onClose, onCreate }: NewVaultDialogProps) {
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [revealed, setRevealed] = useDisclosure();
  const [errors, setErrors] = useState<{ name?: string; password?: string; confirm?: string; form?: string }>({});
  const [keyFile, setKeyFile] = useState<string>();
  const [keyOnly, setKeyOnly] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open) return;
    setName("");
    setKeyFile(undefined);
    setKeyOnly(false);
    setPassword("");
    setConfirm("");
    setRevealed(false);
    setErrors({});
    setBusy(false);
  }, [open]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;

    const next: typeof errors = {};
    if (!name.trim()) next.name = t("Укажите название базы");
    if (!keyOnly && [...password].length < MIN_PASSWORD_LENGTH) {
      next.password = t("Мастер-пароль должен быть не короче {0} символов", MIN_PASSWORD_LENGTH);
    }
    if (!keyOnly && confirm !== password) next.confirm = t("Пароли не совпадают");
    if (Object.keys(next).length > 0) {
      setErrors(next);
      return;
    }

    setBusy(true);
    setErrors({});
    const message = await onCreate(name.trim(), keyOnly ? "" : password, keyFile);
    setBusy(false);
    if (message) setErrors({ form: message });
  };

  return (
    <Dialog
      open={open}
      onClose={() => {
        if (!busy) onClose();
      }}
      title={t("Новая база")}
      description={t("Выберите, как открывать базу. Для пароля с ключ-файлом понадобятся оба.")}
      busy={busy}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("Отмена")}
          </Button>
          <Button type="submit" form="new-vault-form" variant="primary" disabled={busy} aria-busy={busy}>
            {busy ? t("Создаём…") : t("Выбрать файл и создать")}
          </Button>
        </>
      }
    >
      <form id="new-vault-form" onSubmit={(event) => void submit(event)} className="space-y-4" noValidate>
        {errors.form ? (
          <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {errors.form}
          </p>
        ) : null}

        <Field label={t("Название базы")} htmlFor="new-vault-name" error={errors.name}>
          <Input
            id="new-vault-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            data-autofocus
            spellCheck={false}
            aria-invalid={errors.name ? "true" : undefined}
            aria-describedby={errors.name ? "new-vault-name-error" : undefined}
            placeholder={t("Мои пароли")}
          />
        </Field>

        {!keyOnly && <>
        <Field
          label={t("Мастер-пароль")}
          htmlFor="new-vault-password"
          error={errors.password}
          hint={t("Минимум {0} символов. Сохраните пароль в надёжном месте. Восстановить его через облако нельзя.", MIN_PASSWORD_LENGTH)}
        >
          <div className="relative">
            <Input
              id="new-vault-password"
              type={revealed ? "text" : "password"}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="new-password"
              spellCheck={false}
              aria-invalid={errors.password ? "true" : undefined}
              aria-describedby={errors.password ? "new-vault-password-error" : undefined}
              className="pr-10"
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

        <Field label={t("Повторите пароль")} htmlFor="new-vault-confirm" error={errors.confirm}>
          <Input
            id="new-vault-confirm"
            type={revealed ? "text" : "password"}
            value={confirm}
            onChange={(event) => setConfirm(event.target.value)}
            autoComplete="new-password"
            spellCheck={false}
            aria-invalid={errors.confirm ? "true" : undefined}
            aria-describedby={errors.confirm ? "new-vault-confirm-error" : undefined}
          />
        </Field>
        </>}
        <KeyFileField value={keyFile} create disabled={busy} onBusy={setBusy} onChange={(file) => {
          setKeyFile(file);
          if (!file) setKeyOnly(false);
        }} />
        {keyFile && <KeyOnlyOption checked={keyOnly} disabled={busy} onChange={(value) => {
          setKeyOnly(value);
          setPassword("");
          setConfirm("");
          setErrors({});
          setRevealed(false);
        }} />}
      </form>
    </Dialog>
  );
}
