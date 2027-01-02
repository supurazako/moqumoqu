#!/usr/bin/env node
// Build the static browser bundle for sharing. Only runtime files are copied;
// credentials, repository metadata and development-only files are excluded.
// Usage: node tools/build-share.mjs

import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const out = join(root, "dist", "share");
const webDist = join(root, "bindings", "web", "dist");

if (
  !existsSync(join(webDist, "index.js")) ||
  !existsSync(join(webDist, "wasm", "moqumoqu_wasm.js"))
) {
  console.error("Web SDK is not built yet. Run:");
  console.error("  npm --prefix bindings/web run build");
  process.exit(1);
}

rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

cpSync(webDist, join(out, "bindings", "web", "dist"), { recursive: true });

const pages = [
  ["examples/personal-web", ["index.html", "style.css"]],
  ["examples/live-video", ["index.html", "style.css", "frames.js", "embed.html"]],
];
for (const [directory, files] of pages) {
  const destination = join(out, directory);
  mkdirSync(destination, { recursive: true });
  for (const file of files) {
    cpSync(join(root, directory, file), join(destination, file));
  }
}

writeFileSync(
  join(out, "index.html"),
  `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Moqumoqu</title>
</head>
<body>
  <p><a href="./examples/personal-web/">Open Moqumoqu</a></p>
  <script>location.replace("./examples/personal-web/" + location.search + location.hash);</script>
</body>
</html>
`,
  "utf8"
);

console.log(`built ${out}`);
console.log("serve it with: node tools/serve-static.mjs 8080 dist/share");
