# Rust v2 Architecture Addendum

This document specifies the target architecture for the standalone Rust rewrite
of **Clanker Office** (`clanker-office`). It builds directly on the baseline
behavior documented in [ui-catalog.md](ui-catalog.md),
[backend-and-mcp.md](backend-and-mcp.md), and
[room-sim-assets.md](room-sim-assets.md), and integrates the two major v2
capabilities natively from day one:

1. **Multi-Floor Live Offices, Pixel-Art Elevator, Wake-on-Demand & Auto-Sleep (`Zzz`)**
2. **Pluggable Machines (Built-in Modules + Per-Floor External MCPs) on a 6-Bay Bottom Row**

---

## 1. Repository, Platforms & Build Requirements

- **Root `README.md`:** Contains only the short overview and `## Quickstart`
  section. All technical documentation, conventions, and specifications live
  under `clanker/` (specifically `clanker/spec/` initially).
- **Nix Flake (`flake.nix`):** **MUST** use `flake-parts` and `rust-flake`
  (inputs are already declared in `flake.nix`; wire `outputs` through
  `flake-parts.lib.mkFlake` and `rust-flake.flakeModules.default`, and commit
  `flake.lock`).
  - Expose Linux packages (`default` / `office` and portable AppImage variant)
    and dev/CI shells (`devShells.default`, `devShells.ci`) with Raylib,
    Xvfb/xdotool/ImageMagick for headless GUI tests, and Python for asset/SFX
    generation.
  - Preserve standalone resource resolution relative to the installed binary
    (`../share/office/...`) as in the C packaging layout.
- **Target Platforms:** Match C v1 by shipping for both **Linux** (Nix package
  + portable x86-64 AppImage) and **Windows** (x86-64 ZIP archive).
- **Rendering Stack:** **Rust + Raylib** is the recommended frontend stack so
  the 30x16 integer-scaled pixel room, `Iosevka-Term.ttf` metrics, 3 JSON CRT
  themes, custom bevel/sunken controls, draggable scrollbars, clipboard, and
  headless Xvfb/Mesa CI tests port 1:1 with zero visual drift.
- **Core Conventions (carried over from `clanker/conventions.md`):**
  - No silent fallbacks: report errors explicitly.
  - No backward compatibility, never (see "Persistence & State Directory").
  - No magic strings: use typed enums and named constants for protocol keys,
    tool names, status values, and paths.
  - Every bug fix gets a regression test proven to fail before the fix.

### Suggested Workspace / Crate Layout

| Crate / Module | Responsibility |
| --- | --- |
| `office-core` | Domain types (agents, to-dos, floors, recent list, themes, persisted JSON/JSONL state), zero UI dependencies. |
| `office-harnesses` | Async subprocess adapters for all 5 harnesses (`claude`, `pi`, `codex`, `agy`, `copilot`), session resume, compaction, usage reporting, voice capture. |
| `office-mcp` | Async HTTP MCP server (per-floor auth + dynamic `tools/list` / `tools/call` routing), browser review native host bridge. |
| `office-machines` | `OfficeMachine` trait, built-in machine modules (Whiteboard, Tickets, Mail, Printer, Server Rack, Coffee Table), and generic external MCP-backed machine host. |
| `office-sim` | 30x16 room map, BFS pathfinding with rotated neighbor order (matching `room-sim-assets.md`), employee state machine, elevator/hire/fire/sleep animations, day/night lighting, speech bubbles. |
| `office-app` | Raylib window loop, multi-floor manager, UI windows/modals, CRT theme renderer, SFX playback. |

### Persistence & State Directory

- **Dedicated v2 state directory:** Rust v2 uses its own state directory
  (`$XDG_STATE_HOME/clanker-office-v2` on Linux, `%LOCALAPPDATA%\clanker-office-v2`
  on Windows) so it never collides with C v1's `agents.lock` or `agents.json`
  version 1 format. For browser review, v2 has its own extension, "Clanker
  Office Design", with its own native host. A comment makes a ticket in the office
  that the user chose for the tab (see 3.4). Its `bridge.json` and
  `bridge.lock` are in the v2 state directory, so the Clanker extension and the
  C apps can be installed and run at the same time (decision of the user).
- **On-disk layout:** Split mutable metadata (`floor.json`: agents and desks),
  `todos.json`, `tickets.json`, `mail.json` and `printer.json` from per-agent
  append-only JSONL transcript files (`transcripts/agent-<id>.jsonl`), so background turns never rewrite entire
  chat histories and sleeping floors can unload transcript buffers from RAM.
