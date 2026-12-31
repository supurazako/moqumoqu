# VPL app-builder prior art and Studio direction

Status: research memo for `Moqumoqu Studio` (2026-12). This builds on the
broader VPL/M5Stack notes in
[vpl-and-m5stack-dx.md](vpl-and-m5stack-dx.md) and focuses on product/editor UX
patterns for a browser Blockly app builder.

Studio is the developer-facing VPL (free code execution, full Blockly,
project save/load). Playground is the separate school/quick-try mode. This
memo does not change MOQT transport or `vpl-bridge` architecture.

## Products surveyed

| Product | Model | Notable UX patterns |
| --- | --- | --- |
| Microsoft MakeCode | Blocks + JavaScript/Python + device simulator, compiled to hardware | Always-visible simulator with immediate feedback; blocks/code view switch; tutorials that restrict the toolbox; extensions; cloud Share URL |
| Scratch | Sprite/stage + blocks, browser runtime | Persistent Stage with green flag / stop; per-sprite scripts; color-coded categories; starter projects; share/remix |
| MIT App Inventor | Designer (components/properties) + Blocks Editor for apps | Separate UI design and behavior; components expose getter/setter/event blocks; test in browser or on device via companion |
| Code.org App Lab | Design Mode + Code Mode (blocks or JavaScript) | Drag-and-drop UI with Properties tab and element IDs; `onEvent` blocks tied to UI element IDs; running app on the left, code on the right |
| Node-RED | Flow/node graph + runtime | Palette, movable sidebars, structured Debug panel with filtering/pause, Deploy explicitly separates edit from runtime |
| M5Stack UIFlow2 | Blockly + generated MicroPython + UI Editor + device Run Once/Always | UI layout editor; Blockly and generated-code pane; hardware/UI/system categories; Run Once vs Run Always; custom block designer |
| Blockly plugins | Editor building blocks | Workspace search, toolbox search, keyboard navigation, zoom-to-fit, backpack, minimap |

Sources:

