# Moqumoqu playground

Local browser lessons for learning MOQT with TypeScript. The UI follows a
light Google Codelab-style layout with a left sidebar lesson switcher.

## Lessons

- **Lesson 1 (`/lesson/1`) — Publish / Subscribe / fan-out**
  - One `publisher.send(text)` creates one MOQT Object.
  - The relay delivers a copy to Subscriber A and Subscriber B.
- **Lesson 2 (`/lesson/2`) — Group / Object**
  - Each line in the form becomes one Object in the same Group.
  - `publisher.sendGroup(["hello MOQT", "second object"])` sends Object 0 and
    Object 1 with the same Group ID.
  - Both subscribers receive the Objects in order and show `G1 · O0`,
    `G1 · O1` labels alongside the TypeScript using `nextObject()`.
- **Lesson 3 (`/lesson/3`) — Late join / cache**
  - Each generated video frame is published as one Group with one Object.
  - Subscriber A receives frames live from the start; Subscriber B joins late
    and misses earlier frames.
  - New frames are delivered live to both subscribers.
  - `subscriberB.fetchGroup(groupId)` fetches the cached Frame 1 Group from
    the relay so B can display the missing frame.
- **Lesson 4 (`/lesson/4`) — Subscription control / Pause & Resume**
  - Both subscribers start live. Pausing A stops relay forwarding to A while
    B keeps receiving frames.
  - Resuming A restores live forwarding; paused frames are not buffered, and
    the UI tracks how many were missed.
  - `subscriber.pause()` / `subscriber.resume()` send REQUEST_UPDATE with
    `FORWARD=0/1`.
- **Lesson 5 (`/lesson/5`) — Security / scoped token auth**
  - Starts a dedicated relay with `--auth-file`, a `0600` policy file and
    random per-run tokens for publish-only and subscribe-only scopes on
    `moqumoqu / secure`.
  - Requests without a token or with the wrong scope show `UNAUTHORIZED`;
    valid scoped connections publish and receive a generated frame.

`/` redirects to Lesson 1. Each lesson starts lazily on first access, uses its
own track (`demo/chat`, `demo/groups`, `demo/cache`, `demo/control` or
`moqumoqu/secure`), API namespace (`/api/lessons/<n>/...`) and SSE stream.

The browser does not speak MOQT directly yet. The Node server uses the Rust
core through the [napi-rs wrapper](../../bindings/node/README.md) and forwards
lesson events to the page over SSE.

## Run (Linux spike)

From the repository root:

```sh
cargo build -p relay -p moqumoqu-node
(cd bindings/node && npm install && npm run build:native && npm run build)
(cd apps/playground && npm install && npm run build)
(cd apps/playground && npm start)
```

Open <http://127.0.0.1:8090/>.

Environment overrides:

- `PLAYGROUND_HTTP_BIND` (default `127.0.0.1:8090`)
- `PLAYGROUND_RELAY_PORT` (default `14600`)
- `PLAYGROUND_AUTH_RELAY_PORT` (default `14601`, Lesson 5 token relay)
- `RELAY_BIN` (default `target/debug/relay` from the repository root)

## Code layout

```text
public/             shared style.css, lesson HTML and compiled client JS
src/server.ts       static/API routing
src/playground.ts   relay process and local connect retry
src/http.ts         JSON request/response helpers
src/lesson.ts       lesson module interface
src/lessons/        server-side state for each lesson
src/client/         shared lesson nav and per-lesson page logic
```
