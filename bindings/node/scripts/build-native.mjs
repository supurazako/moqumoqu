import { cpSync, existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const packageRoot = path.resolve(here, "..");
const repoRoot = path.resolve(packageRoot, "..", "..");
const cargo = spawnSync("cargo", ["build", "-p", "moqumoqu-node"], {
  cwd: repoRoot,
  stdio: "inherit",
});
if (cargo.status !== 0) process.exit(cargo.status ?? 1);
const libName =
  process.platform === "win32"
    ? "moqumoqu_node.dll"
    : process.platform === "darwin"
      ? "libmoqumoqu_node.dylib"
      : "libmoqumoqu_node.so";
const source = path.resolve(repoRoot, "target", "debug", libName);
if (!existsSync(source)) {
  console.error(`native library not found: ${source}`);
  process.exit(1);
}
const target = path.resolve(packageRoot, "moqumoqu-node.node");
cpSync(source, target);
console.log(`copied ${source} -> ${target}`);
