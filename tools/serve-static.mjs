#!/usr/bin/env node
// Dependency-free static file server for local Moqumoqu demos.
// Usage: node tools/serve-static.mjs <port> <root>

import { createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, resolve, sep } from "node:path";

const [portArg, rootArg = "."] = process.argv.slice(2);
const port = Number(portArg);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  console.error("usage: node tools/serve-static.mjs <port> <root>");
  process.exit(1);
}
const root = resolve(rootArg);

const MIME_TYPES = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".mjs", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".wasm", "application/wasm"],
  [".der", "application/pkix-cert"],
  [".svg", "image/svg+xml"],
  [".png", "image/png"],
  [".jpg", "image/jpeg"],
  [".jpeg", "image/jpeg"],
  [".ico", "image/x-icon"],
  [".txt", "text/plain; charset=utf-8"],
  [".md", "text/markdown; charset=utf-8"],
]);

function send(response, status, body, headers = {}) {
  response.writeHead(status, {
    "Content-Type": "text/plain; charset=utf-8",
    "Content-Length": Buffer.byteLength(body),
    "Cache-Control": "no-store",
    ...headers,
  });
  response.end(body);
}

const server = createServer(async (request, response) => {
  if (request.method !== "GET" && request.method !== "HEAD") {
    send(response, 405, "Method Not Allowed\n", { Allow: "GET, HEAD" });
    return;
  }

  let pathname;
  try {
    pathname = decodeURIComponent(
      new URL(request.url ?? "/", "http://127.0.0.1").pathname
    );
  } catch {
    send(response, 400, "Bad Request\n");
    return;
  }
  if (pathname.includes("\0")) {
    send(response, 400, "Bad Request\n");
    return;
  }

  let filePath = resolve(root, `.${pathname}`);
  if (filePath !== root && !filePath.startsWith(root + sep)) {
    send(response, 403, "Forbidden\n");
    return;
  }

  try {
    let info = await stat(filePath);
    if (info.isDirectory()) {
      filePath = resolve(filePath, "index.html");
      info = await stat(filePath);
    }
    if (!info.isFile()) {
      send(response, 404, "Not Found\n");
      return;
    }

    response.writeHead(200, {
      "Content-Type":
        MIME_TYPES.get(extname(filePath).toLowerCase()) ??
        "application/octet-stream",
      "Content-Length": info.size,
      "Cache-Control": "no-store",
    });
    if (request.method === "HEAD") {
      response.end();
      return;
    }

    const stream = createReadStream(filePath);
    stream.on("error", () => {
      if (!response.headersSent) {
        send(response, 500, "Internal Server Error\n");
      } else {
        response.destroy();
      }
    });
    stream.pipe(response);
  } catch (error) {
    const code =
      error && typeof error === "object" && "code" in error ? error.code : "";
    if (code === "ENOENT" || code === "ENOTDIR") {
      send(response, 404, "Not Found\n");
    } else {
      send(response, 500, "Internal Server Error\n");
    }
  }
});

server.on("error", (error) => {
  console.error(`static server failed: ${error.message}`);
  process.exit(1);
});

server.listen(port, "127.0.0.1", () => {
  console.log(`static server listening on http://127.0.0.1:${port}/ (${root})`);
});
