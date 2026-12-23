import { t } from "./i18n";
import { Mark } from "../design/Identity";
import "@fontsource-variable/inter";
import "./style.css";

export function Brand() {
  return (
    <a className="brand" href="/" aria-label={t("Passmanager, главная")}>
      <Mark size={36} />
      Passmanager
    </a>
  );
}