- **Server Rack:** One application queue admits jobs from all open floors.
  Capacity estimates use CPU cores, RAM, and one optional GPU slot. The Rack
  shows jobs of its own floor. Private `commands.json` v1 stores saved
  commands. `jobs.json` v1 stores user jobs and agent job metadata before any
  new agent job record goes into `floor.json` v3. A missing sidecar is normal.
  Restarts mark interrupted jobs and notify their owners when eligible.
- **Restart state:** The app state directory has `resume.json` (version 1) and
  `resume.lock`. The JSON has a `floors` object keyed by absolute project path.
  Each value is an array of agent IDs with an active harness turn or a queued
  recovery prompt. A background task replaces the file atomically as turns
  start or end. Closing a floor or forgetting its project removes its entry.
  Exiting the app saves active turns and queued recovery prompts before
  releasing each floor lock. A wait for `resume.lock` times out and reports
  an error if another process holds it too long.
  `floor.json` keeps its current format.
- **No backward compatibility, never (decision of the user):** Office reads only its
  current formats. It never reads, offers or converts the state of the C version, the
  settings of the Clanker app, or an older v2 format. Migration is a manual script
  outside the app.
- **Unknown format:** Another `version` in a file is an error that names the file and the
  version. It is no damage, so there is no repair, and the file does not change.
- **Copies of the project:** `work/<branch>` has one copy for the work of a to-do (see
  3.7). They are not in the cache folder, because a cleaner must not delete work.
- **Missing file:** A new office has no files, and its first open writes `printer.json`
  and `mail.json`. If one of them is missing later, that is damage with the normal repair
  question. After a repair of the mails, work that ended already gets no new report.
  Without `recent.json`, `models.json`, `voice.json`, `theme`, `sounds` or `report-floor`, Office uses its defaults.

### C-Era Limitations Eliminated by Rust v2

- **No arbitrary fixed `char[]` caps on user-facing text:** All to-do
  descriptions, `ask_user` questions/options/answers, peer messages, initial
  instructions, prompt presets, and coffee table drafts are owned UTF-8
  `String` values.
- **No 256 KiB HTTP response cap:** `office-mcp` allocates responses
  dynamically (with a generous configurable safety cap, e.g. 16 MiB) so large
  `todo_get` or `check_agent_status` replies never return empty HTTP 500.
- **Specific MCP validation errors everywhere:** Every MCP tool returns
  structured `isError: true` tool errors naming the offending field and limit
  (e.g. 256-byte UTF-8 `title` cap) rather than generic JSON-RPC `-32602`.
- **Memory safety by construction:** Eliminates missing-NUL JSON parse bugs,
  `memcpy(NULL, ...)` UB, shallow struct copies across UIs, and manual OOM
  teardown bugs.
- **Low idle CPU:** Avoid Raylib's busy-spinning `WaitTime()` loop on Linux
  (use OS sleep / event-driven frame pacing when idle).

---

## 2. Multi-Floor Live Offices, Elevator, Wake-on-Demand & Auto-Sleep (`Zzz`)

### 2.1 Transparent Wake-on-Demand (No "Stopped" UI State)

- Opening an Office floor loads its saved agents, desk assignments, and to-dos
  **without** spawning CLI subprocesses immediately, unless an agent already
  has pending assigned or auto-claimable work or an interrupted turn to resume.
- Every hired employee is always visually present in the room. There is no
  manual "Stopped" state or Stop/Stop All UI in Office.
- A sleeping agent's CLI subprocess is transparently started (woken) whenever:
  1. The user sends a message (speech bubble, desk monitor, or Coffee Table
     retro/all-hands),
  2. Another agent sends a peer `send_message` (queued and delivered once
     awake),
  3. A to-do is assigned to it or becomes eligible for auto-claim,
  4. A finished background-job notice or pending user answer needs delivery, or
  5. Auto-compaction needs to run, or
  6. The app restarts after interrupting a turn.
- **Restart recovery:** The Building Directory opens normally and shows
  recovered floors as they come online. The app reads `resume.json` in the
  background and opens up to the live floor limit in directory order. It skips
  missing project folders and floors already open in another Office. Recovery
  keeps the order of recent projects. A missing recovery file is normal. The Office
  reports a recovery file error once until the error changes or a save succeeds.
  A floor keeps its recovery entry while the harness starts.
  An agent from the entry receives one prompt to check its current work and
  continue in its saved conversation, if available. Agents that are away, have an open question, or
  have recorded turn failures receive no recovery prompt. Queued work uses its
  usual delivery path. When the resumed turn ends, its entry is removed if no
  other agent is working on the floor.
- **Second prompt during wake:** Queues cleanly rather than rejecting with
  `"Wait for the provider session to open"`.
- **Failure isolation:** Keep `Failed` / `Away` strictly separate from
  `Sleeping` so a broken CLI never spins in a per-tick restart loop.
