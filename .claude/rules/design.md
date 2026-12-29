---
paths:
  - "android/app/src/main/**/ui/**"
  - "ios/**"
---

# Design

The phone apps are designed in Sketch, and an agent reads and draws the documents through Sketch's
MCP server. This file holds what both apps' documents share. Each app's document, library and
checks are in its own file: `.claude/rules/android.md` § "Design" and `.claude/rules/swift.md`
§ "Design".

## Reaching Sketch

- Sketch's agent plugin (`sketch-hq/agents`) supplies the tools, the two skills and the server's
  address. Add no `.mcp.json` here: it would register the same server twice.
- The server answers only while Sketch runs on this machine with its MCP Server on (Settings →
  General → MCP Server). A cloud session and CI cannot reach it, so design work is local.
- The documents live in a Sketch workspace, never in this repository. A tool reaches a document
  only while it is open in Sketch. If one is not open, ask the user to open it, even where the
  plugin's guide would open one by its name. Never create a document unasked.
- Load the plugin's guide first (`get_guide`), and name the document by its id in every call
  that takes one (`targetDocumentID`). Both apps' documents are usually open, so the selected one
  is a guess.
- `run_code` takes no document. A script finds its own by id, among `sketch.getDocuments()`, and
  stops when it is not there. It never acts on `getSelectedDocument()`, which may be the other
  app's.
- If a call fails, stop and report it. Never design or implement from memory of a frame.

## Which side is the record

- **Code is the record for colors and type.** Sketch mirrors them as color variables and text
  styles, under the code's names. A color or a type size changes in code first.
- **Sketch leads for a new screen's layout.** Once the screen ships, the code is the record, and
  its frame is brought to match it.
- **A frame states intent, not pixels.** The plugin's skills aim for 1:1 visual fidelity. Here
  each platform's UI rules decide how a frame is built, and they win where the two differ:
  `.claude/rules/android.md` § "The app's conventions" and `.claude/rules/swift.md` § "UI".

## Every frame

- A screen has a frame at the narrowest phone its app supports. The AP and BLE counts are the
  glance values and stay big there.
- **Mock data is synthetic**: no real SSID, BSSID, MAC address or location, and no map of a real
  drive. A workspace document is shared like a commit, so AGENTS.md § "Conventions" binds it. Use
  the previews' fixtures, or a locally administered address (`02:00:5E:10:44:C0`).
- No frame shows the carrier's layout or its parts (AGENTS.md § "Conventions").
- A frame's words follow the same section: "the device", never "bridge", and a port by its label
  on the case.

## Who writes

- **Only the main session changes a document, and one session at a time.** Every session on this
  machine, in any worktree, reaches the same open documents, and nothing merges two sets of edits.
- A developer agent reads a document and never changes it. It may call every `get_` tool and
  `list_comments`, and `run_code` only with a script that reads.
- `save_comment`, `delete_comment` and `report_feedback` send to the workspace or to Sketch. Ask
  the user first, every time.
