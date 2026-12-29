import { readFileSync } from "node:fs";
import http from "node:http";
import path from "node:path";

import { sendError } from "./http.js";
import type { Lesson } from "./lesson.js";
import { Lesson1 } from "./lessons/lesson-1.js";
import { Lesson2 } from "./lessons/lesson-2.js";
import { Lesson3 } from "./lessons/lesson-3.js";
import { Lesson4 } from "./lessons/lesson-4.js";
import { Lesson5 } from "./lessons/lesson-5.js";
import { LocalRelay, publicRoot } from "./playground.js";

const HTTP_BIND = process.env.PLAYGROUND_HTTP_BIND ?? "127.0.0.1:8090";

const STATIC_ASSETS: Record<string, string> = {
  "/style.css": "text/css; charset=utf-8",
  "/shared.js": "text/javascript; charset=utf-8",
  "/lesson-1.js": "text/javascript; charset=utf-8",
  "/lesson-2.js": "text/javascript; charset=utf-8",
  "/lesson-3.js": "text/javascript; charset=utf-8",
  "/lesson-4.js": "text/javascript; charset=utf-8",
  "/lesson-5.js": "text/javascript; charset=utf-8",
};

const localRelay = new LocalRelay();
const lessons: Lesson[] = [
  new Lesson1(localRelay.address),
  new Lesson2(localRelay.address),
  new Lesson3(localRelay.address),
  new Lesson4(localRelay.address),
  new Lesson5(),
];

function readPublicFile(name: string): Buffer {
  return readFileSync(path.join(publicRoot, name));
}

async function handleRequest(
  request: http.IncomingMessage,
  response: http.ServerResponse,
): Promise<void> {
  const url = new URL(request.url ?? "/", "http://localhost");
  const pathname = url.pathname;

  if (request.method === "GET" && pathname === "/") {
    response.writeHead(302, { Location: "/lesson/1" });
    response.end();
    return;
  }

  const contentType = STATIC_ASSETS[pathname];
  if (request.method === "GET" && contentType) {
    response.writeHead(200, { "Content-Type": contentType });
    response.end(readPublicFile(pathname.slice(1)));
    return;
  }

  const pageLesson = lessons.find((lesson) => lesson.path === pathname);
  if (request.method === "GET" && pageLesson) {
    await pageLesson.ensureStarted();
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    response.end(readPublicFile(pageLesson.page));
    return;
  }

  const apiLesson = lessons.find(
    (lesson) =>
      pathname === lesson.apiPrefix || pathname.startsWith(`${lesson.apiPrefix}/`),
  );
  if (apiLesson) {
    await apiLesson.ensureStarted();
    if (await apiLesson.handleApi(request, response, pathname)) {
      return;
    }
  }

  response.writeHead(404, { "Content-Type": "text/plain" });
  response.end("not found\n");
}

const server = http.createServer((request, response) => {
  void handleRequest(request, response).catch((error) => {
    console.error(error);
    if (!response.headersSent) {
      sendError(response, 500, error instanceof Error ? error.message : String(error));
    } else {
      response.end();
    }
  });
});

function stop(): void {
  for (const lesson of lessons) lesson.stop();
  localRelay.stop();
}

async function main(): Promise<void> {
  await localRelay.start();
  server.listen(Number(new URL(`http://${HTTP_BIND}`).port), "127.0.0.1", () => {
    console.log(`Moqumoqu playground: http://${HTTP_BIND}/lesson/1`);
    console.log(`relay: ${localRelay.address}`);
  });
}

process.on("SIGINT", () => {
  stop();
  process.exit(0);
});
process.on("SIGTERM", () => {
  stop();
  process.exit(0);
});

main().catch((error) => {
  console.error(error);
  stop();
  process.exit(1);
});
