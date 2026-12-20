import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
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

function posixRelative(path) {
  return relative(frontend, path).split(sep).join("/");
}

const lock = join(frontend, "pnpm-lock.yaml");
try {
  statSync(lock);
} catch {
  console.error("frontend/pnpm-lock.yaml is missing; the operator console build is not locked");
  process.exit(1);
}

const inputs = [
  join(frontend, "index.html"),
  join(frontend, "package.json"),
  join(frontend, "tsconfig.json"),
  join(frontend, "vite.config.ts"),
  join(frontend, "vitest.config.ts"),
  lock,
  ...walk(join(frontend, "src")),
  ...walk(join(frontend, "scripts")),
].sort((left, right) => {
  const a = posixRelative(left);
  const b = posixRelative(right);
  return a < b ? -1 : a > b ? 1 : 0;
});

const hash = createHash("sha256");
for (const path of inputs) {
  hash.update(posixRelative(path));
  hash.update("\0");
  hash.update(readFileSync(path));
  hash.update("\0");
}
const digest = hash.digest("hex");
if (printOnly) process.stdout.write(digest);
else writeFileSync(join(dist, "source.sha256"), digest + "\n");
