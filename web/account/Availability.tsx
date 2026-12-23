import { t } from "../i18n";
import { ArrowRight } from "lucide-react";
import type { AccountAvailability } from "./api";

export function SignupLink({ availability }: { availability: AccountAvailability | null }) {
  const unavailable = availability === "disabled" || availability === "maintenance" || availability === "unavailable";
  if (availability === null || unavailable) return null;
  const open = availability === "open";
  return (
    <a className="btn primary" href={open ? "/account/?register" : "/account/"}>
      {open ? t("Создать аккаунт") : t("Войти в кабинет")} <ArrowRight size={18} />
    </a>
  );
}

export function AvailabilityNotice({ availability }: { availability: AccountAvailability | null }) {
  const text =
    availability === "closed"
      ? t("Регистрация на этом сервере закрыта. Вход доступен существующим аккаунтам.")
      : availability === "disabled"
        ? t("Личный кабинет отключён администратором.")
        : availability === "maintenance"
          ? t("Сервер на обслуживании. Попробуйте позже.")
          : availability === "unavailable"
            ? t("Не удалось проверить доступность кабинета. Обновите страницу.")
            : null;
  return text && <p role="status">{text}</p>;
}
