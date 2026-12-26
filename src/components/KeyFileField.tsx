import { FileKey2, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { api, dialogs } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { Button } from "./ui/Button";

export function KeyFileField({ value, onChange, disabled, create, label = t("Ключ-файл"), onBusy }: {
  value?: string;
  onChange: (path?: string) => void;
  disabled?: boolean;
  create?: boolean;
  label?: string;
  onBusy: (busy: boolean) => void;
}) {
  const request = useRef(false);
  const mounted = useRef(true);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const [error, setError] = useState("");
  const pick = async (generate: boolean) => {
    if (request.current || disabled) return;
    request.current = true;
    setError("");
    onBusy(true);
    try {
      const file = generate ? await dialogs.pickSavePath("Passmanager.keyx") : await dialogs.pickFile();
      if (file && mounted.current) onChange(generate ? await api.createKeyFile(file) : file);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      request.current = false;
      if (mounted.current) onBusy(false);
    }
  };
  return (
    <div role="group" aria-label={label} className="space-y-1">
      <div className="flex flex-wrap items-center gap-1">
        <FileKey2 aria-hidden className="size-4 text-muted-foreground" />
        <span className="mr-auto text-xs font-medium text-muted-foreground">{label}</span>
        <Button type="button" variant="ghost" size="sm" disabled={disabled} onClick={() => void pick(false)}>
          {t("Выбрать ключ-файл")}
        </Button>
        {create && <Button type="button" variant="ghost" size="sm" disabled={disabled} onClick={() => void pick(true)}>
          {t("Создать ключ-файл")}
        </Button>}
      </div>
      {value && <div className="flex items-center gap-2 rounded-md bg-muted px-2 py-1 text-xs">
        <span dir="auto" className="min-w-0 flex-1 truncate" title={value}>{value.split(/[\\/]/).pop()}</span>
        <Button variant="ghost" size="sm" type="button" aria-label={t("Убрать ключ-файл")} disabled={disabled}
          onClick={() => { onChange(undefined); setError(""); }}><X className="size-4" /></Button>
      </div>}
      {create && value && <p className="text-xs text-muted-foreground">{t("Храните ключ-файл отдельно от базы. Сделайте копию. В облако он не передаётся.")}</p>}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>
  );
}

export function KeyOnlyOption({ checked, onChange, disabled }: {
  checked: boolean; onChange: (value: boolean) => void; disabled: boolean;
}) {
  return <label className="flex items-start gap-2 text-xs">
    <input type="checkbox" checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
    {t("Только ключ-файл. Любой, у кого есть оба файла, сможет открыть базу без пароля.")}
  </label>;
}
