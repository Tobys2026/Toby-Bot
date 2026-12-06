// Copies the Monaco editor (Microsoft, MIT) from node_modules into src/vendor/monaco so the
// app can load it locally (the CSP allows no CDNs). Runs after `npm install`.
//
// Workers get stable names (vendor/monaco/workers/<label>.worker.js) because the published
// files carry content hashes that change between versions.
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, copyFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(root, "node_modules", "monaco-editor", "min", "vs");
const dest = join(root, "src", "vendor", "monaco");

if (!existsSync(src)) {
  console.error("monaco-editor is not installed; run `npm install` first.");
  process.exit(1);
}
rmSync(dest, { recursive: true, force: true });
cpSync(src, join(dest, "vs"), { recursive: true });

const assets = join(src, "assets");
const workers = join(dest, "workers");
mkdirSync(workers, { recursive: true });
for (const label of ["editor", "json", "css", "html", "ts"]) {
  const file = readdirSync(assets).find((f) => f.startsWith(`${label}.worker-`) && f.endsWith(".js"));
  if (!file) {
    console.error(`Missing ${label} worker in monaco-editor/min/vs/assets`);
    process.exit(1);
  }
  copyFileSync(join(assets, file), join(workers, `${label}.worker.js`));
}
console.log(`Monaco copied to ${dest}`);