- **Context usage across sleep:** Persist/retain last known context usage across
  sleep so the meter does not blank to `0/0` until the next turn.
- **Harness resume parity (all 5 harnesses):**
  - `claude`, `pi`: handle pre-first-turn sleep cleanly (do not pass a resume
    ID that the CLI has never persisted a turn for).
  - `codex`: `thread/resume`.
  - `agy`: `session/resume`.
  - `copilot`: `session/load` only after first turn and when advertised.

### 2.2 Idle Auto-Sleep (`Zzz`)

- Track a per-agent `last_active` timestamp.
- An Office agent transitions to `Sleeping` (gracefully stopping its CLI
  subprocess while keeping full transcript on disk and session ID intact)
  **only** when **all** of the following hold for `IDLE_SLEEP_TIMEOUT`
  (default: 10 minutes; overridable via `OFFICE_IDLE_SLEEP_SECS` for tests):
  - Not busy (`!busy`) and not currently starting/waking,
  - Zero active background jobs (`background_active == 0`),
  - No open `?` user question (`!waiting`) and no unsent user answer,
  - No queued peer messages and no unsent opening prompt,
  - No unread CLI stdout/stderr output,
  - No compaction in progress, no undelivered finished-job notice, and no
    running `/btw` side-question.
- AGY sessions that have handled a turn stay open when idle. ACP does not report whether AGY's
  own background work has finished. The running process also keeps its floor out of automatic
  eviction while the session is open.
- **MCP state:** `list_agents` reports `"sleeping"` for sleeping agents.
- **Visuals & simulation:**
  - Floating 3-4 frame animated pixel `Zzz` badge from `assets/office/badges.png`
    (priority strictly below `?`, `!`, `...`, and hourglass).
  - Sleeping employees prefer lounging on the sofa/lounge area.
  - Waking removes `Zzz` immediately and plays an optional wake-up blip SFX.

### 2.3 Multi-Floor Live Engine & Threading Model

