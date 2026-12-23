import { t } from "../i18n";
import { loginKindLabel, isEntryKind, type EntryKind } from "../lib/entryTypes";
import { CreditCard, FileText, KeyRound, MapPin, Server, Wallet } from "lucide-react";

/** Иконка типа записи. */
export const kindIcon: Record<EntryKind, typeof KeyRound> = {
  login: KeyRound,
  server: Server,
  card: CreditCard,
  address: MapPin,
  crypto: Wallet,
  note: FileText,
};

const kindLabel: Record<EntryKind, string> = {
  get login() { return loginKindLabel(); },
  get server() { return t("Сервер или сетевое устройство"); },
  get card() { return t("Банковская карта"); },
  get address() { return t("Адрес"); },
  get crypto() { return t("Криптокошелёк"); },
  get note() { return t("Заметка"); },
};

interface EntrySymbolProps {
  kind?: string | null;
  title: string;
  large?: boolean;
}

export function EntrySymbol({ kind, title, large = false }: EntrySymbolProps) {
  const type = isEntryKind(kind) ? kind : "login";
  const Icon = kindIcon[type];
  // Для логинов берём только название записи. Не запрашиваем favicon у сайта.
  const initial = type === "login" ? title.match(/[a-zа-яё0-9]/i)?.[0].toUpperCase() : undefined;
  const tone = initial ? initial.charCodeAt(0) % 5 : undefined;
  return (
    <span
      className={large
        ? "entry-symbol size-12 text-2xl"
        : "entry-symbol absolute left-2.5 top-1/2 size-[34px] -translate-y-1/2 text-base"}
      data-kind={type}
      data-tone={tone}
      role="img"
      aria-label={kindLabel[type]}
      aria-hidden={large || undefined}
    >
      {initial ?? <Icon aria-hidden size={large ? 24 : 17} strokeWidth={1.8} />}
    </span>
  );
}
