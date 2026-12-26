// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { PasswordReport } from "./components/PasswordReport";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import type { PasswordFinding } from "./lib/types";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function snapshots() {
  const mock = createMockApi();
  return {
    "vault-personal": await mock.vaultSnapshot("vault-personal"),
    "vault-work": await mock.unlockVault("vault-work", "test"),
  };
}

function finding(vaultId: string, entryId: string, issues: Partial<PasswordFinding>): PasswordFinding {
  return { vaultId, entryId, accessId: null, weak: false, reused: false, expired: false,
    stale: false, rotationOverdue: false, rotationUpcoming: false, sshKeyReused: false, missingTotp: false, ...issues };
}

const github = finding("vault-personal", "e-github", { weak: true, reused: true });
const user = finding("vault-work", "w-prod", { accessId: "9", reused: true });
const expired = finding("vault-personal", "e-gosuslugi", { expired: true });
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

test("the report renders only live snapshot entries, filters problems and navigates to the exact access", async () => {
  const source = await snapshots();
  const report = vi
    .spyOn(api, "passwordReport")
    .mockResolvedValue([
      github,
      user,
      expired,
      finding("vault-personal", "e-draft", { weak: true }),
      finding("vault-personal", "missing-entry", { weak: true }),
      finding("missing-vault", "missing-entry", { weak: true }),
    ]);
  const detail = vi.spyOn(api, "entryDetail");
  const onSelect = vi.fn();
  const onClose = vi.fn();
  render(<PasswordReport snapshots={source} onClose={onClose} onSelect={onSelect} />);

  await screen.findByText("GitHub");
  expect(screen.getByText("Прод-сервер")).toBeTruthy();
  expect(screen.getByText("Госуслуги")).toBeTruthy();
  expect(screen.queryByText("Черновик")).toBeNull();
  expect(screen.queryByText(/missing-entry|missing-vault/)).toBeNull();
  expect(screen.queryByText(/hunter2|octocat|prod-ssh-pass|monitor/)).toBeNull();
  expect(detail).not.toHaveBeenCalled();
  expect(report).toHaveBeenCalledExactlyOnceWith();

  click("Слабые (1)");
  expect(screen.getByText("GitHub")).toBeTruthy();
  expect(screen.queryByText("Прод-сервер")).toBeNull();
  expect(screen.queryByText("Госуслуги")).toBeNull();
  click("Открыть GitHub");
  expect(onSelect).toHaveBeenCalledWith("vault-personal", "e-github", undefined);

  click("Повторяются (2)");
  expect(screen.getByText(/Пользователь №9/)).toBeTruthy();
  click(/Открыть Прод-сервер.*Пользователь №9/);
  expect(onSelect).toHaveBeenCalledWith("vault-work", "w-prod", "9");

  click("Просроченные (1)");
  expect(screen.getByText("Госуслуги")).toBeTruthy();
  expect(screen.queryByText("GitHub")).toBeNull();
  click("Готово");
  expect(onClose).toHaveBeenCalledOnce();
});

test("credential checks filter by issue and keep the affected host access selectable", async () => {
  const source = await snapshots();
  vi.spyOn(api, "passwordReport").mockResolvedValue([
    { ...github, stale: true, missingTotp: true },
    { ...user, rotationUpcoming: true, sshKeyReused: true },
    { ...user, accessId: "2", rotationOverdue: true },
  ]);
  const onSelect = vi.fn();
  render(<PasswordReport snapshots={source} onClose={vi.fn()} onSelect={onSelect} />);

  await screen.findByText("Ротация в ближайшие 30 дней");
  click("Скоро ротация (1)");
  expect(screen.queryByText("GitHub")).toBeNull();
  expect(screen.getByText("Повтор SSH-ключа")).toBeTruthy();
  click(/Открыть Прод-сервер.*Пользователь №9/);
  expect(onSelect).toHaveBeenLastCalledWith("vault-work", "w-prod", "9");

  click("Ротация просрочена (1)");
  click(/Открыть Прод-сервер.*Пользователь №2/);
  expect(onSelect).toHaveBeenLastCalledWith("vault-work", "w-prod", "2");

  click("Без TOTP (1)");
  expect(screen.getByText("Нет TOTP")).toBeTruthy();
  expect(screen.getByText("Пароль без изменений год или дольше")).toBeTruthy();
  expect(screen.queryByText("Прод-сервер")).toBeNull();
});

