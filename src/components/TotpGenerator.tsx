import { t } from "../i18n";
import { useEffect, useState } from "react";
import { Copy } from "lucide-react";

import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { formatTotp } from "../lib/format";
import type { TotpCode } from "../lib/types";
import { TotpRing } from "./TotpRing";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

interface TotpGeneratorProps {
  open: boolean;
  onClose: () => void;
  onCopy: (value: string, label: string, secret: boolean) => void;
}

const DEBOUNCE_MS = 300;

/**
 * Генератор одноразового кода: секрет или otpauth://-ссылка вводятся вручную,
 * код считается в бэкенде и нигде не сохраняется.
 */
export function TotpGenerator({ open, onClose, onCopy }: TotpGeneratorProps) {
  const [input, setInput] = useState("");
  const [code, setCode] = useState<TotpCode | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) return;
    setInput("");
    setCode(null);
    setError(null);
  }, [open]);

  useEffect(() => {
    const secret = input.trim();
    setCode(null);
    setError(null);
    if (!secret) return;

    let cancelled = false;
    let interval: number | undefined;

    const load = async () => {
      try {
        const next = await api.totpFromSecret(secret);
        if (!cancelled) {
          setCode(next);
          setError(null);
        }
      } catch (cause) {
        if (!cancelled) {
          setCode(null);
          setError(errorMessage(cause));
        }
      }
    };

    // Не дёргаем бэкенд на каждую букву: ждём паузу в наборе.
    const timer = window.setTimeout(() => {
      void load();
      interval = window.setInterval(() => void load(), 1000);
    }, DEBOUNCE_MS);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      if (interval !== undefined) window.clearInterval(interval);
    };
  }, [input]);

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t("Генератор одноразового кода")}
      description={t("Вставьте секрет Base32 или otpauth://-ссылку. Код считается на этом устройстве и нигде не сохраняется.")}
      footer={
        <Button variant="secondary" onClick={onClose}>
          {t("Закрыть")}
        </Button>
      }
    >
      <div className="space-y-4">
        <Field label={t("Секрет или ссылка")} htmlFor="totp-generator-input" error={error}>
          <Input
            id="totp-generator-input"
            type="password"
            value={input}
            onChange={(event) => setInput(event.target.value)}
            data-autofocus
            spellCheck={false}
            autoComplete="off"
            className="font-mono"
            aria-invalid={error ? "true" : undefined}
            aria-describedby={error ? "totp-generator-input-error" : undefined}
            placeholder="JBSWY3DPEHPK3PXP"
          />
        </Field>

        <div className="rounded-lg border border-border bg-muted/40 px-4 py-6 text-center">
          {code ? (
            <div className="flex items-center justify-center gap-3">
              <span className="font-mono text-3xl font-semibold tracking-widest tabular-nums">
                {formatTotp(code.code)}
              </span>
              <TotpRing remaining={code.remaining} period={code.period} />
              <span className="font-mono text-sm text-muted-foreground tabular-nums">{code.remaining} {t("с")}</span>
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">
              {input.trim() ? t("Считаем код…") : t("Введите секрет, чтобы получить код")}
            </p>
          )}
        </div>

        <div className="flex justify-end">
          <Button
            variant="secondary"
            size="sm"
            disabled={!code}
            onClick={() => code && onCopy(code.code, t("Код TOTP"), true)}
          >
            <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            {t("Скопировать код")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
