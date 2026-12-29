import { t } from "../i18n";
import { Cloud, FolderPlus, Plus } from "lucide-react";
import { Engraving } from "../../design/Identity";
import { Button } from "./ui/Button";

interface WelcomeProps {
  guide: boolean;
  onAddVaults: () => void;
  onCreateVault: () => void;
  onOpenCloud: () => void;
}

export function Welcome({ guide, onAddVaults, onCreateVault, onOpenCloud }: WelcomeProps) {
  return (
    <div className="welcome flex min-w-0 flex-1 overflow-y-auto p-8">
      <div className="m-auto grid w-full max-w-4xl grid-cols-[1fr_1.1fr] items-center gap-8">
        <Engraving />
        <div className="max-w-sm">
          {guide && <p className="mb-2 text-xs font-medium text-muted-foreground">{t("1 из 3 · Настройка Passmanager")}</p>}
          <h1 className="display-title text-[clamp(34px,3.7vw,46px)] font-medium">{t("Добавьте первую базу")}</h1>
          <p className="mt-4 mb-6 text-sm leading-relaxed text-muted-foreground">
            {t("Откройте файл KeePass или KeePassXC с текущим паролем. Для новой базы вы зададите мастер-пароль при создании.")}
          </p>
          <div className="flex max-w-[280px] flex-col gap-2.5">
            <Button className="h-10" variant="primary" onClick={onAddVaults}>
              <FolderPlus className="size-4" aria-hidden />
              {t("Выбрать файл .kdbx")}
            </Button>
            <Button className="h-10" onClick={onCreateVault}>
              <Plus className="size-4" aria-hidden />
              {t("Создать новую базу")}
            </Button>
            <Button className="h-10" variant="ghost" onClick={onOpenCloud}>
              <Cloud className="size-4" aria-hidden />
              {t("Подключить базу из облака")}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