test("locked and removed snapshots do not retain navigable findings or outdated titles", async () => {
  const source = await snapshots();
  vi.spyOn(api, "passwordReport").mockResolvedValue([github, user, expired]);
  const onSelect = vi.fn();
  const onClose = vi.fn();
  const view = render(<PasswordReport snapshots={source} onClose={onClose} onSelect={onSelect} />);
  await screen.findByText("Прод-сервер");
  const personal = source["vault-personal"];
  const work = source["vault-work"];
  view.rerender(
    <PasswordReport
      snapshots={{
        "vault-personal": {
          ...personal,
          entries: personal.entries
            .filter((entry) => entry.id !== expired.entryId)
            .map((entry) => (entry.id === github.entryId ? { ...entry, title: "Новый заголовок" } : entry)),
        },
        "vault-work": { ...work, vault: { ...work.vault, locked: true } },
      }}
      onClose={onClose}
      onSelect={onSelect}
    />,
  );
  await screen.findByText("Новый заголовок");
  expect(screen.queryByText("GitHub")).toBeNull();
  expect(screen.queryByText("Госуслуги")).toBeNull();
  expect(screen.queryByText("Прод-сервер")).toBeNull();
  click("Открыть Новый заголовок");
  expect(onSelect).toHaveBeenCalledExactlyOnceWith("vault-personal", "e-github", undefined);
});

test("loading, safe error, retry and empty findings use distinct states", async () => {
  const source = await snapshots();
  let reject!: (error: Error) => void;
  const report = vi
    .spyOn(api, "passwordReport")
    .mockImplementationOnce(
      () =>
        new Promise((_, fail) => {
          reject = fail;
        }),
    )
    .mockResolvedValueOnce([]);
  render(<PasswordReport snapshots={source} onClose={vi.fn()} onSelect={vi.fn()} />);
  expect(screen.getByRole("status").textContent).toBe("Проверяем пароли…");
  await act(async () => reject(new Error("secret-do-not-show")));
  expect(screen.getByRole("alert").textContent).toBe("Не удалось проверить пароли.");
  expect(screen.queryByText(/secret-do-not-show/)).toBeNull();
  click("Повторить проверку");
  await screen.findByText("Проблем не обнаружено.");
  expect(report).toHaveBeenCalledTimes(2);
});

test("a superseded in-flight report cannot replace the report for the current snapshots", async () => {
  const source = await snapshots();
  let finish!: (result: PasswordFinding[]) => void;
  const report = vi
    .spyOn(api, "passwordReport")
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue([expired]);
  const onSelect = vi.fn();
  const onClose = vi.fn();
  const view = render(<PasswordReport snapshots={source} onClose={onClose} onSelect={onSelect} />);
  view.rerender(
    <PasswordReport snapshots={{ "vault-personal": source["vault-personal"] }} onClose={onClose} onSelect={onSelect} />,
  );
  await screen.findByText("Госуслуги");
  await act(async () => finish([github, user]));
  await waitFor(() => expect(report).toHaveBeenCalledTimes(2));
  expect(screen.getByText("Госуслуги")).toBeTruthy();
  expect(screen.queryByText("GitHub")).toBeNull();
  expect(screen.queryByText("Прод-сервер")).toBeNull();
});

test("не показывает чистый отчёт при отсутствии снимка открытой базы", async () => {
  const source = await snapshots();
  vi.spyOn(api, "passwordReport").mockResolvedValue([]);
  render(<PasswordReport snapshots={source} incomplete onClose={vi.fn()} onSelect={vi.fn()} />);
  await screen.findByText(/Отчёт неполный/);
  expect(screen.queryByText("Проблем не обнаружено.")).toBeNull();
});