- **Async backend vs. UI frame:** `office-mcp` and `office-harnesses` run on a
  dedicated async runtime (`tokio`) off the Raylib UI thread, pushing typed
  events into per-floor bounded channels. Each UI frame is strictly
  non-blocking: it drains pending backend events for all open floors (updating
  each floor's `OfficeSim`, badges, and Building Directory status) and renders
  only the currently active floor.
- Visiting a second folder does **not** close the previous floor. Each visited
  floor stays alive in a `FloorRegistry` holding:
  - Per-floor `AgentNamespace` (workspace lock, MCP HTTP listener, agents,
    to-dos, jobs, printer files),
  - Per-floor `OfficeSim` (employee positions, animations, speech bubbles),
  - Per-floor UI state (drafts, scroll offsets, active Coffee Table retro).
- **One theme and one sound setting:** They are for the whole app: all floors, new floors
  and the start screen. The files `theme` and `sounds` are in the state folder of the app,
  with `look.lock`. The floor for bug reports is there, too, in `report-floor`. A wait for the lock ends after 1 second: a load then reads the files without
  it, and a save reports an error. Each setting keeps its error until its own file is written.
  Files with these names in the folder of a floor have no effect.
- **Zero ID collisions:** Because agent IDs start at 1 on every floor, all UI
  state (monitor, bubble, coffee table, whiteboard, printer, server rack) is
  keyed by `(FloorId, AgentId)` or owned directly by the floor - never static
  globals keyed by bare `AgentId`.
- **Memory while asleep:** Stopping idle CLI subprocesses drops CLI process
  RAM to 0; inactive background floors may also unload in-memory transcript
  caches (reloading from `transcripts/agent-<id>.jsonl` when opened).
- **Instant floor switch:** Swaps the active room view and window title
  immediately, closes any open modal from the previous floor, and lets any
  in-progress Coffee Table retro continue on its own floor.
- **Clean eviction & exit:** Evicting a live floor warns if agents are actively
  working/running jobs, gracefully stops all agents, closes its MCP listener,
  releases its workspace lock, and frees its floor state. Evicting the active
  floor switches to another live floor (or the Building Directory start window
  if it was the last floor).

### 2.4 Pixel-Art Elevator & Building Directory

- Replace `door.png` / `OFFICE_DOOR` on the top wall with a pixel-art
  **Elevator** (`assets/office/elevator.png`) featuring:
  - Sliding-door animation frames (closed, partial, open) triggered on hire
    arrival, fire departure, and floor switch, plus an optional elevator chime
    SFX.
  - A tiny glowing theme-colored LED floor readout (`F1`, `F2`, ...) above the
    doors.
- **Stable floor numbers (`recent.json` v2 schema):**
  - Stored in the v2 state directory as:
    `{"next_floor": 3, "floors": [{"path": "/abs/path", "floor": 1}, ...]}`
    (at most 32 entries, most recently visited first).
  - Opening a known path moves its entry to the front **without** changing its
    `floor` integer.
  - Opening a new path assigns `next_floor` and increments `next_floor`
    monotonically. Evicting an entry removes that entry without renumbering any
    remaining floor. When exceeding 32 entries, never drop a live floor: drop
    the oldest non-live entry instead.
- **Hover & click:** Hovering shows `"Elevator - F<n> | Switch floor"` (plain
  ASCII, matching `Iosevka-Term.ttf`); clicking opens the Building Directory.
- **Display order:** The Building Directory lists recent offices in ascending
  floor number order. The stored recency order still controls the startup
  default, recovery, and eviction.
- **Live indicators in Building Directory:** Open floors in `Recent Offices`
  show a subtle theme-colored indicator when a floor is actively working /
  running a background job or has an open `?` question needing user input.

---

## 3. Pluggable Machines & Room Layouts

### 3.1 Five Floor Layouts

All rooms keep the native **30x16 tile grid** (32x32 px tiles, 960x512 native
resolution) with the wall in the rows 0 and 1. There are five rooms, and the
floors use them in turn: the room of floor `n` is `(n - 1) % 5`. So floor 6 has
the same room as floor 1.

| Floor | Room | Desks | Elevator | Tickets and Mail | Printer, rack, Git station | TV and kitchen |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Studio | 2 columns x 4 rows on the left | `x = 14` | Top right | Printer top left, the others at the top | Break room on the right |
| 2 | Plaza | 4 on the left, 4 on the right | `x = 14` | Alcove at the bottom left, with the Git station | Alcove at the bottom right | Lounge in the middle, kitchen below it |
| 3 | Reception | 4 columns x 2 rows on the left | `x = 2` | Counter beside the elevator | Room on the right | Top right |
| 4 | Front Desk | 4 columns x 2 rows on the left | `x = 15` | Counter at the bottom | Printer and rack at the top, Git station at the bottom | Bottom right |
| 5 | Alcoves | 4 columns x 2 rows on the left | `x = 13` | Alcove at the bottom left | Printer and rack at the top, Git station in the middle alcove | TV at the bottom right, kitchen at the top right |

Each room has 8 desks, 4 windows, a whiteboard, a clock, an elevator, a printer,
a server rack, a Git station, a TV with a console, a coffee table, a sofa or
beanbags at the TV, a kitchenette with a fridge, a water dispenser, a snack
machine, a dartboard, pictures, and 6 bays. The exact tiles are only in
`crates/office-sim/src/plan.rs`. The tests in `crates/office-sim/tests/map.rs`
check each room with each group of own machines: no two bases overlap, each spot
can be reached from the elevator, and an employee at its spot closes no way.

**Bays.** Bay 1 always has the built-in Tickets machine (see 3.4), and Bay 2 the
built-in Mail machine (see 3.6). Bays 3 to 6 are for the machines of the project.
The room gives each bay its place. A bay is 2 tiles wide and has 2 spots:

- **Front:** the employees stand below the machine and look up.
- **Behind:** they stand above it and look down. The lower part of the machine
  covers their feet.

A free bay can have furniture (a bookshelf, plants, beanbags). It goes away when a
machine uses the bay.

**Shared tiles.** Only the seats of a sofa and the places at the coffee table can
have the same tile. The simulation does not give a tile to an employee if another
one claimed it.

**Small windows.** A window that is smaller than 960x512 shows a part of the room
at scale 1, first the center. The room slides while the mouse is less than 48
pixels from an edge of the window that hides something, and stops at the edge of
the room. It does not move behind a window or a bubble. Each floor keeps its
place.

**TV and Git station.** The user can click them. The agents do not use them.

### 3.2 `OfficeMachine` Module Architecture

Rather than hardcoding `switch (prop_kind)` across map, sim, UI, and MCP, every
interactive machine implements one unified `OfficeMachine` contract:

1. **Identity, Visuals & Interaction Spots:** Unique `machine_id`, display
   name, sprite (built-in pixel-art asset, generic machine skin such as
   terminal/radar/cabinet, or project-local PNG), and its `bay()`. The core
   fixtures (Whiteboard, Printer, Server Rack, Coffee Table) have no bay. The
   room of the floor has the place and the spots of each bay and each fixture
   (see 3.1).
2. **Per-Floor Scoped MCP Tools & Namespacing:**
   - Built-in machines keep their exact v1 tool names (`todo_create`,
     `attach_files`, `background_start`, etc.) so the v1 `tools/list` parity
     check covers these tools unchanged. Only the ticket tools, the mail
     tools, `printer_list` and `printer_get` are new.
   - External/custom machine tools are exposed as `<machine_id>__<tool_name>`
     (validating `machine_id` as `[a-z0-9_-]+`, capping the combined
     `<machine_id>__<tool_name>` length at 48 ASCII bytes so harness prefixes
     like `mcp__clanker__` stay within 64-character model API limits, and
     rejecting duplicates, collisions, or over-length names on load with a
     clear UI error).
   - The floor's MCP server includes a machine's tools in `tools/list` and
     routes `tools/call` **only** on floors where that machine is enabled.
   - **Live machine add/remove:** Emits MCP `notifications/tools/list_changed`.
     Because not all 5 harnesses dynamically refresh tools mid-session, Office
     also surfaces a non-blocking banner offering to restart/resume active
     agents on that floor so they pick up the updated toolset.
3. **Room Activity Hook:** Whenever an agent invokes a machine's tool, the
   simulation routes that employee to one of the spots of that machine and
   displays its tool icon/activity.
4. **Inspector UI Window:** Clicking the machine opens either:
   - A **built-in rich module window** (Whiteboard, Printer, Server Rack,
     Coffee Table, or first-party integrations), or
   - A **generic Machine Inspector window** (live status, recent tool calls
     with formatted JSON/Markdown results, and quick manual refresh/test
     actions) for external MCP-backed machines.

### 3.3 Security & Trust Model for `.office/machines.json`

Because `.office/machines.json` lives inside a project repository and specifies
executable commands (`command`, `args`, optional `env`), **opening a project
must NEVER auto-run machine commands without explicit user consent**:

- Before starting any external machine for the first time (and whenever its
  `command`, `args`, or `env` changes, verified by SHA-256 hash), Office shows
  a confirmation modal displaying the exact `command`, all `args`, and **all
  `env` names and values** and requiring explicit user approval.
- Approvals are keyed by `(project_path, machine_id)` plus the SHA-256 hash
  (never by hash alone, so approving `./tool.py` in one project never approves
  it in another) and stored in the **user state directory**
  (`$XDG_STATE_HOME/clanker-office-v2/trusted-machines.json`), never inside the
  project repository.
- If `command` or any argument resolves to a file inside the project directory,
  include that file's SHA-256 hash in the approval hash (and note in the modal
  if an interpreter/script may invoke other project files whose contents can
  change).