- MakeCode: [editor features](https://makecode.mindstorms.com/about/editor-features),
  [about](https://www.microsoft.com/en-us/makecode/about),
  [tutorials](https://makecode.com/writing-docs/tutorials)
- Scratch: [editor](https://scratch.mit.edu/projects/editor/),
  [sharing/remix FAQ](https://scratch.mit.edu/3faq),
  [starter projects](https://scratch.mit.edu/starter-projects)
- App Inventor: [Designer and Blocks Editor](https://appinventor.mit.edu/explore/designer-blocks),
  [component properties](https://appinventor.mit.edu/explore/support/component-properties),
  [test in web](https://appinventor.mit.edu/explore/ai2/test-in-web)
- App Lab: [design mode](https://studio.code.org/docs/concepts/app-lab/design-mode),
  [App Lab docs](https://studio.code.org/docs/ide/applab)
- Node-RED: [editor guide](https://nodered.org/docs/user-guide/editor),
  [debug sidebar](https://nodered.org/docs/user-guide/editor/sidebar/debug),
  [concepts](https://nodered.org/docs/user-guide/concepts)
- UIFlow2: [layout](https://docs.m5stack.com/en/uiflow2/uiflow2_layout),
  [Web IDE](https://docs.m5stack.com/en/uiflow2/uiflow_web)
- Blockly: [plugins](https://docs.blockly.com/reference/plugins/),
  [workspace search](https://docs.blockly.com/reference/plugins/plugin-workspace-search),
  [keyboard navigation](https://docs.blockly.com/guides/configure/keyboard-nav/)

## Patterns worth adopting

### 1. Keep a live app surface next to the blocks

Every mature tool gives the user a visible "place where the app lives":

- MakeCode: device simulator (auto-runs on changes)
- Scratch: Stage with green flag / stop
- App Inventor / App Lab: phone/app preview beside or near the editor
- UIFlow2: UI editor and device screen

Studio currently has Output + Generated code, which is a debugging surface, not
an app surface. "Blocklyでアプリを作る" needs a **Preview/Stage** where the
generated app's labels, buttons, colours, text, or canvas are visible and
interactive.

Recommendation: add a Stage/Preview area in Studio, starting with a small fixed
component set:

- Label (text, colour, size)
- Button (label, click event)
- Text input
- Canvas (clear/draw/colour)
- Maybe image later

Show Stage alongside Blockly and keep console/output for debugging.

### 2. UI components with IDs, properties, and events

App Inventor and App Lab both separate the app's UI from block logic:

- Components have stable IDs (`button1`, `label1`).
- Properties can be set initially in a design surface and changed at runtime.
- Each component contributes event blocks (`when Button1.Click`) and
  getter/setter blocks.

This maps well to an app builder and gives blocks type-safe targets. For
Moqumoqu Studio, we do not need a full freeform drag-and-drop designer first.
A reasonable phased path is:

1. A fixed Stage layout plus a simple component list/properties panel.
2. Blocks reference component IDs via dropdowns.
3. Freeform positioning/layout later if users need it.

Blockly plugin `field-dependent-dropdown` can help keep component/event
choices in sync with the project model.

### 3. Blocks ↔ code should stay one-way first

- MakeCode supports blocks and JavaScript/Python editing with switching.
- UIFlow2 shows generated MicroPython beside Blockly.
- App Lab lets users switch blocks/text.
- Scratch is blocks-only.

True bidirectional blocks ↔ text sync is expensive and full of edge cases.
Studio already shows generated JavaScript and can execute arbitrary generated
code. Keep that, add a raw-JavaScript escape hatch (for example a `run
JavaScript` block or a code panel override later), and avoid promising
round-trip conversion initially. MakeCode is the aspirational reference, not
the first milestone.

### 4. Templates and guided tutorials lower the blank-canvas problem

- MakeCode tutorials are Markdown steps that can restrict the toolbox.
- Scratch has starter projects and remix.
- App Inventor/App Lab provide templates and guided tasks.

Studio should ship a small template gallery ("Remote LED", "Reaction game",
"Shared counter", "Message board", "Draw together") and be able to load a
template into the workspace. Playground can later reuse these as guided
tutorials with a restricted toolbox. Templates also double as documentation
and regression examples.

### 5. Make execution state and debugging legible

Node-RED's Debug panel is a strong model: structured messages, filtering,
pause, source attribution. MakeCode/Scratch give instant visual feedback.

Studio's Output panel can grow into:

- log levels (`say`, info, warn, error)
- timestamps and maybe message source (MOQ namespace/track or block)
- Clear / pause
- optionally a separate **Events** or **Bridge** view for connection state
- visible status for runtime/bridge connection and active subscriptions

The Stage itself is the primary feedback; logs are secondary.

### 6. Separate Preview/Run from Save/Export/Deploy

- UIFlow2 has Run Once vs Run Always.
- Node-RED has Deploy as an explicit step.
- MakeCode has a simulator plus download to device.

Studio should distinguish:

- **Run**: temporary preview in the browser (current sandboxed iframe)
- **Save/Load**: local project JSON and autosave
- **Export**: later, standalone HTML or shareable project bundle
- **Deploy/Share**: only when Playground/hosted mode is designed

### 7. Project format and sharing

- Scratch has account-based sharing and remix.
- MakeCode has cloud share URLs.
- App Inventor has `.aia` project files.
- Node-RED uses flow JSON.

Studio is local-first, so keep project JSON as the canonical format and add
named projects / project export. Sharing/remix is a Playground/community
concern and must wait for child-safety and moderation design.

### 8. Block discovery and accessibility

Blockly provides optional plugins for workspace search, toolbox search,
keyboard navigation, zoom-to-fit, and minimap. At Studio/Chromebook scale,
block search and keyboard access matter; Scratch/MakeCode also use color-coded
categories and simple category names.

Recommendations:

- Keep toolbox categories short and colour-coded (MOQ / UI / Events / Logic /
  Loops / Text / Variables / Functions).
- Add workspace/toolbox search and zoom-to-fit early.
- Keep Japanese localization in mind for block text and UI; Studio can be
  English-first but should not bake in hard-to-localize strings.
- Avoid overwhelming beginners with all categories at once; templates can
  use restricted toolboxes.

## Patterns not to copy

- **Scratch sprites/costumes/sounds** model: unnecessary for MOQ browser apps.
- **Node-RED flow graph as the main paradigm**: good for pipelines and message
  routing, but event/imperative app logic is clearer in blocks (also noted in
  the earlier VPL research). A future "flow view" could be an alternate lens,
  not the core.
- **MakeCode device compiler/simulator**: we do not need to compile for
  hardware in Studio; UIFlow2/Arduino are separate device targets.
- **Open public sharing/remix immediately**: moderation and safety concerns
  belong to Playground/public service, not local Studio.

## Recommended Studio milestones

### v1.5 (small, on top of current Studio)

- Stage/Preview panel with label and button components
- UI blocks: `set label ... to ...`, `when button ... clicked`
- Revised Output panel with clear/pause and error highlighting
- Starter template selector (at least "hello pub/sub" and one interactive app)
- Workspace/toolbox search or zoom-to-fit

### v2

- Component list + properties panel (Design surface)
- More components: input, canvas, colour
- Project naming + named local projects / JSON export
- Editable code escape hatch (without bidirectional sync)
- Richer MOQ blocks: track state/latest message, metadata, toggle forward

### Later

- Templates/tutorials for Playground
- Export standalone HTML / shareable project bundle
- Mobile/Chromebook layout polish
- Evaluate editable code ↔ blocks sync only if user demand is strong

## Open decisions

- Stage component model: fixed layout + properties panel first, or freeform
  drag-and-drop designer?
- Should Studio use `say` only for output, or a real Stage component from the
  start?
- How much of the runner should be shared with Playground? (Runtime sandbox
  and WebSocket protocol yes; UI shell can differ.)
- Which templates best teach MOQ's fan-out/event nature in a browser app?
