/** Запускает программу без её окна и открывает её страницы в обычном браузере. */
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";

const root = (path: string) => fileURLToPath(new URL(`../../${path}`, import.meta.url));
const PROGRAM = root(`target/release/examples/bridge${process.platform === "win32" ? ".exe" : ""}`);

export interface Bridge {
  url: string;
  /** Папка с мирами, своя у каждой проверки. */
  worlds: string;
  stop(): Promise<void>;
}

export async function startBridge(): Promise<Bridge> {
  const folder = mkdtempSync(join(tmpdir(), "linefront-"));
  const worlds = join(folder, "миры");
  mkdirSync(worlds);
  const program = spawn(PROGRAM, [root("app/dist"), worlds], { stdio: ["ignore", "pipe", "inherit"] });
  const [url] = (await once(createInterface(program.stdout), "line")) as [string];
  return {
    url,
    worlds,
    async stop() {
      program.kill();
      await once(program, "exit");
      // Windows отпускает файлы закрытой программы не сразу.
      rmSync(folder, { recursive: true, maxRetries: 20, retryDelay: 100 });
    },
  };
}

/** Ставит на место программы посредника: те же просьбы уходят ему по сети. */
export async function connect(page: Page, url: string): Promise<void> {
  await page.addInitScript(() => {
    const invoke = async (command: string, args: { request: unknown }) => {
      // Окна выбора файла в браузере нет, поэтому проверка заранее говорит, какой файл выбран.
      if (command !== "ask") return (window as { chosen?: string }).chosen ?? null;
      const answer = await fetch("/ask", { method: "POST", body: JSON.stringify(args.request) });
      if (!answer.ok) throw await answer.text();
      return answer.arrayBuffer();
    };
    Object.assign(window, { __TAURI_INTERNALS__: { invoke } });
  });
  await page.goto(url);
}
