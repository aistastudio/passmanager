import { useState } from "react";
import type { GroupDto } from "../lib/types";
import { Dialog } from "./ui/Dialog";
import { Button } from "./ui/Button";

export type DeletedItem = { kind: "entry" | "group"; id: string; vaultId: string; name: string };
export type UndoDeletion = DeletedItem & { parentId: string };

export function parentOf(group: GroupDto, id: string): string | undefined {
  for (const child of group.children) {
    if (child.id === id) return group.id;
    const result = parentOf(child, id);
    if (result) return result;
  }
}

function targets(group: GroupDto, path = ""): { id: string; label: string }[] {
  if (group.isRecycleBin) return [];
  return [
    { id: group.id, label: path || "Корень базы" },
    ...group.children.flatMap((child) => targets(child, path ? path + " / " + child.name : child.name)),
  ];
}

export function RestoreDialog({
  item,
  root,
  busy,
  onClose,
  onRestore,
}: {
  item: DeletedItem;
  root: GroupDto;
  busy: boolean;
  onClose: () => void;
  onRestore: (id: string) => void;
}) {
  const [folder, choose] = useState(root.id);
  return (
    <Dialog
      open
      title={item.kind === "entry" ? "Восстановить запись" : "Восстановить группу"}
      onClose={() => {
        if (!busy) onClose();
      }}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            Отмена
          </Button>
          <Button variant="primary" onClick={() => onRestore(folder)} disabled={busy}>
            {busy ? "Восстанавливаем…" : "Восстановить"}
          </Button>
        </>
      }
    >
      <p className="mb-4 break-words text-sm">
        «{item.name}»{item.kind === "group" && " вместе со всеми вложенными записями"}
      </p>
      <label className="block text-sm">
        Куда восстановить
        <select
          value={folder}
          disabled={busy}
          onChange={(e) => choose(e.target.value)}
          data-autofocus
          className="mt-2 block h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
        >
          {targets(root).map((t) => (
            <option key={t.id} value={t.id}>
              {t.label}
            </option>
          ))}
        </select>
      </label>
    </Dialog>
  );
}
