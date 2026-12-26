import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { Button } from "./ui/Button";

export function UpdateSettings() {
  const [info, setInfo] = useState<Awaited<ReturnType<typeof api.updateInfo>>>();
  const [phase, setPhase] = useState<"idle" | "checking" | "current" | "ready" | "installing" | "done">("idle");
  const [version, setVersion] = useState("");
  const [error, setError] = useState("");
  const busy = useRef(false);

  useEffect(() => {
    let active = true;
    api.updateInfo().then(
      (value) => { if (active) setInfo(value); },
      (reason) => { if (active) setError(errorMessage(reason)); },
    );
    return () => { active = false; };
  }, []);

  async function run(install: boolean) {
    if (busy.current) return;
    busy.current = true;
    setError("");
    try {
      if (install) {
        setPhase("installing");
        await api.installUpdate(version);
        setPhase("done");
      } else {
        setPhase("checking");
        const latest = await api.checkUpdate();
        setVersion(latest ?? "");
        setPhase(latest ? "ready" : "current");
      }
    } catch (reason) {
      setPhase("idle");
      setError(errorMessage(reason));
    } finally {
      busy.current = false;
    }
  }

  if (!info && !error) return null;
  const messages = {
    idle: t("Проверка выполняется только по запросу через GitHub."),
    checking: t("Проверяем обновления…"),
    current: t("Установлена последняя версия."),
    ready: t("Доступна версия {0}. Сохраните изменения и заблокируйте все базы. При установке приложение может закрыться.", version),
    installing: t("Загружаем обновление и проверяем подпись…"),
    done: t("Обновление установлено. Перезапустите Passmanager."),
  };
  return (
    <section aria-labelledby="updates-heading" className="space-y-2 border-t border-border pt-4">
      <h3 id="updates-heading" className="font-medium">{t("Обновления приложения")}</h3>
      {info && <p className="text-xs text-muted-foreground" role="status">
        Passmanager {info.current} · {info.enabled ? messages[phase] : t("Встроенные обновления в этой сборке отключены.")}
      </p>}
      {info?.enabled && phase !== "done" && (
        <Button size="sm" disabled={phase === "checking" || phase === "installing"} onClick={() => void run(phase === "ready")}>
          {phase === "ready" || phase === "installing" ? t("Установить обновление") : t("Проверить обновления")}
        </Button>
      )}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </section>
  );
}
