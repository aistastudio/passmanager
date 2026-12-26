import { useId, useState, type FormEvent } from "react";
import { t } from "../i18n";
import { bulkText, type BulkControls, type BulkRequest } from "../lib/bulk";
import { isAppError } from "../lib/format";
import type { GroupDto } from "../lib/types";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

type Action = BulkRequest["action"];
type ActionKind = Action["kind"];

function destinations(group: GroupDto, parentPath: string[] = []): { id: string; label: string }[] {
  if (group.isRecycleBin) return [];
  const path = [...parentPath, group.name];
  return [{ id: group.id, label: path.join(" / ") }, ...group.children.flatMap((child) => destinations(child, path))];
}

const selectClass = "h-9 w-full rounded-md border border-input bg-background px-2 text-sm text-foreground";

export function BulkEntryDialog({ bulk, entryIds, valid, onClose, onDone }: {
  bulk: BulkControls;
  entryIds: string[];
  valid: boolean;
  onClose: () => void;
  onDone: () => void;
}) {
  const formId = useId();
  const [kind, setKind] = useState<ActionKind>("move");
  const [targetId, setTargetId] = useState("");
  const [groupId, setGroupId] = useState("");
  const [tagInput, setTagInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"apply" | "stale" | null>(null);
  const knownEntries = new Set(bulk.source.entries.map((entry) => entry.id));
  const stale = !valid || entryIds.some((id) => !knownEntries.has(id));
  const targets = Object.values(bulk.targets)
    .filter(({ vault }) => !vault.locked && !vault.missing && vault.id !== bulk.source.vault.id);
  const target = kind === "copy" ? targets.find(({ vault }) => vault.id === targetId) : bulk.source;
  const groups = target ? destinations(target.root) : [];
  const hasGroup = groups.some(({ id }) => id === groupId);
  const tags = tagInput.split(/[,;\t]/).map((tag) => tag.trim()).filter(Boolean);
  const permanent = !bulk.source.recycleBinEnabled;
  const disabled = busy || bulk.disabled || stale;
  const canSubmit = !disabled && (
    kind === "delete" || (kind === "tags" ? tags.length > 0 : hasGroup)
  );

  function getAction(): Action {
    switch (kind) {
      case "copy": return { kind, targetVaultId: targetId, groupId };
      case "move": return { kind, groupId };
      case "tags": return { kind, tags };
      case "delete": return { kind, permanent };
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!canSubmit) return;
    setError(null);
    setBusy(true);
    try {
      await bulk.onApply({ vaultId: bulk.source.vault.id, entryIds, action: getAction() });
      onDone();
    } catch (cause) {
      const code = isAppError(cause) ? cause.code : null;
      setError(code === "stale" || code === "locked" || code === "not_found" ? "stale" : "apply");
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      open
      title={bulkText("Действия с выбранными записями")}
      description={bulkText("Выбрано — {0}", entryIds.length)}
      onClose={onClose}
      busy={busy}
      footer={
        <>
          <Button onClick={onClose} variant="ghost" disabled={busy}>{t("Отмена")}</Button>
          <Button form={formId} type="submit" variant={kind === "delete" ? "destructive" : "primary"} disabled={!canSubmit} aria-busy={busy}>
            {kind === "delete" ? t(permanent ? "Удалить навсегда" : "В корзину") : t("Применить")}
          </Button>
        </>
      }
    >
      <form id={formId} className="space-y-3" onSubmit={(event) => void submit(event)}>
        <Field label={bulkText("Действие")} htmlFor={formId + "-action"}>
          <select
            id={formId + "-action"}
            className={selectClass}
            value={kind}
            disabled={disabled}
            data-autofocus
            onChange={(event) => {
              setKind(event.target.value as ActionKind);
              setError(null);
              setGroupId("");
              setTargetId("");
            }}
          >
            <option value="move">{bulkText("Переместить в группу")}</option>
            <option value="tags">{bulkText("Добавить теги")}</option>
            <option value="copy" disabled={targets.length === 0}>{bulkText("Копировать в другую базу")}</option>
            <option value="delete">{bulkText("Удалить записи")}</option>
          </select>
        </Field>
        {kind === "copy" && (
          <Field label={bulkText("Куда копировать")} htmlFor={formId + "-vault"}>
            <select
              id={formId + "-vault"}
              className={selectClass}
              value={target?.vault.id ?? ""}
              disabled={disabled}
              onChange={(event) => {
                setTargetId(event.target.value);
                setGroupId("");
                setError(null);
              }}
            >
              <option value="">{bulkText("Выберите базу")}</option>
              {targets.map(({ vault }) => <option key={vault.id} value={vault.id}>{vault.name} — {vault.path}</option>)}
            </select>
          </Field>
        )}
        {(kind === "move" || kind === "copy") && (
          <Field label={bulkText("В какую группу")} htmlFor={formId + "-group"}>
            <select
              id={formId + "-group"}
              className={selectClass}
              value={hasGroup ? groupId : ""}
              disabled={disabled || !target}
              onChange={(event) => { setGroupId(event.target.value); setError(null); }}
            >
              <option value="">{bulkText("Выберите группу")}</option>
              {groups.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
            </select>
          </Field>
        )}
        {kind === "copy" && target && (
          <div className="space-y-1 text-sm">
            <p className="break-all font-medium">{target.vault.path}</p>
            <p>{bulkText("В эту базу попадут также вложения и история записей, включая прежние пароли.")}</p>
          </div>
        )}
        {kind === "tags" && (
          <Field label={bulkText("Теги через запятую")} htmlFor={formId + "-tags"}>
            <Input id={formId + "-tags"} value={tagInput} disabled={disabled} onChange={(event) => setTagInput(event.target.value)} />
          </Field>
        )}
        {kind === "delete" && (
          <p className="text-sm">{bulkText(permanent
            ? "Выбранные записи и их вложения будут удалены навсегда."
            : "Выбранные записи переместятся в корзину базы.")}</p>
        )}
        {(stale || error) && (
          <p role="alert" className="text-sm text-destructive">
            {bulkText(stale || error === "stale" ? "Записи или выбранная база изменились. Проверьте выбор." : "Не удалось выполнить действие.")}
          </p>
        )}
      </form>
    </Dialog>
  );
}
