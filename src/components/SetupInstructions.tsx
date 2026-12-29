import { useState } from "react";
import { api } from "../lib/api";
import { browserText as t } from "../lib/browser";

const releases = "https://github.com/aistastudio/passmanager/releases";

export function SetupInstructions({ inSettings = false }: { inSettings?: boolean }) {
  const [failed, setFailed] = useState(false);
  return (
    <div className="space-y-1 text-xs leading-relaxed text-muted-foreground">
      <ol className="ml-4 list-decimal">
        <li>
          <button type="button" className="cursor-pointer font-medium text-foreground underline underline-offset-2"
            onClick={() => void api.openUrl(releases).then(() => setFailed(false), () => setFailed(true))}>
            {t("Откройте релизы Passmanager")}
          </button>
          {t(" и распакуйте ZIP расширения Chromium в постоянную папку.")}
          {failed && <p role="alert" className="select-text break-all">{releases}</p>}
        </li>
        <li>{t("В разделе расширений Chrome, Edge или Brave включите режим разработчика, нажмите «Загрузить распакованное расширение» и выберите папку с manifest.json.")}</li>
        {inSettings && <li>{t("Включите доступ ниже и закройте настройки, чтобы увидеть запрос.")}</li>}
        <li>{t("Откройте расширение Passmanager, нажмите «Подключить Passmanager» и введите код в приложении через «Просмотреть запрос».")}</li>
        {inSettings && <li>{t("В расширении нажмите «Проверить связь», затем «Проверить автозаполнение». Для теста используются вымышленные данные.")}</li>}
      </ol>
    </div>
  );
}
