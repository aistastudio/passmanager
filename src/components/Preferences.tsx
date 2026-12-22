import { useState } from "react";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";

const key = "passmanager.preferences.v1";
const defaults = { autoSave: true, backgroundSync: true, idleMinutes: 10, clipboardSeconds: 20 };
const idle = [1, 3, 5, 10, 15, 30];
const clipboard = [5, 10, 20, 30, 60];
export type Preferences = typeof defaults;

export function loadSettings(): Preferences {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "{}");
    return {
      autoSave: typeof saved.autoSave === "boolean" ? saved.autoSave : defaults.autoSave,
      backgroundSync: typeof saved.backgroundSync === "boolean" ? saved.backgroundSync : defaults.backgroundSync,
      idleMinutes: idle.includes(saved.idleMinutes) ? saved.idleMinutes : defaults.idleMinutes,
      clipboardSeconds: clipboard.includes(saved.clipboardSeconds) ? saved.clipboardSeconds : defaults.clipboardSeconds,
    };
  } catch {
    return defaults;
  }
}

export function PreferencesDialog({
  settings,
  onSave,
  onClose,
}: {
  settings: Preferences;
  onSave: (settings: Preferences) => void;
  onClose: () => void;
}) {
  const [values, set] = useState(settings);
  const [error, setError] = useState("");
  function save() {
    try {
      localStorage.setItem(key, JSON.stringify(values));
    } catch {
      setError("Не удалось записать настройки на этом компьютере.");
      return;
    }
    onSave(values);
    onClose();
  }
  return (
    <Dialog
      open
      title="Настройки"
      description="Для всех баз на этом компьютере"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Отмена
          </Button>
          <Button variant="primary" onClick={save}>
            Применить
          </Button>
        </>
      }
    >
      <div className="space-y-5 text-sm">
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            className="mt-1"
            checked={values.autoSave}
            onChange={(e) => set({ ...values, autoSave: e.target.checked })}
          />
          <span>
            Автосохранение на диск
            <small className="mt-1 block text-muted-foreground">
              После подтверждения правки сохраняется вся база KDBX 4.1. Для других версий потребуется отдельное
              действие.
            </small>
          </span>
        </label>
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            className="mt-1"
            checked={values.backgroundSync}
            onChange={(e) => set({ ...values, backgroundSync: e.target.checked })}
          />
          <span>
            Получать обновления из облака в фоне
            <small className="mt-1 block text-muted-foreground">
              Только для привязанных баз. После сохранения изменения отправляются в облако и при выключенной опции.
            </small>
          </span>
        </label>
        <div className="space-y-3 border-t border-border pt-4">
          {(
            [
              ["idleMinutes", "Блокировать при бездействии", idle, "мин"],
              ["clipboardSeconds", "Очищать скопированный секрет", clipboard, "с"],
            ] as const
          ).map(([field, label, choices, unit]) => (
            <label key={field} className="flex items-center justify-between gap-3">
              {label}
              <select
                className="rounded-md border border-input bg-background px-2 py-1.5"
                value={values[field]}
                onChange={(e) => set({ ...values, [field]: Number(e.target.value) })}
              >
                {choices.map((n) => (
                  <option key={n} value={n}>
                    {n} {unit}
                  </option>
                ))}
              </select>
            </label>
          ))}
        </div>
        {error && (
          <p role="alert" className="text-destructive">
            {error}
          </p>
        )}
      </div>
    </Dialog>
  );
}
