import { t } from "../i18n";
import { useLayoutEffect, useState } from "react";
import { ChevronDown, ChevronLeft, ChevronRight, Copy } from "lucide-react";
import { useDisclosure } from "../hooks/useDisclosure";
import { api } from "../lib/api";
import { isAppError } from "../lib/format";
import type { WalletAddress } from "../lib/types";
import { Button } from "./ui/Button";
import { useToast } from "./ui/Toast";

type Variant = WalletAddress["variant"];
const labels: Record<Variant, string> = {
  evm: "MetaMask · Phantom",
  ledger: "Ledger Live",
  segwit: "Native SegWit · BIP-84",
  taproot: "Taproot · BIP-86",
  nested: "Nested SegWit · BIP-49",
  legacy: "Legacy · BIP-44",
  solana: "Phantom",
  solanaShort: "Trust Wallet · Ledger",
  tron: "BIP-44",
};
const groups: { name: string; variants: Variant[] }[] = [
  { name: "Ethereum / EVM", variants: ["evm", "ledger"] },
  { name: "Bitcoin", variants: ["segwit", "taproot", "nested", "legacy"] },
  { name: "Solana", variants: ["solana", "solanaShort"] },
  { name: "TRON", variants: ["tron"] },
];

function AddressRow({ name, variants, rows }: (typeof groups)[number] & { rows: WalletAddress[] }) {
  const toast = useToast();
  const [variant, setVariant] = useState(variants[0]);
  const row = rows.find((item) => item.variant === variant);

  const copy = async () => {
    if (!row) return;
    try {
      await api.copySecret(row.address, 0);
      toast.push({ title: t("Адрес скопирован"), description: name, variant: "success" });
    } catch {
      toast.push({ title: t("Не удалось скопировать адрес"), variant: "error" });
    }
  };

  return (
    <li className="min-w-0 px-3 py-2">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="text-xs font-semibold">{name}</span>
        {variants.length > 1 ? (
          <select
            className="max-w-full rounded border border-input bg-background px-1 py-0.5 text-xs"
            aria-label={t("Вариант пути для {0}", name)}
            value={variant}
            onChange={(event) => setVariant(event.target.value as Variant)}
          >
            {variants.map((key) => <option key={key} value={key}>{labels[key]}</option>)}
          </select>
        ) : <span className="text-xs text-muted-foreground">{labels[variant]}</span>}
        <code className="ml-auto text-xs text-muted-foreground select-text">{row?.path}</code>
      </div>
      <div className="flex min-h-9 items-center justify-between gap-2">
        {row ? (
          <>
            <code className="min-w-0 text-xs break-all select-text">{row.address}</code>
            <Button size="icon" variant="ghost" aria-label={t("Скопировать адрес {0}", name)} onClick={() => void copy()}>
              <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            </Button>
          </>
        ) : <span className="h-3 w-2/3 rounded bg-muted" aria-hidden="true" />}
      </div>
    </li>
  );
}

export function WalletAddresses({ phrase, auto = false }: { phrase: string; auto?: boolean }) {
  // Та же нормализация, что и при сохранении поля Seed phrase.
  const normalized = phrase.trim().toLowerCase().replace(/\s+/gu, " ");
  const complete = [12, 15, 18, 21, 24].includes(normalized.split(" ").length);
  const [expanded, setExpanded] = useDisclosure();
  const [index, setIndex] = useState(0);
  const [rows, setRows] = useState<WalletAddress[]>([]);
  const [error, setError] = useState("");

  useLayoutEffect(() => {
    setIndex(0);
    setExpanded(auto && complete);
  }, [auto, complete, normalized, setExpanded]);

  useLayoutEffect(() => {
    // Убираем предыдущий адрес до отрисовки нового индекса или фразы.
    setRows([]);
    setError("");
    if (!expanded || !complete) return;
    let active = true;
    const timer = window.setTimeout(async () => {
      try {
        const next = await api.walletAddresses(normalized, index);
        if (active) setRows(next);
      } catch (cause) {
        if (!active) return;
        const code = isAppError(cause) ? cause.code : "";
        // Никогда не выводим текст неожиданной ошибки IPC с параметрами команды.
        setError(code === "invalid_mnemonic"
          ? t("Фраза не прошла проверку BIP-39. Проверьте слова и порядок. Запись можно сохранить без справки.")
          : code === "desktop_only"
            ? t("Расчёт адресов доступен в приложении для компьютера.")
            : t("Не удалось рассчитать адреса. Сверните справку и попробуйте снова."));
      }
    }, 300);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [normalized, index, complete, expanded]);

  if (!complete) return null;
  return (
    <section className="mt-2 min-w-0 rounded-lg border border-border bg-card sm:col-span-2" aria-label={t("Адреса кошелька")}>
      <div className="flex flex-wrap items-center justify-between gap-1 px-2 py-1">
        <Button variant="ghost" size="sm" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          <ChevronDown className={expanded ? "h-4 w-4" : "h-4 w-4 -rotate-90"} aria-hidden="true" />
          {t("Адреса кошелька")}
        </Button>
        {expanded && !error && (
          <div className="flex items-center gap-1 text-xs tabular-nums">
            <Button size="icon" variant="ghost" aria-label={t("Предыдущий индекс")} disabled={!index} onClick={() => setIndex(index - 1)}>
              <ChevronLeft className="h-4 w-4" aria-hidden="true" />
            </Button>
            <span aria-live="polite">{t("Индекс")} {index}</span>
            <Button size="icon" variant="ghost" aria-label={t("Следующий индекс")} disabled={index >= 0x7fffffff} onClick={() => setIndex(index + 1)}>
              <ChevronRight className="h-4 w-4" aria-hidden="true" />
            </Button>
          </div>
        )}
      </div>
      {expanded && (error ? (
        <p role="status" className="px-3 pb-3 text-xs text-warning">{error}</p>
      ) : (
        <>
          <p className="px-3 pb-2 text-xs leading-relaxed text-muted-foreground">
            {t("BIP-39 без дополнительной парольной фразы. Индекс 0 — первый адрес. Для Ethereum, BNB Chain, Base, Polygon и Arbitrum адрес общий.")}
          </p>
          <ul className="divide-y divide-border border-y border-border" aria-busy={!rows.length}>
            {groups.map((group) => <AddressRow key={group.name} {...group} rows={rows} />)}
            {!rows.length && <li role="status" className="sr-only">{t("Рассчитываем адреса…")}</li>}
          </ul>
          <p className="px-3 py-2 text-xs text-muted-foreground">
            {t("Только для сверки. Проверьте сеть, путь и адрес в исходном кошельке перед переводом.")}
          </p>
        </>
      ))}
    </section>
  );
}