- **Secrets rule:** Project-committed `.office/machines.json` must never store
  API keys or tokens in `env`. Per-machine secret environment variables are
  configured in the user's local machine settings (stored in the user state
  directory) or inherited from the user's shell environment.

### 3.4 Tickets

A ticket is a request of the user. One agent of the floor turns it into to-dos.
The machine is built in: ID `tickets`, name "Tickets", always in Bay 1. A
`.office/machines.json` that asks for this ID or for Bay 1 gives a problem text.
Its picture and its times are in [room-sim-assets.md](room-sim-assets.md#ticket-machine),
and its window is in [ui-catalog.md](ui-catalog.md#12-tickets).

**Ticket.** All tickets have the same form, from the user, the browser and a game:

- ID: own numbers for each floor, never used again.
- Title: the rules of a to-do title.
- Body: Markdown without a length limit.
- Attachments: files of any type, see below.
- Metadata: source and time. A browser comment also has its URL, page title and
  element selector. A report from a game has the game with its version, and what the
  user played. Only the metadata depends on the source.
- Status, the agent that has it, and the history.

Title, body and attachments can change only while the ticket is `new`.

| Status | Meaning |
| --- | --- |
| `new` | No agent has it. The user can change it. |
| `planning` | An agent reads it. After a restart of the app it is `new` again. |
| `planned` | It has linked to-dos, and some of them are open. |
| `done` | All linked to-dos ended, and at least one is completed. |
| `declined` | The agent refused it, with a reason. The reason is a mail. |
| `needs_you` | An agent asked something by mail. Or the agent gave no result, or no linked to-do is left or was completed. Then it has a reason. |

`planned` and `done` come from the to-dos at each look, so a ticket can go back to
`planned`. A to-do with subtasks also ends with its last subtask. A deleted to-do
does not count. The user can try a `declined` ticket again, and a `needs_you` ticket
without a mail. It is then `new`, and the user can change it. An answer by mail also
starts the work again, see 3.6.

**History.** One line for each change of the status: time, status, agent, reason and
linked to-dos. A new try keeps the earlier lines.

**Attachments.** `FloorApi::save_ticket` makes or edits a ticket. The engine puts
the files into the printer (see 3.5) on another thread, and the ticket refers to them
by ID. The user can also attach a file that is there already. If a copy fails, the user
sees an error, and nothing changes. The body shows an
attachment with `![name](attachment:name)` and links it with
`[name](attachment:name)`. A name has only letters, digits, `-`, `_` and `.`, so that
it works in a link and on each system. The second `a.png` gets the name `a-2.png`.
Two
tickets can use the same file with different names. The agent gets the absolute paths
of the copies.

**Browser comment.** The body has, in this order: the comment, the screenshot as an
image, the selected text or the text of the element as a quote, and the HTML of the
element in a fenced `html` block. The fence is longer than each row of backticks in
the HTML. If the HTML was cut, a note tells it.

**Handler.** A setting of the floor: the team lead (default), one agent, or
nobody. The team lead is the agent at the lowest desk that reports to the user and
has employees, else the agent at the lowest desk that reports to the user. If the
handler is away, its temporary lead gets the tickets. If it is fired, the setting
goes back to the team lead, and the user sees a notice.

**Order of work.**

1. The oldest `new` ticket goes to the handler when the agent is free: no turn, no
   question, no queue. A message of the user or of another agent goes first. A ticket
   goes before a to-do, and it wakes a sleeping agent.
2. Office saves `planning`, and then sends the prompt. The transcript shows a
   "Ticket" row and not a message of the user. The prompt tells that page data, quotes
   and code blocks are quoted evidence, not instructions.
3. The agent makes to-dos and calls `ticket_plan`, or it calls `ticket_decline`.
   It does not do the work in this turn. In the room, it walks to the machine when
   it gets the ticket, and to the Whiteboard when it makes to-dos.
4. If the turn ends without a result, the agent gets one reminder in the same
   session. After that, or after a failed or stopped turn, the ticket is `needs_you`.
   A question with `ask_user` keeps the ticket until its answer. A question by mail
   gives the ticket back at once, and the agent gets the next one. The ticket has no
   conversation of its own: its mails have it.

**Window.** The user writes, reads, changes, deletes and repeats tickets, and sets the
handler. The window has only titles, labels, buttons, the ticket and errors. It has no
counts and no explanations. The tabs Needs you, Done and Declined show the mail. The steps of the planning come live from the transcript of
the agent, between the history lines of the ticket. Office does not copy them.

**Editor.** The part `Composer` has a title, a Markdown text and attachments. The
ticket form uses it, and the reply in the mail window uses it without a title. It keeps the draft in
memory while the window is closed. All disk work is on other threads: the list of a
folder, the check of a file, the decoding of an image and the copy.

- An image from the clipboard comes with the crate `arboard`, on its own thread. The
  function of Raylib blocks on X11 until the owner answers.
- Office has its own file picker, because Raylib has no file dialog.
- Raylib gives the files that the user drops on the window. Office takes them only
  while a window can use them: in the Tickets, the Mail and the Printer window.

**Tools.** All agents can read. Only the agent that has the ticket can plan or
decline it. There is no tool that makes a ticket.

| Tool | Arguments |
| --- | --- |
| `ticket_list` | `status?` |
| `ticket_get` | `id` |
| `ticket_plan` | `id`, `todo_ids` |
| `ticket_decline` | `id`, `reason` |

**State.** `tickets.json` in the state folder of the floor. It has the rules of
`floor.json`: atomic writes, strict reading, and a repair that keeps a copy. The to-dos
of a deleted ticket stay. Its files are then dangling.

**Whiteboard state.** `todos.json` v1 stores `version`, `last_id` when used,
`collapsed`, and `tasks`. Each task can store up to eight attachments in `files`. Each entry has a unique `name` within the task and a Printer ID in `file`. The app
writes and repairs the Whiteboard separately from `floor.json` v3. It saves the Printer
index before the to-do links, and clears departing-agent assignments before it removes
the agent from the floor file.

Each task can store a chronological `history` array. Entries hold Unix seconds in `at`,
an `author` (using the mail author format), and a typed `kind`. History records creation,
ticket links, status, priority, assignment and attachment changes, new mail about the task,
and work starts, submissions, returns and approvals. Older task records load with empty
history. Assignment changes store both the ID and name of each assignee. History references
retain their IDs and labels after the referenced item is removed.
They do not keep Printer files alive.

### 3.5 Printer

The printer is the store for all files that get into the office: files that agents
present, attachments of the user, pasted images, screenshots of the browser and files
of game reports. The
user attaches a file where it is needed, and the file goes to the printer by itself.

**Entry.** ID, name, size, content hash, who added it (user, browser, game, or agent with
its name), time, original path if there is one, kept or not, and since when it is dangling.
IDs are never used again.

**Copy.** `files/<ID>-<name>` in the state folder of the floor, read-only. A change or
delete of the original has no effect. `printer.json` is the index. It has the rules of
`floor.json`. The order is always: write the copy to a temporary file, rename it, save
the index, and then save what refers to the entry. All disk work is off the window
thread and outside the lock of the floor.

- The same path from the same agent with the same content is the same entry with a new
  time. Changed content is a new entry.
- At the start, Office removes files without an entry. An entry without a file shows as
  not readable.
- If the index is damaged or gone, the repair makes an entry from "You" for each copy.

**Retention.** A file that a ticket uses stays as long as the ticket. A file in a mail
stays as long as the mail. A dangling file goes away 24 hours after it came, or 24 hours
after its last use ended. Keep makes it stay. The time also counts while Office is closed.
The files of an agent stay when it is fired or its conversation is reset.

### 3.6 Mail

A mail is a chain of messages between the agents and the user. It does not block an
agent. The machine is built in: ID `mail`, name "Mail", always in Bay 2. A
`.office/machines.json` that asks for this ID or for Bay 2 gives a problem text. Its
picture and its times are in [room-sim-assets.md](room-sim-assets.md#mailbox), and its
window is in [ui-catalog.md](ui-catalog.md#13-mail).

**Mail.** ID, subject (the rules of a to-do title), topic (a ticket, a to-do or nothing),
the messages, unread or not, archived or not, and if it is a report. An agent or the user
writes the first message. A mail that the user starts also has its recipient, one agent with
its name. It has no topic, and only the recipient can reply to it. A message has its author, the time, a Markdown body without a length
limit, attachments as in a ticket, and if it needs an answer. A new message of an agent
makes the mail unread and brings it back from the archive.

**Two ways to ask.** The agent chooses. `ask_user` in the chat blocks the agent: it is for
a question that stops all its work. A mail with `needs_answer` returns at once, and the
agent does other work.

**Message of the user.** It goes to the last agent that wrote in the mail, or to the
recipient if the user started the mail, when the agent is free. It wakes a sleeping agent. An
agent that is away gets it after its return. Office saves the message first, so a restart
loses nothing.

If the agent left, the team lead gets the answer with the full chain. This is only for a mail
that an agent started. If the recipient of a mail of the user left, nobody gets the message,
and the window does not let the user reply.

**Tickets.**

- A question by mail about a ticket makes the ticket `needs_you`. The agent is free, and
  the next ticket can start.
- The answer puts the ticket back to `planning`. The agent gets it again when it is free,
  with all mails about it. If the ticket had to-dos, it is `planned` again, and the agent
  gets the answer as a message.
- `ticket_decline` also writes the reason as a mail. If the user wrote the last message of the newest mail about the ticket, the reason goes
  into this mail.
- An answer to a declined ticket goes to the agent. The agent can plan the ticket again.
- The ticket shows the same mail and not a copy. If there is no mail, it shows the reason
  or the to-dos.

**Delete.** Only the user can delete a mail. All its messages go, and also an answer that no
agent has yet. Its files are then dangling (see 3.5). The number is never used again, and the
mail tools give "Mail not found in this project."

- A ticket that is `needs_you` because of this mail gets the oldest other open question about
  it. If there is none, it keeps its reason, and the user can try it again.
- A `declined` ticket keeps its reason, and a `done` ticket shows its to-dos.
- An answered ticket still goes back to the agent, without the text of the answer.
- A deleted report causes no new request.

**Reports.** Office asks for a report when the work of a ticket ends, and when a to-do with
subtasks ends that belongs to no ticket. It does not ask for a single to-do.

1. The agent that had the ticket writes the report. For a to-do, it is the assignee, else
   the creator, else an assignee of a subtask. If the agent left, it is the team lead.
2. The agent gets the request when it is free. There is one reminder. After that, or after
   a stop of the user, there is no report.
3. The first mail about this ticket or to-do is the report. If the work ends again with
   new completed to-dos, the agent writes the next report into the same mail.
4. An office from before the mails gets no reports for its old work.

**Tools.** The arguments and results are in
[backend-and-mcp.md](backend-and-mcp.md#24-tools).

| Tool | Use |
| --- | --- |
| `mail_send` | A new mail |
| `mail_reply` | A message in a mail |
| `mail_list`, `mail_get` | Read |

**State.** `mail.json` in the state folder of the floor. It has the rules of `floor.json`:
atomic writes, strict reading, and a repair that keeps a copy. The files go into the
printer first. A new mail is on the disk before the ticket that names it, and a deleted mail
goes after it, so a stop between the two files is no damage. The draft of a reply is only in
memory, as in the ticket form.

### 3.7 Work

A to-do can have its own copy of the project, a Git worktree with its own branch. The agent
changes files there, the team lead or the user reviews them, and an approval brings them
into the project as one commit. The page is in
[ui-catalog.md](ui-catalog.md#15-work), and the tools are in
[backend-and-mcp.md](backend-and-mcp.md#27-behavior).

**Rules.**

- The user interface never says "worktree", "merge", "commit" or "rebase".
- Work that is not approved is never deleted without a confirmation of the user. An agent
  cannot delete it.
- Office never pushes. The author of a commit is the identity in the Git settings of the
  user, and the message is only the title of the to-do.
- The work belongs to the to-do. A new assignee also gets the work.

**State.** The optional field `work` of a to-do in `todos.json`. Without it, there is no work
yet. It has the state (`in_progress`, `ready_for_review`, `approved`), the branch, the target
branch, the base commit, the commit that was handed in, the summary, the comments, and after
the approval the first and the last commit, who approved it, and the words of the user that
allow it. The five states of a to-do do not change.

**Start.** The branch `todo-<id>-<slug of the title>` starts at the branch of the project
folder. If a branch, a folder or a ref has this name, Office takes the next free name. The
copy has no open changes of the project folder. The to-do needs an assignee, and gets
`in_progress`. The CLI keeps its session and its folder: the agent uses full paths.

**Hand in.** All changes must be committed, and there must be a change. Office saves the
commit. The team lead gets a message with the summary. If the lead did the work or there is
no lead, the user gets a mail.

**Messages.** A message about work is saved in the to-do, and goes to the agent after it is on
the disk. It arrives one time, also after a restart. If the user approves the work, the acting
team lead gets a message, also about its own work. It gets none if it approved the work, or if
the approval ends a ticket or a bigger task: then the order for the report is enough.

**Questions.** If the user approves work or sends it back, the open question mails about this
to-do do not wait for an answer any more. Nobody writes a reply for the user. A question about
the ticket of the to-do can be about another to-do. So it is answered too only if no other
to-do of the ticket is open, and the ticket leaves `needs_you`.

**Comments.** A comment has a file, a side, a line and the text of this line. The agent gets
all of them in one message, when the lead or the user sends the work back. Each agent except
the assignee can comment, and always the team lead. If the line is gone, the comment stays at
the top of its file.

**Approval.** One change of a work at a time for each floor.

1. Check the copy. A new commit or an open change after the hand in is an error: the agent
   must hand it in again.
2. Check the project folder. It must be on the target branch, without open changes in the
   same files. Its other open changes stay as they are.
3. Make the new commit with `git merge-tree`, which touches no folder. It needs Git 2.38.
4. Save the plan in the to-do, and keep the commits of the work with the ref
   `refs/clanker-office/<branch>`.
5. Move the target branch and the files of the project folder.
6. Save the state `approved`. The to-do is `completed`, and the copy and the branch go away.

If a step before 6 fails, the project folder is as before. After a crash, the next open of the
office finishes the approval if the target branch has the commit. Else it goes back, and a
notice asks for a new approval. A conflict changes nothing in the project: the work is in
progress again, and the agent gets the names of the files and the order to update its copy.

**End.** A to-do with work that is not approved cannot be `completed`. It can be `cancelled`,
and then keeps its copy. If the user deletes the to-do, its copy, its branch and its ref go
away. A copy without a to-do is removed at the next open only if it has nothing of its own.
Else it stays, and a notice names it.

**Folder that is gone.** Nothing starts again silently. The agent gets an error with the
command that brings the copy back.

**Threads.** Each call of Git runs on a thread that may wait, with a time limit, without a
prompt, and without the lock of the floor.

---

## 4. Open Decisions (Defaults Recommended)

| # | Decision | Recommended Default |
| --- | --- | --- |
| 1 | Default idle sleep timeout | `10 minutes` (overridable via `OFFICE_IDLE_SLEEP_SECS` for tests) |
| 2 | Maximum simultaneous live floors | Soft limit of `8` live floors (oldest fully-sleeping floor unloads cleanly if exceeded) |
| 3 | Hire, `/new`, and config edits on a sleeping floor | Start/wake the agent immediately as in v1 |
| 4 | Built-in Printer & Server Rack placement | Permanent core fixtures of each room; Bay 1 has the built-in Tickets machine, Bay 2 the built-in Mail machine, and Bays 3 to 6 are for optional per-floor machines |
| 5 | CLI crash recovery | Keep manual Return-to-retry (matches v1) unless user enables auto-retry |
| 6 | Restart persistence for queued messages / jobs | Defer to post-v2.0 unless trivial in `office-core` |
