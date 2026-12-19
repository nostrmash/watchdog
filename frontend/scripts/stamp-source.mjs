import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const frontend = join(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(frontend, "../crates/watchdog-engine/ui-dist");
const printOnly = process.argv.includes("--print");

function walk(dir, files = []) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, files);
    else files.push(path);
  }
  return files;
}

const inputs = [
  join(frontend, "index.html"),
  join(frontend, "package.json"),
  join(frontend, "tsconfig.json"),
  join(frontend, "vite.config.ts"),
  join(frontend, "vitest.config.ts"),
  ...walk(join(frontend, "src")),
  ...walk(join(frontend, "scripts")),
];
const lock = join(frontend, "pnpm-lock.yaml");
try {
  statSync(lock);
  inputs.push(lock);
} catch {
  /* The lockfile is written by the first install. */
}

const hash = createHash("sha256");
for (const path of inputs.sort()) {
  hash.update(relative(frontend, path));
  hash.update("\0");
  hash.update(readFileSync(path));
  hash.update("\0");
}
const digest = hash.digest("hex");
if (printOnly) process.stdout.write(digest);
else writeFileSync(join(dist, "source.sha256"), digest + "\n");
