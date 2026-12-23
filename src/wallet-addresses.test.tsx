// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import type { WalletAddress } from "./lib/types";

const phrase = "abandon ".repeat(11) + "about";
const rows = (index: number): WalletAddress[] => [
  { variant: "evm", address: "evm-" + index, path: `m/44'/60'/0'/0/${index}` },
  { variant: "ledger", address: "ledger-" + index, path: `m/44'/60'/${index}'/0/0` },
  { variant: "solana", address: "solana-" + index, path: `m/44'/501'/${index}'/0'` },
  { variant: "tron", address: "tron-" + index, path: `m/44'/195'/0'/0/${index}` },
  { variant: "segwit", address: "segwit-" + index, path: `m/84'/0'/0'/0/${index}` },
  { variant: "taproot", address: "taproot-" + index, path: `m/86'/0'/0'/0/${index}` },
];
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const tick = (ms = 350) => act(async () => vi.advanceTimersByTimeAsync(ms));

beforeEach(async () => {
  vi.useFakeTimers();
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
  render(<App />);
  await tick(0);
  click(/^Личное/);
  click("Новая");
  fireEvent.click(screen.getByRole("radio", { name: /Кошелёк/ }));
  change("Название", "Тестовый кошелёк");
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("справка использует нормализованную фразу и сохраняет выбранный путь при листании", async () => {
  const request = vi.spyOn(api, "walletAddresses").mockImplementation(async (_, i) => rows(i));
  const copy = vi.spyOn(api, "copySecret").mockResolvedValue(undefined);
  change("Seed-фраза", "abandon ".repeat(11));
  await tick();
  expect(request).not.toHaveBeenCalled();
  change("Seed-фраза", "  " + phrase.toUpperCase().replace(/ /g, "   ") + "  ");
  await tick(150);
  expect(request).not.toHaveBeenCalled();
  await tick();
  expect(request).toHaveBeenCalledExactlyOnceWith(phrase, 0);
  for (const address of ["evm-0", "solana-0", "segwit-0", "tron-0"]) expect(screen.getByText(address)).toBeTruthy();
  expect((screen.getByRole("button", { name: "Предыдущий индекс" }) as HTMLButtonElement).disabled).toBe(true);
  change("Вариант пути для Ethereum / EVM", "ledger");
  change("Вариант пути для Bitcoin", "taproot");
  click("Следующий индекс");
  expect(screen.queryByText("ledger-0")).toBeNull();
  expect(screen.queryByRole("button", { name: "Скопировать адрес Bitcoin" })).toBeNull();
  await tick();
  expect(request).toHaveBeenLastCalledWith(phrase, 1);
  expect(screen.getByText("ledger-1")).toBeTruthy();
  expect(screen.getByText("m/44'/60'/1'/0/0")).toBeTruthy();
  expect(screen.getByText("taproot-1")).toBeTruthy();
  click("Скопировать адрес Bitcoin");
  await tick(0);
  expect(copy).toHaveBeenCalledExactlyOnceWith("taproot-1", 0);
  fireEvent.blur(window);
  expect(screen.queryByText("taproot-1")).toBeNull();
  expect(screen.getByLabelText("Seed-фраза").getAttribute("type")).toBe("password");
});

test("после смены фразы ответы старого запроса отброшены, ошибки не раскрывают секрет", async () => {
  let finish!: (value: WalletAddress[]) => void;
  vi.spyOn(api, "walletAddresses")
    .mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }))
    .mockRejectedValueOnce({ code: "invalid_mnemonic", message: phrase })
    .mockRejectedValueOnce(new Error(phrase));
  change("Seed-фраза", phrase);
  await tick();
  change("Seed-фраза", "abandon ".repeat(12));
  await tick();
  await act(async () => finish(rows(0)));
  expect(screen.getByText(/не прошла проверку BIP-39/)).toBeTruthy();
  expect(screen.queryByText("evm-0")).toBeNull();
  change("Seed-фраза", phrase);
  await tick();
  expect(screen.getByText(/Не удалось рассчитать/)).toBeTruthy();
  expect(document.body.textContent).not.toContain(phrase);
  change("Seed-фраза", "");
  expect(screen.queryByRole("region", { name: "Адреса кошелька" })).toBeNull();
});

test("справочные адреса не записываются в базу, в карточке их можно показать отдельно", async () => {
  const request = vi.spyOn(api, "walletAddresses").mockResolvedValue(rows(0));
  const create = vi.spyOn(api, "createEntry");
  change("Seed-фраза", phrase);
  await tick();
  expect(screen.getByText("evm-0")).toBeTruthy();
  expect((screen.getByLabelText("Адрес кошелька") as HTMLInputElement).value).toBe("");
  expect((screen.getByLabelText("Путь деривации") as HTMLInputElement).value).toBe("");
  click("Создать");
  await tick();
  expect(create.mock.calls[0][2].customFields).toEqual([{ key: "Seed phrase", value: phrase, protected: true }]);
  expect(request).toHaveBeenCalledTimes(1);
  const card = within(screen.getByRole("article"));
  expect(card.queryByText("evm-0")).toBeNull();
  fireEvent.click(card.getByRole("button", { name: "Адреса кошелька" }));
  await tick();
  expect(card.getByText("evm-0")).toBeTruthy();
  expect(card.getByLabelText("Seed-фраза скрыта")).toBeTruthy();
  expect(JSON.stringify(localStorage)).not.toContain(phrase);
  expect(JSON.stringify(localStorage)).not.toContain("evm-0");
});

test("смена фразы сбрасывает индекс, не меняет ручные поля и не принимает запоздалый адрес", async () => {
  let finish!: (value: WalletAddress[]) => void;
  const request = vi.spyOn(api, "walletAddresses")
    .mockResolvedValueOnce(rows(0))
    .mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }))
    .mockResolvedValueOnce(rows(0));
  change("Адрес кошелька", "manual-address");
  change("Путь деривации", "m/44'/60'/15'/0/0");
  change("Seed-фраза", phrase);
  await tick();
  change("Вариант пути для Ethereum / EVM", "ledger");
  click("Следующий индекс");
  await tick();
  const nextPhrase = "legal winner thank year wave sausage worth useful legal winner thank yellow";
  change("Seed-фраза", nextPhrase);
  await tick();
  expect(request).toHaveBeenLastCalledWith(nextPhrase, 0);
  expect(screen.getByText("Индекс 0")).toBeTruthy();
  await act(async () => finish(rows(1)));
  expect(screen.queryByText("ledger-1")).toBeNull();
  expect((screen.getByLabelText("Адрес кошелька") as HTMLInputElement).value).toBe("manual-address");
  expect((screen.getByLabelText("Путь деривации") as HTMLInputElement).value).toBe("m/44'/60'/15'/0/0");
});
