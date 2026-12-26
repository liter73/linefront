/**
 * Собирает лицензии всех чужих частей, которые попадают в программу, в dist/licenses.txt.
 * Их авторы разрешают распространять код вместе с этими текстами. Запускается после сборки страниц.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

interface Part {
  name: string;
  license: string;
  folder: string;
}

const app = fileURLToPath(new URL("..", import.meta.url));

/** Крейты, которые попадают в программу для Windows. */
function crates(): Part[] {
  const args = ["metadata", "--format-version=1", "--locked", "--filter-platform=x86_64-pc-windows-msvc"];
  const { packages, resolve } = JSON.parse(
    execFileSync("cargo", args, { cwd: app, encoding: "utf8", maxBuffer: 2 ** 28 }),
  ) as {
    packages: { id: string; name: string; version: string; license: string; source: string | null; manifest_path: string }[];
    resolve: { nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] };
  };
  const nodes = new Map(resolve.nodes.map((node) => [node.id, node]));
  const found = new Set<string>();
  const queue = packages.filter(({ name }) => name === "linefront-app").map(({ id }) => id);
  for (let id = queue.pop(); id; id = queue.pop()) {
    if (found.has(id)) continue;
    found.add(id);
    // Части, нужные только для сборки и проверок, в программу не попадают.
    const deps = nodes.get(id)!.deps.filter(({ dep_kinds }) => dep_kinds.some(({ kind }) => kind === null));
    queue.push(...deps.map(({ pkg }) => pkg));
  }
  return packages
    .filter(({ id, source }) => source !== null && found.has(id))
    .map(({ name, version, license, manifest_path }) => ({
      name: `${name} ${version}`,
      license,
      folder: dirname(manifest_path),
    }));
}

/** Пакеты, из которых собраны страницы. */
function packages(): Part[] {
  const lock = JSON.parse(readFileSync(join(app, "package-lock.json"), "utf8")) as {
    packages: Record<string, { version: string; license?: string; dev?: boolean; optional?: boolean }>;
  };
  return Object.entries(lock.packages)
    .filter(([path, { dev }]) => path && !dev && existsSync(join(app, path)))
    .map(([path, { version, license }]) => ({
      name: `${path.split("node_modules/").pop()} ${version}`,
      license: license ?? "",
      folder: join(app, path),
    }));
}

const parts = [...packages(), ...crates()];
// Одинаковые тексты записываются один раз, со списком всех, к кому они относятся.
const texts = new Map<string, string[]>();
const silent: string[] = [];
for (const { name, license, folder } of parts) {
  const files = readdirSync(folder).filter((file) => /^(licen[cs]e|copying|notice|copyright)/i.test(file));
  if (files.length === 0) silent.push(`${name}: ${license}`);
  for (const file of files) {
    const text = readFileSync(join(folder, file), "utf8").replaceAll("\r", "").trim();
    texts.set(text, [...(texts.get(text) ?? []), name]);
  }
}
const line = "=".repeat(78);
const source =
  "Исходный код каждой части открыт. Части на Rust лежат на https://crates.io, части страниц на\n" +
  "https://www.npmjs.com: искать по имени и номеру версии из списка.\n";
const body = [...texts].map(([text, names]) => `${line}\n${names.join("\n")}\n${line}\n\n${text}\n`);
if (silent.length > 0) {
  body.unshift(`${line}\nБез отдельного текста, указана только лицензия\n${line}\n\n${silent.join("\n")}\n`);
}
writeFileSync(join(app, "dist/licenses.txt"), [source, ...body].join("\n"));
console.log(`Лицензии: ${parts.length} частей, ${texts.size} текстов, без текста ${silent.length}`);
