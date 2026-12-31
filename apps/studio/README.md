# Moqumoqu Studio

Browser-based Blockly app builder for MOQT. Studio generates JavaScript from a
full Blockly workspace and runs it in a sandboxed iframe connected to
`vpl-bridge`.

## Features

- Blockly with MOQ blocks plus standard Logic / Loops / Math / Text / Variables
  / Functions blocks
- Stage preview with `label`, `button`, and text `input` components
- Stage header status chips for App state and Bridge state
- Stage error banner with a Run again button for code and bridge errors
- Buttons render an optional SVG icon next to their text
- Full screen Stage button (also closes with Escape) for a larger app preview
- Components tab to add/remove components and edit their text / initial input value
- MOQ blocks:
  - `publish namespace ... track ... text ...` (fixed text)
  - `publish namespace ... track ... message ...` (computed value, e.g. input text)
  - `subscribe namespace ... track ...`
  - `when message arrives on namespace ... track ...`
  - `message text`
- UI blocks:
  - `set <component> text to ...` (labels, buttons, and input values)
  - `when <button> clicked`
  - `<component> text` (reads label/button text or input value)
- Output blocks (`say ...`) that write to the Studio Output panel
- Generated JavaScript preview in the Code tab
- Output tab with Clear and Pause
- Starter templates: Message board, Chat, Two buttons, Echo console
- Run / Stop execution in a sandboxed iframe (`sandbox="allow-scripts"`)
- Project auto-save to `localStorage`, plus Save / Load JSON and New project
- Blockly is bundled locally (`public/vendor/blockly.min.js`) so Studio does
  not need a CDN

## Icons

Studio's own buttons and tabs (Run/Stop, Save/Load, Full screen, tabs, etc.)
also use the bundled SVG icon set.

Button icons are selected from a curated set in the Components tab and stored
as `icon` ids on button components:

- `moq-*` icons are original Moqumoqu icons (MIT OR Apache-2.0).
- Other icons are selected outline SVGs from
  [Tabler Icons](https://github.com/tabler/tabler-icons) (MIT License),
  bundled in `public/icons/icons.js` with `public/icons/TABLER-LICENSE.txt`.

## Run

From the repository root, start the relay and bridge in two terminals:

```sh
cargo build -p relay -p vpl-bridge

# Terminal 1
./target/debug/relay \
  --bind 127.0.0.1:14434 \
  --identity-dir ~/moqumoqu-relay

# Terminal 2
./target/debug/vpl-bridge \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der \
  --http-bind 0.0.0.0:9002
```

Start Studio:

```sh
cd apps/studio
npm install
npm run build
npm start
```

Open <http://127.0.0.1:8010/>. Two Studio tabs on the same machine can
publish/subscribe to each other on `moqumoqu/vpl`.

`STUDIO_HTTP_BIND` overrides the default `127.0.0.1:8010` listener.

## Bridge connection

By default Studio connects to `ws://<page host>:9001/`. Use query parameters to
point at another bridge or enable a token:

```text
http://127.0.0.1:8010/?bridge=192.168.1.10:9001&token=<token>
```

The token is sent to the sandboxed runtime via `postMessage` and is not shown
in the header. For a remote browser, bind the bridge WebSocket listener with
`--ws-bind 0.0.0.0:9001` and protect it with `--token`.

## Runtime and sandbox

The Stage panel is a sandboxed `iframe` (`sandbox="allow-scripts"`) running
`runtime.html`. While stopped it renders a design preview of the project's
label and button components. Clicking **Run**:

1. Generates JavaScript with Blockly's JavaScript generator.
2. Replaces the Stage iframe with a fresh runtime.
3. Sends the generated code, components, and bridge URL to the iframe.
4. The iframe renders the components, opens a WebSocket to `vpl-bridge`, and
   executes the generated code with `moq`, `ui`, `say`, and `console` helpers.

Generated MOQ statements queue operations internally instead of using `await`,
so they work inside standard Blockly function/procedure code. The iframe has an
opaque origin and cannot access Studio's DOM or storage. Component clicks stay
inside the iframe. `console.log`, `console.warn`, and `console.error` are
forwarded to the Output panel.

Project files use format version 2: `{ version: 2, workspace, components }`.
Legacy workspace-only files are still accepted and receive the default
components.

Studio is currently a local development tool. Only run projects you trust:
sandboxed code can still make network requests allowed by the browser.

## Code generators

Custom generators are registered on `Blockly.JavaScript` in `src/main.ts`:

```js
moq.publish(namespace, track, text);
moq.publish(namespace, track, String(value)); // computed text
moq.subscribe(namespace, track);
moq.onMessage(namespace, track, (message) => {
  lastMessage = message;
  // generated handler blocks
});
ui.setText("label1", value);
ui.onClick("button1", () => {
  // generated click handler blocks
});
ui.getText("label1");
say(value);
```

`runtime.ts` implements `moq.publish`, `moq.subscribe`, `moq.onMessage`,
`ui.setText`, `ui.onClick`, `ui.getText`, `say`, component rendering, and the
`vpl-bridge` WebSocket JSON protocol.

## Layout

```text
apps/studio/
├── public/
│   ├── index.html
│   ├── style.css
│   ├── runtime.html
│   ├── runtime.js       # compiled from src/runtime.ts
│   ├── main.js          # compiled from src/main.ts
│   ├── icons/           # bundled SVG icons + Tabler Icons license
│   └── vendor/          # Blockly 13.5.1 (Apache-2.0)
├── src/
│   ├── main.ts          # Blockly setup, code preview, project I/O, Run/Stop
│   └── runtime.ts       # sandboxed WebSocket/MOQ runtime
├── server.mjs           # tiny static server for Studio
├── tsconfig.json
└── package.json
```

## Next steps

- Component properties panel and more components (canvas, colour)
- Runtime blocks to change button icons dynamically
- Raw JavaScript escape hatch and standalone HTML export
- Project sharing / export as standalone HTML
- Runtime bridge URL UI (instead of query parameters)
- Replace the local static server with serving from the release tooling or
  `vpl-bridge`
- More MOQ blocks (multi-track state, fetch/late join, message metadata)
