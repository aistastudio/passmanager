import { FolderPlus, KeyRound, Layers, Lock, Plus } from "lucide-react";

import { Button } from "./ui/Button";

interface WelcomeProps {
  onAddVaults: () => void;
  onCreateVault: () => void;
  onOpenCloud: () => void;
}

const features = [
  {
    icon: Layers,
    title: "Несколько баз сразу",
    description: "Все открытые базы в одном списке, поиск работает по всем сразу.",
  },
  {
    icon: KeyRound,
    title: "TOTP и вложения",
    description: "Коды двухфакторной аутентификации и файлы внутри записей.",
  },
  {
    icon: Lock,
    title: "Пароли не попадают в буфер надолго",
    description: "Время очистки буфера обмена можно выбрать в настройках.",
  },
];

export function Welcome({ onAddVaults, onCreateVault, onOpenCloud }: WelcomeProps) {
  return (
    <div className="flex flex-1 items-center justify-center p-8">
      <div className="w-full max-w-lg space-y-6 text-center">
        <span className="mx-auto flex h-12 w-12 items-center justify-center rounded-xl bg-primary text-primary-foreground">
          <KeyRound className="h-6 w-6" aria-hidden="true" />
        </span>
        <div className="space-y-2">
          <h1 className="text-xl font-semibold tracking-tight">Добавьте первую базу</h1>
          <p className="text-sm leading-relaxed text-muted-foreground">
            Passmanager работает с файлами <span className="font-mono">.kdbx</span> — форматом KeePass и KeePassXC.
            Файлы остаются у вас на диске, приложение только читает и сохраняет их.
          </p>
        </div>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <Button variant="primary" onClick={onAddVaults}>
            <FolderPlus className="h-4 w-4" aria-hidden="true" />
            Выбрать файл .kdbx
          </Button>
          <Button variant="secondary" onClick={onCreateVault}>
            <Plus className="h-4 w-4" aria-hidden="true" />
            Создать новую базу
          </Button>
        </div>
        <Button variant="ghost" onClick={onOpenCloud}>
          Подключить базу из облака
        </Button>
        <ul className="grid gap-3 text-left sm:grid-cols-3">
          {features.map((feature) => {
            const Icon = feature.icon;
            return (
              <li key={feature.title} className="rounded-lg border border-border bg-card p-3">
                <Icon className="h-4 w-4 text-primary" aria-hidden="true" />
                <p className="mt-2 text-xs font-medium">{feature.title}</p>
                <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{feature.description}</p>
              </li>
            );
          })}
        </ul>
      </div>
    </div>
  );
}
