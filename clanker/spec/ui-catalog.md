# Office UI visual catalog

This document specifies each Office screen: look, layout, controls, texts, and
input. The reference is the C and raylib application at commit `2b277fb` of
`dynamic-linking`. Source paths below are relative to `modules/office/` there.

Related documents:

- [Room, simulation, assets](room-sim-assets.md): tile geometry, draw order,
  sprites, light numbers, the full theme color table, and sound cues.
- [Backend and MCP](backend-and-mcp.md): what the agents, jobs, files, and
  settings do behind these screens.

## How to read the screenshots

- All images are lossless captures of the running application under Xvfb with
  the software renderer.
- Images of 960 x 540 come from the module host. Its window has the 960 x 512
  room and a 28-pixel loader status bar. The dark strip at the bottom is that
  bar, not a part of the Office. The standalone Office has no strip.
- Room and UI scale is 1 unless the text says something else.
- Where a screen has a row of three images, the order is Warm Amber CRT
  (`warm-amber`, the default), Phosphor Green CRT (`phosphor-green`), and 90s
  Cozy Pixel OS (`retro-90s`). One image alone uses Warm Amber,
  unless its text names another theme.
- Agents, models, and paths in the images are test data. The desk names `pi`,
  `claude`, `agy`, `codex`, and `copilot` are test employees.
- Quoted texts are exact. Three UI texts use characters outside ASCII. This
  document writes them as names: MIDDLE DOT (U+00B7), MULTIPLICATION SIGN
  (U+00D7), and RIGHT ARROW (U+2192).

## Contents

1. [Main room](#1-main-room)
2. [Desk computer](#2-desk-computer)
3. [Whiteboard](#3-whiteboard)
4. [Printer](#4-printer)
5. [Server rack](#5-server-rack)
6. [Coffee table](#6-coffee-table)
7. [Building Directory](#7-building-directory)
8. [Clock settings](#8-clock-settings)
9. [Shared UI primitives](#9-shared-ui-primitives)
10. [Keyboard and mouse summary](#10-keyboard-and-mouse-summary)
11. [Known gaps](#11-known-gaps)
12. [Tickets](#12-tickets)
13. [Mail](#13-mail)
14. [Way back](#14-way-back)
15. [Work](#15-work)
16. [Mic](#16-mic)
17. [Bug report](#17-bug-report)
18. [Utilization](#18-utilization)
19. [Git](#19-git)
20. [Several windows](#20-several-windows)

## 1. Main room

Sources: `office.c`, `office_tooltip.c`, `office_ui_toast.c`,
`office_ui_bubble.c`, `office_light.c`.

The room is 30 x 16 tiles of 32 pixels (960 x 512). It uses the largest whole
scale that fits and is centered. The room art does not change with the theme.
Nameplates, tooltips, and windows do.

### 1.1 Themes and light

Day, 12:00. Neutral light, lamps off.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![room-day, warm-amber](screenshots/room-day-warm-amber.png) | ![room-day, phosphor-green](screenshots/room-day-phosphor-green.png) | ![room-day, retro-90s](screenshots/room-day-retro-90s.png) |

Evening, 18:30. Warm tint, lamps on.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![room-evening, warm-amber](screenshots/room-evening-warm-amber.png) | ![room-evening, phosphor-green](screenshots/room-evening-phosphor-green.png) | ![room-evening, retro-90s](screenshots/room-evening-retro-90s.png) |

Night, 23:30. Dark blue tint, lamp pools, night sky in the windows.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![room-night, warm-amber](screenshots/room-night-warm-amber.png) | ![room-night, phosphor-green](screenshots/room-night-phosphor-green.png) | ![room-night, retro-90s](screenshots/room-night-retro-90s.png) |

| Start (local time) | Look | Lamps |
| --- | --- | --- |
| 06:00 | Morning, light peach tint | Off |
| 09:00 | Day, no tint | Off |
| 17:00 | Evening, warm tint | On |
| 21:00 | Night, dark blue tint | On |

Each look fades in for 90 minutes after its start. The exact numbers are in
[room-sim-assets.md](room-sim-assets.md). The light changes the room only.
Names, badges, tooltips, and windows keep their full brightness.

Morning. The lamps are off and the sky is peach.

![light-morning](screenshots/light-morning.png)

During a fade, the window art and the lamps are a blend of two looks.

![light-fade](screenshots/light-fade.png)

### 1.2 Wall clock

The clock shows the local time. The minute hand is red and long, the hour hand
is dark and short. There is no seconds hand. A pointer over the clock shows its
name, the time as `HH:MM`, and "Click for the settings". A click opens the
[clock settings](#8-clock-settings).

Clock tooltip at 06:30.

![light-clock-tooltip](screenshots/light-clock-tooltip.png)

### 1.3 Hover outline and tooltips

An agent or a prop under the pointer gets an outline, 1 room pixel wide. The
outline and the reporting lines have the same colors in all themes. The tooltip
starts 16 pixels from the pointer, stays in the window, and has a maximum of
12 lines and 56 columns. It uses the theme panel. The first line is in the
`heading` color, details are in `text` or `muted`.

Whiteboard: outline and the open to-dos as a tree.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-whiteboard, warm-amber](screenshots/hover-whiteboard-warm-amber.png) | ![hover-whiteboard, phosphor-green](screenshots/hover-whiteboard-phosphor-green.png) | ![hover-whiteboard, retro-90s](screenshots/hover-whiteboard-retro-90s.png) |

Desk of an employee.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-desk, warm-amber](screenshots/hover-desk-warm-amber.png) | ![hover-desk, phosphor-green](screenshots/hover-desk-phosphor-green.png) | ![hover-desk, retro-90s](screenshots/hover-desk-retro-90s.png) |

Door: "Click to switch to another office".

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-door, warm-amber](screenshots/hover-door-warm-amber.png) | ![hover-door, phosphor-green](screenshots/hover-door-phosphor-green.png) | ![hover-door, retro-90s](screenshots/hover-door-retro-90s.png) |

Coffee table: "Click for the team, a retro, or an all-hands".

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-table, warm-amber](screenshots/hover-table-warm-amber.png) | ![hover-table, phosphor-green](screenshots/hover-table-phosphor-green.png) | ![hover-table, retro-90s](screenshots/hover-table-retro-90s.png) |

Printer: only its name. The `hover-printer-*.png` pictures of the C app show an older text.

Server rack with jobs.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-rack, warm-amber](screenshots/hover-rack-warm-amber.png) | ![hover-rack, phosphor-green](screenshots/hover-rack-phosphor-green.png) | ![hover-rack, retro-90s](screenshots/hover-rack-retro-90s.png) |

Clock: the time, and "Click for the settings".

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-clock, warm-amber](screenshots/hover-clock-warm-amber.png) | ![hover-clock, phosphor-green](screenshots/hover-clock-phosphor-green.png) | ![hover-clock, retro-90s](screenshots/hover-clock-retro-90s.png) |

Free desk.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![hover-free-desk, warm-amber](screenshots/hover-free-desk-warm-amber.png) | ![hover-free-desk, phosphor-green](screenshots/hover-free-desk-phosphor-green.png) | ![hover-free-desk, retro-90s](screenshots/hover-free-desk-retro-90s.png) |

An employee with a boss, and the line to the boss.

![hover-boss](screenshots/hover-boss.png)

| Target | Tooltip lines |
| --- | --- |
| Employee | Name. State. Error text after a failure. "Temporary lead" if true. "Reports to X" or "Reports to you". Harness, model, thinking level. |
| Desk with an employee | "Desk N: Name". State. "Works on #id title". "N more to-dos" or "No to-dos". "N background jobs". "Context: x% of yk tokens". |
| Free desk | "Desk N". "Free". |
| Desk of an away employee | "Away". Return time or "Manual Return". Reason. Detail. |
| Whiteboard | "To-dos: a of b done", the open items with indentation, "+N more". Or "All work is done". Or "The board is empty". |
| Server rack | "Background jobs", then "Name, state, duration: command" for each job. Or "No jobs". |
| Clock, coffee table, door | Name and the click text shown above. |
| Printer, mailbox | Name. |

State texts are "Idle", "Starting", "Working", "Cancelling", "Redirecting",
"Compacting", "Has a question for you", "Waits for a background job",
"CLI failed", and "Away".

### 1.4 Reporting lines

A pointer over an employee draws a line to the boss and a line to each
report. The two directions have different colors.

Lines from a boss to the reports.

![room-hierarchy](screenshots/room-hierarchy.png)

### 1.5 Floating badges

A badge is a small bubble above the head. Only one badge shows at a time.

| Priority | Badge | Meaning | Motion |
| ---: | --- | --- | --- |
| 1 | `?` | The employee waits for an answer from the user | Moves up and down 2 pixels |
| 2 | `!` | The last turn failed. It stays until the next start | Moves up and down 2 pixels |
| 3 | none | A toast shows for this employee | - |
| 4 | `...` | Thinks, speaks with an employee, or speaks at the table | 3 frames |
| 5 | Hourglass | Waits for a background job | 4 frames |

Away employees have no badge.

`?` badge. The employee sits at the computer and the monitor shows code.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![room-question, warm-amber](screenshots/room-question-warm-amber.png) | ![room-question, phosphor-green](screenshots/room-question-phosphor-green.png) | ![room-question, retro-90s](screenshots/room-question-retro-90s.png) |

`!` badge after a failed turn.

![room-error-badge](screenshots/room-error-badge.png)

Tooltip of the same employee: "CLI failed" and the error text.

![room-error-tooltip](screenshots/room-error-tooltip.png)

`...` badge, and a toast.

![room-badge-speech](screenshots/room-badge-speech.png)

Hourglass badge.

![room-badge-hourglass](screenshots/room-badge-hourglass.png)

### 1.6 Toast notices

A toast is a paper note above the employee with the start of the newest
message.

- Maximum 32 columns and 2 rows, then `...`.
- It shows for 7 seconds. The last 0.8 seconds fade. A pointer over it stops
  the timer.
- A message to a teammate starts with `-> Name: `.
- A click opens the bubble of the employee, or the computer if the employee is
  away.
- The paper is `#fffdf7`, the shade `#e7e0d0`, the ink `#1c1917`, in all themes.

Toast of an answer.

![toast](screenshots/toast.png)

Toast of a message to a teammate.

![toast-peer](screenshots/toast-peer.png)

Many toasts at the same time.

![toast-crowd](screenshots/toast-crowd.png)

### 1.7 Speech bubble

A click on an employee opens a short conversation without the computer. It is a
paper card in the middle of the office, in front of the other windows. Its edge has the active color while it has the keyboard.

- Width 66 columns. Maximum height is 60% of the window, but a long question
  can use more. A minimum of 3 history rows stays visible if there is space.
- The header is "Name - state" and an `x` button, above a dashed line.
- The history shows messages and memos only, not tool calls.
- The numbers of entries are chips. See [9.9 References](#99-references). A click opens the
  window of the entry, and the bubble stays. The way back of a new window is the computer of the agent.
- The composer has Mic and a gold Send, or a red Stop while a turn runs.
- A question from the employee shows as a yellow card with its options.
- `x` or Escape closes it. A click on the same employee brings it to the front. It is one of the open
  windows, see [20. Several windows](#20-several-windows). A drag of its header moves it.
- `/btw` is refused: "/btw is available only on the computer of the agent."

Open bubble. The paper is the same in all themes. The tooltip is not.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![bubble, warm-amber](screenshots/bubble-warm-amber.png) | ![bubble, phosphor-green](screenshots/bubble-phosphor-green.png) | ![bubble, retro-90s](screenshots/bubble-retro-90s.png) |

Red Stop while a turn runs and the draft is empty.

![bubble-stop](screenshots/bubble-stop.png)

Send comes back when the draft has text.

![bubble-steer](screenshots/bubble-steer.png)

Voice dictation: Mic becomes Rec.

![bubble-recording](screenshots/bubble-recording.png)

Markdown and the scrollbar.

![bubble-markdown](screenshots/bubble-markdown.png)

A long question scrolls inside its yellow card.

![bubble-question](screenshots/bubble-question.png)

Dictation of a free answer.

![bubble-question-recording](screenshots/bubble-question-recording.png)

Memo between employees.

![bubble-memo](screenshots/bubble-memo.png)

The same conversation, scrolled up.

![bubble-memo-up](screenshots/bubble-memo-up.png)

### 1.8 Nameplates, hire, fire, and Away in the room

A nameplate is above each occupied desk, with a maximum of 16 columns. An away
employee has a three-row sign in place of it: "Name: Away", the reason, and
"Back at ..." or "Manual Return". The sign has a maximum of 24 columns. A click
on it opens the computer.

Team at work.

![room-team](screenshots/room-team.png)

A new employee brings a box to the desk.

![room-hired-box](screenshots/room-hired-box.png)

A fired employee packs the box.

![room-fired-packs](screenshots/room-fired-packs.png)

The employee carries the box to the door.

![room-fired-box](screenshots/room-fired-box.png)

Employees at the coffee table after "Call Break".

![room-coffee-break](screenshots/room-coffee-break.png)

An employee visits a teammate to give a message.

![room-peer-visit](screenshots/room-peer-visit.png)

Away signs, day, Warm Amber.

![away-sign-warm-amber](screenshots/away-sign-warm-amber.png)

Away signs at night, Phosphor Green. The signs stay bright.

![away-sign-phosphor-green-night](screenshots/away-sign-phosphor-green-night.png)

Away signs, day, 90s Cozy Pixel OS.

![away-sign-retro-90s](screenshots/away-sign-retro-90s.png)

The employee goes away after a failure. A toast gives the reason.

![away-new](screenshots/away-new.png)

Tooltip of the desk of an away employee.

![away-tooltip](screenshots/away-tooltip.png)

### 1.9 Room input

- Click an employee: bubble. Click a desk: computer. Click a free desk: hire
  form. Click a prop: its window. Click the water dispenser: a sound only.
- The fridge, the kitchenette, the snack machine, the bookshelves, the
  dartboard, the lamps and the pictures move or switch with a sound. See
  "Things that play" in [room-sim-assets.md](room-sim-assets.md).
- Keys `1` to `8`, also on the keypad and without modifiers, open the computer
  of that desk when no window or bubble is open.
- An open window takes all input. The click that closes a window or a bubble
  does nothing in the room.

## 2. Desk computer

Sources: `office_ui_monitor.c`, `office_ui_chat.c`, `office_tool.c`,
`chat_editor.c`.

The title of the window is the name of the employee, or "Desk N" for a free desk. The largest screen is
116 columns x 27 rows. In a window that is too low, the form of the agent scrolls, and a long question
has fewer rows. The header has:

- a portrait, 2 lines high;
- "Name, state" in `heading`;
- harness, model, and thinking level in `muted`, with MIDDLE DOT between them;
- the buttons Activity, Work (new in v2, see [15. Work](#15-work)), and Settings. The active page button has the accent
  colors. An away employee also has the primary button Return.

After a failure the second line is the reason in the danger color. For an away
employee it is "Back at ..." or "Manual Return." and the reason.

### 2.1 Activity page (chat)

Empty conversation: "No messages yet".

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-chat-empty, warm-amber](screenshots/computer-chat-empty-warm-amber.png) | ![computer-chat-empty, phosphor-green](screenshots/computer-chat-empty-phosphor-green.png) | ![computer-chat-empty, retro-90s](screenshots/computer-chat-empty-retro-90s.png) |

Conversation, a closed `/btw` row, and a two-line draft. Send is enabled.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-draft, warm-amber](screenshots/computer-draft-warm-amber.png) | ![computer-draft, phosphor-green](screenshots/computer-draft-phosphor-green.png) | ![computer-draft, retro-90s](screenshots/computer-draft-retro-90s.png) |

From top to bottom: the context bar, the history, and the composer.

**Context bar.** "Context", then a row of blocks 8 pixels wide, then the text
"~123 / 300K (0%)" or "n/a". Blocks use `led`. From 70% they use `heading`, and
from 90% `danger_border`.

Context at 75%.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-context-75, warm-amber](screenshots/computer-context-75-warm-amber.png) | ![computer-context-75, phosphor-green](screenshots/computer-context-75-phosphor-green.png) | ![computer-context-75, retro-90s](screenshots/computer-context-75-retro-90s.png) |

Context at 95%.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-context-95, warm-amber](screenshots/computer-context-95-warm-amber.png) | ![computer-context-95, phosphor-green](screenshots/computer-context-95-phosphor-green.png) | ![computer-context-95, retro-90s](screenshots/computer-context-95-retro-90s.png) |

The state "Compacting" and its card.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-compacting, warm-amber](screenshots/computer-compacting-warm-amber.png) | ![computer-compacting, phosphor-green](screenshots/computer-compacting-phosphor-green.png) | ![computer-compacting, retro-90s](screenshots/computer-compacting-retro-90s.png) |

**References.** The numbers of entries in a message or a memo are chips. See
[9.9 References](#99-references).

**Messages.** A message is a box with a maximum of 90% of the width. User
messages are at the right in the accent colors. Agent messages are at the left
on `panel`. The head has the name ("You", "You", MIDDLE DOT, "Queued", or the
employee name), the time, and a Copy button. Copy shows "Copied!" for 1.2
seconds. The time is `HH:MM` today, or `Dec 24, 16:05` on an older day. The body
shows Markdown.

Times of messages.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-times, warm-amber](screenshots/computer-times-warm-amber.png) | ![computer-times, phosphor-green](screenshots/computer-times-phosphor-green.png) | ![computer-times, retro-90s](screenshots/computer-times-retro-90s.png) |

Times on memo cards.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-times-memo, warm-amber](screenshots/computer-times-memo-warm-amber.png) | ![computer-times-memo, phosphor-green](screenshots/computer-times-memo-phosphor-green.png) | ![computer-times-memo, retro-90s](screenshots/computer-times-memo-retro-90s.png) |

"Copied!" on a Copy button, a closed group with a failed call, and the hourglass state text.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-copied, warm-amber](screenshots/computer-copied-warm-amber.png) | ![computer-copied, phosphor-green](screenshots/computer-copied-phosphor-green.png) | ![computer-copied, retro-90s](screenshots/computer-copied-retro-90s.png) |

**Tool call cards.** A card is one row: caret, icon, label, target, note, fact,
badge. A colored edge at the left shows the state. A click opens a terminal
below it. A click on the terminal copies its text ("Copied."). A drag
selects a part of it. See [9.10 Text to select](#910-text-to-select).

- Labels: READ, EDIT, EXEC, SEARCH, WRITE, MCP, WHITEBOARD, SERVER RACK,
  PRINTER, DIRECTORY, TOOL, ASIDE.
- Badges: RUN, OK, ERR, OFF.
- Facts: the duration, or `+a -b` lines for an edit.
- Four or more calls in sequence become one group, "N TOOL CALLS", with
  "N failed".
- The terminal has a title bar such as "SHELL OUTPUT" with "exit 0", "DIFF" with
  the file, or "WHITEBOARD", MIDDLE DOT, "TO-DOS" with "0/1 done".
- Details stop at 32768 bytes.

Open EXEC card.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-exec, warm-amber](screenshots/computer-tool-exec-warm-amber.png) | ![computer-tool-exec, phosphor-green](screenshots/computer-tool-exec-phosphor-green.png) | ![computer-tool-exec, retro-90s](screenshots/computer-tool-exec-retro-90s.png) |

Group of tool calls with one failed call.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-group, warm-amber](screenshots/computer-tool-group-warm-amber.png) | ![computer-tool-group, phosphor-green](screenshots/computer-tool-group-phosphor-green.png) | ![computer-tool-group, retro-90s](screenshots/computer-tool-group-retro-90s.png) |

EDIT card with a diff.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-edit, warm-amber](screenshots/computer-tool-edit-warm-amber.png) | ![computer-tool-edit, phosphor-green](screenshots/computer-tool-edit-phosphor-green.png) | ![computer-tool-edit, retro-90s](screenshots/computer-tool-edit-retro-90s.png) |

MEMO card. Memos between employees are always open.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-memo, warm-amber](screenshots/computer-memo-warm-amber.png) | ![computer-memo, phosphor-green](screenshots/computer-memo-phosphor-green.png) | ![computer-memo, retro-90s](screenshots/computer-memo-retro-90s.png) |

Open EXEC card below a memo.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-shell, warm-amber](screenshots/computer-tool-shell-warm-amber.png) | ![computer-tool-shell, phosphor-green](screenshots/computer-tool-shell-phosphor-green.png) | ![computer-tool-shell, retro-90s](screenshots/computer-tool-shell-retro-90s.png) |

Open WHITEBOARD card with a list of to-dos.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-todo-list, warm-amber](screenshots/computer-tool-todo-list-warm-amber.png) | ![computer-tool-todo-list, phosphor-green](screenshots/computer-tool-todo-list-phosphor-green.png) | ![computer-tool-todo-list, retro-90s](screenshots/computer-tool-todo-list-retro-90s.png) |

WHITEBOARD card of a new to-do.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-todo-create, warm-amber](screenshots/computer-tool-todo-create-warm-amber.png) | ![computer-tool-todo-create, phosphor-green](screenshots/computer-tool-todo-create-phosphor-green.png) | ![computer-tool-todo-create, retro-90s](screenshots/computer-tool-todo-create-retro-90s.png) |

SERVER RACK card.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-job, warm-amber](screenshots/computer-tool-job-warm-amber.png) | ![computer-tool-job, phosphor-green](screenshots/computer-tool-job-phosphor-green.png) | ![computer-tool-job, retro-90s](screenshots/computer-tool-job-retro-90s.png) |

Job card with an exit code that is not zero.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-job-output, warm-amber](screenshots/computer-tool-job-output-warm-amber.png) | ![computer-tool-job-output, phosphor-green](screenshots/computer-tool-job-output-phosphor-green.png) | ![computer-tool-job-output, retro-90s](screenshots/computer-tool-job-output-retro-90s.png) |

DIRECTORY card: desks in use, and state badges.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-directory, warm-amber](screenshots/computer-tool-directory-warm-amber.png) | ![computer-tool-directory, phosphor-green](screenshots/computer-tool-directory-phosphor-green.png) | ![computer-tool-directory, retro-90s](screenshots/computer-tool-directory-retro-90s.png) |

PRINTER card. It is open from the start and has an Open button.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-tool-files, warm-amber](screenshots/computer-tool-files-warm-amber.png) | ![computer-tool-files, phosphor-green](screenshots/computer-tool-files-phosphor-green.png) | ![computer-tool-files, retro-90s](screenshots/computer-tool-files-retro-90s.png) |

**Side question.** `/btw` asks without a change of the conversation. The row has
the label ASIDE. The open card has the title "SIDE QUESTION", the question, a
line, and the answer.

Closed ASIDE row.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-btw, warm-amber](screenshots/computer-btw-warm-amber.png) | ![computer-btw, phosphor-green](screenshots/computer-btw-phosphor-green.png) | ![computer-btw, retro-90s](screenshots/computer-btw-retro-90s.png) |

Open ASIDE card.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-btw-open, warm-amber](screenshots/computer-btw-open-warm-amber.png) | ![computer-btw-open, phosphor-green](screenshots/computer-btw-open-phosphor-green.png) | ![computer-btw-open, retro-90s](screenshots/computer-btw-open-retro-90s.png) |

**Composer.** The placeholder is "Say something to Name...". The field has a
maximum of 5 visible rows and then scrolls. The buttons are Mic and Send.

- While a turn runs and the draft is empty, Send becomes a red Stop. For 0.5
  seconds after a send, Stop ignores clicks.
- While a turn runs and the draft has text, Send gives the text to the running
  turn or puts it in the queue.
- Mic becomes a red Rec while it records. Ctrl+R does the same. Enter while it
  records stops it and sends the text.
- Commands: `/clear`, `/new`, `/compact`, `/btw`.
- The draft stays when the window closes and after a restart. After Stop or
  Away, user text that the agent did not take goes back to the start of the
  draft.
- An away employee does not take a prompt. The notice says to click Return, and
  the draft stays.

Stop during a turn.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-stop, warm-amber](screenshots/computer-stop-warm-amber.png) | ![computer-stop, phosphor-green](screenshots/computer-stop-phosphor-green.png) | ![computer-stop, retro-90s](screenshots/computer-stop-retro-90s.png) |

Send during a turn, with a draft.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-steer, warm-amber](screenshots/computer-steer-warm-amber.png) | ![computer-steer, phosphor-green](screenshots/computer-steer-phosphor-green.png) | ![computer-steer, retro-90s](screenshots/computer-steer-retro-90s.png) |

Dictation.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-recording, warm-amber](screenshots/computer-recording-warm-amber.png) | ![computer-recording, phosphor-green](screenshots/computer-recording-phosphor-green.png) | ![computer-recording, retro-90s](screenshots/computer-recording-retro-90s.png) |

**Question card.** It takes the place of the composer while the employee waits.

- The title has the prefix "(1/2) " if there is more than one question.
- The text has a maximum of 8 rows and then scrolls.
- Options start with `[ ] ` or `[x] ` and have a maximum of 3 rows each.
- A field "Type an answer..." and Mic permit a free answer.
- Buttons: Dismiss, Back, Next, and Submit. Submit is disabled without an answer.
- Up and Down move between options, Space selects, Enter continues, Tab and
  Shift+Tab move the focus.

First of two questions.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-question, warm-amber](screenshots/computer-question-warm-amber.png) | ![computer-question, phosphor-green](screenshots/computer-question-phosphor-green.png) | ![computer-question, retro-90s](screenshots/computer-question-retro-90s.png) |

One question. Submit is disabled.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-question-single, warm-amber](screenshots/computer-question-single-warm-amber.png) | ![computer-question-single, phosphor-green](screenshots/computer-question-single-phosphor-green.png) | ![computer-question-single, retro-90s](screenshots/computer-question-single-retro-90s.png) |

**Scrollbars.** The history, a long message in the composer, and a long
question each have a bar that the user can drag. PageUp, PageDown, and the wheel
(3 rows) also scroll the history. New text keeps the view at the end only if it
was at the end.

Drag of the history bar.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-scroll-history, warm-amber](screenshots/computer-scroll-history-warm-amber.png) | ![computer-scroll-history, phosphor-green](screenshots/computer-scroll-history-phosphor-green.png) | ![computer-scroll-history, retro-90s](screenshots/computer-scroll-history-retro-90s.png) |

Bar of the composer.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-scroll-draft, warm-amber](screenshots/computer-scroll-draft-warm-amber.png) | ![computer-scroll-draft, phosphor-green](screenshots/computer-scroll-draft-phosphor-green.png) | ![computer-scroll-draft, retro-90s](screenshots/computer-scroll-draft-retro-90s.png) |

Bar of a question.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-scroll-question, warm-amber](screenshots/computer-scroll-question-warm-amber.png) | ![computer-scroll-question, phosphor-green](screenshots/computer-scroll-question-phosphor-green.png) | ![computer-scroll-question, retro-90s](screenshots/computer-scroll-question-retro-90s.png) |

### 2.2 Hire form

A free desk opens this form with the title "Hire an agent".

Empty hire form.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-hire, warm-amber](screenshots/computer-hire-warm-amber.png) | ![computer-hire, phosphor-green](screenshots/computer-hire-phosphor-green.png) | ![computer-hire, retro-90s](screenshots/computer-hire-retro-90s.png) |

An error message, an instructions preset, and a selected skill.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-hire-filled, warm-amber](screenshots/computer-hire-filled-warm-amber.png) | ![computer-hire-filled, phosphor-green](screenshots/computer-hire-filled-phosphor-green.png) | ![computer-hire-filled, retro-90s](screenshots/computer-hire-filled-retro-90s.png) |

Open Harness menu.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-menu, warm-amber](screenshots/computer-menu-warm-amber.png) | ![computer-menu, phosphor-green](screenshots/computer-menu-phosphor-green.png) | ![computer-menu, retro-90s](screenshots/computer-menu-retro-90s.png) |

A menu opens upward if there is no space below. It scrolls after 8 rows.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-menu-up, warm-amber](screenshots/computer-menu-up-warm-amber.png) | ![computer-menu-up, phosphor-green](screenshots/computer-menu-up-phosphor-green.png) | ![computer-menu-up, retro-90s](screenshots/computer-menu-up-retro-90s.png) |

| Column | Field | Details |
| --- | --- | --- |
| Left | Name | Placeholder "Employee name" |
| Left | Reports to | "You (Boss)" or an employee |
| Left | Look | 16 avatars in 2 rows of 8. The avatar of another employee of the floor is gray, and a click on it does nothing. The first free avatar is chosen at the start |
| Left | Harness | Pi, Claude Code, AGY, Codex, GitHub Copilot |
| Left | Model | List of the harness. Without models: "Add models in the clock settings" |
| Left | Thinking | One button for each level of the model |
| Right | Auto-compact at | Default 250K. Placeholder "Off" |
| Right | Auto-claim to-dos | Toggle `[ ]` or `[x]` |
| Right | Instructions | Menu "Use a preset..." (Team Lead, Engineer, Reviewer, and user or project presets), Mic (section 16), and an area "What this agent does" |
| Right | Skills (N) | Checklist. A missing file has the suffix " (file is missing)" |

The primary button is Hire. Messages: "Enter a name.", "Select a harness, a
model, and a thinking level.", and "Enter a token count such as 250K, or leave
it blank.". Escape closes an open menu first, and then the window. A click outside closes an open
menu only. Tab moves the focus.

### 2.3 Settings page

The page is the same form with Save. Name, Look, and Harness show a padlock and
cannot change. A good save shows "Saved.". Save stays enabled while the employee
works. A change of the model or the thinking level is then refused: "Cannot
change configuration while the agent is working or waiting for an answer.". Other
changes are saved at once.

Settings of an employee.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-settings, warm-amber](screenshots/computer-settings-warm-amber.png) | ![computer-settings, phosphor-green](screenshots/computer-settings-phosphor-green.png) | ![computer-settings, retro-90s](screenshots/computer-settings-retro-90s.png) |

Settings while the employee works.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-settings-busy, warm-amber](screenshots/computer-settings-busy-warm-amber.png) | ![computer-settings-busy, phosphor-green](screenshots/computer-settings-busy-phosphor-green.png) | ![computer-settings-busy, retro-90s](screenshots/computer-settings-busy-retro-90s.png) |

Settings with changed values.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-settings-saved, warm-amber](screenshots/computer-settings-saved-warm-amber.png) | ![computer-settings-saved, phosphor-green](screenshots/computer-settings-saved-phosphor-green.png) | ![computer-settings-saved, retro-90s](screenshots/computer-settings-saved-retro-90s.png) |

In a window of 640 x 360 the form scrolls.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-settings-small, warm-amber](screenshots/computer-settings-small-warm-amber.png) | ![computer-settings-small, phosphor-green](screenshots/computer-settings-small-phosphor-green.png) | ![computer-settings-small, retro-90s](screenshots/computer-settings-small-retro-90s.png) |

Bar of the instructions.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-scroll-instructions, warm-amber](screenshots/computer-scroll-instructions-warm-amber.png) | ![computer-scroll-instructions, phosphor-green](screenshots/computer-scroll-instructions-phosphor-green.png) | ![computer-scroll-instructions, retro-90s](screenshots/computer-scroll-instructions-retro-90s.png) |

Bar of the skills list.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-scroll-skills, warm-amber](screenshots/computer-scroll-skills-warm-amber.png) | ![computer-scroll-skills, phosphor-green](screenshots/computer-scroll-skills-phosphor-green.png) | ![computer-scroll-skills, retro-90s](screenshots/computer-scroll-skills-retro-90s.png) |

### 2.4 Fire

"Fire..." is at the left of the footer in the danger colors. It changes the
footer to "Fire Name?" with Keep and a solid red "Yes, fire". A gap of 12 columns
keeps the two apart. Escape leaves the computer, and the employee stays. A
working employee also stays: "Wait for the agent to stop before
deleting it.".

Fire question.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-fire, warm-amber](screenshots/computer-fire-warm-amber.png) | ![computer-fire, phosphor-green](screenshots/computer-fire-phosphor-green.png) | ![computer-fire, retro-90s](screenshots/computer-fire-retro-90s.png) |

### 2.5 Away

An employee goes away after a usage limit or a failure that continues. The
header shows the reason and the Return button.

Computer of an away employee.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![computer-away, warm-amber](screenshots/computer-away-warm-amber.png) | ![computer-away, phosphor-green](screenshots/computer-away-phosphor-green.png) | ![computer-away, retro-90s](screenshots/computer-away-retro-90s.png) |

## 3. Whiteboard

Source: `ui/todos.rs`, `ui/timeline.rs`, `ui/tags.rs` and `ui/composer.rs`. Title: "Whiteboard". The largest screen is 148 x 30
cells. The other prop windows have 116 x 27. X or Escape closes it. If another window
opened it, see [14. Way back](#14-way-back).

**Known difference:** the priority, the tags, the wider window, the view of a to-do and its files are
new in v2. The pictures `whiteboard-*.png` of the C app show the old window. This command draws the new states:

```sh
nix develop .#ci --command tools/capture.sh v2-whiteboard-text-warm-amber v2-whiteboard-history-warm-amber v2-whiteboard-edit-warm-amber v2-whiteboard-filter-open-warm-amber
```

Hierarchy with all status marks, and the selected to-do.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard, warm-amber](screenshots/whiteboard-warm-amber.png) | ![whiteboard, phosphor-green](screenshots/whiteboard-phosphor-green.png) | ![whiteboard, retro-90s](screenshots/whiteboard-retro-90s.png) |

The toolbar has "New to-do" (primary), "Hide completed" or "Show completed", and the
filter. "Hide completed" hides the completed and the cancelled to-dos, with their subtasks. The list at the left has 60% of the width, or less if the right side needs the space.

The filter is a box with "All tags" or the chosen tags. Its list has "All tags" and each tag
that a to-do has, with `[x]` or `[ ]`. A click on a tag changes the mark, and the list stays
open. Escape, the box, or a click outside closes it. A to-do needs one of the chosen tags. A
parent without one stays in `muted` if a to-do below it has one. A filter that would hide
unsaved changes is refused.

| Mark | Status | Color key |
| --- | --- | --- |
| `[ ]` | Pending | `text` |
| `[~]` | In progress | `heading` |
| `[x]` | Completed | `led` |
| `[!]` | Blocked | `danger_border` |
| `[-]` | Cancelled | `muted` |

A row has one line: the mark, `#id title` with 2 columns of indentation for each level, the
priority, at most 2 tags, and the assignee in 10 columns. "..." stands for more tags. The
chosen tags of the filter come first. In a small window, the rows have no tags and 6 columns
for the assignee. To-dos with the same parent are in the order of their priority, then of
their ID. Completed and cancelled titles are `muted`. A click
on the mark changes the to-do to completed or back. A click on the row shows the to-do.

### 3.1 View

The right side shows the selected to-do:

- "To-do #N", and "Show ticket" if it is a to-do of a ticket. Below is the title in `heading`, on at most
  two lines.
- The pages Details and History, as two buttons. The open one is primary. The page stays when the user
  selects another to-do. A link from another window opens Details.
- "Delete...", "Show work", "Add subtask" and Edit, on both pages.

Details:

- The attached files as buttons, as in a ticket. A click opens the Printer at that file.
- The complete title, only if it needs more than two lines.
- The facts: Status with its mark, Priority, "Assigned to" with the name or "Nobody", and Tags. Without
  tags there is no such row.
- The description as a document, with chips for the numbers of entries (see [9.9 References](#99-references)),
  pictures, links to the attached files, and a selection of the text with the mouse. It scrolls.

If the description has no space for 6 rows below the facts, for example at 640 x 360, the facts scroll
with it.

History has one entry for each event, the oldest first. The end is visible until the user scrolls up.
An entry has the time of today or the date in `muted`, and then who did what:

| Event | Text after the name, or after "You" |
| --- | --- |
| Creation, ticket | "created it", "linked it to" and the ticket |
| Status, priority | "set it to In progress", "set the priority to High" |
| Assignee | "took it", "gave it to Bob", "took it from Bob", "gave it back" |
| File | "added" or "removed", and the file |
| Mail | "sent", and the mail |
| Work | "started the work", "handed in the work", "sent back the work", "approved the work" |

- A ticket, a file and a mail are chips, as in [9.9 References](#99-references). If the entry is gone,
  its number and its name are there as text.
- Long texts continue on the next line. A chip without space begins a new line.
- A to-do from before this version has "No history yet.".

### 3.2 Editor

Edit, "New to-do" and "Add subtask" open the form. Its title is "To-do #N", "New to-do", or "New
subtask of #N". Fields: Title ("What to do", one line, maximum 256 bytes), Status (5 choices), Priority
(4 choices), Assigned to (a box with a list of the names and "Nobody"), Tags ("Add a tag"), and
Description ("Details for the agent"). The description is the editor of section 12.4: Mic (section 16),
Write, Preview, `@` for the list of files, and files or pictures from a drop or the clipboard. A drop of
files on a to-do in the view opens its form.

The form has one row of buttons at the bottom: "Attach..." at the left, and Cancel and Save, or Add, at
the right. This row does not scroll. The attached files with their `x` are between the buttons of the
description and its text, in at most 2 rows, and then they scroll. Without files there is no such row.

| Priority | Color keys |
| --- | --- |
| `urgent` | `err`, `err_border`, `err_text` |
| `high` | `run`, `run_border`, `run_text` |
| `normal` | `text`, no box |
| `low` | `muted`, no box |

A space, a comma or Enter ends a tag. The `x` removes one, and Backspace in the empty field
removes the last one. The field grows to 3 rows of tags, and then it scrolls. A wrong tag
stays in the field, and the message line has the reason until the user corrects the tag. Save
also takes a tag without its end.

While the user types a tag, a list below the field shows the tags of all to-dos that fit: first those
that start with the text, then those that have it inside. It does not have the tags of this to-do. The
look is the same as for the `@` list of a ticket, with at most 6 rows. If there is no space below, the
list is above the field. If the rows fit on no side, the list is on the side with more space and has
fewer rows. It never covers the field.

- The first tag that starts with the text is selected. Enter, Tab or a click takes a tag.
- If the tags only have the text inside, none is selected, and Enter adds the text as a new tag. A
  space or a comma always adds the text.
- Escape or a click outside closes the list. Without a tag that fits, there is no list.

| State | Buttons |
| --- | --- |
| View | "Delete...", "Show work", "Add subtask", Edit |
| Delete question | Keep and "Yes, delete" |
| Form of a to-do | Cancel and Save. Save needs a change |
| Form of a new to-do | Cancel and Add. Add needs a title |

- Save and Add close the form and show the to-do. While Office copies the files, the form is disabled.
  An error shows in the message line, and the form stays.
- Cancel drops the changes and shows the to-do from before.
- With changes in the form, another to-do or another form is refused: "Save or cancel your changes
  first." A form without changes closes.

New in v2: if the description has no space for 3 rows, for example at 640 x 360, the fields scroll and
the buttons stay.

"Show work" opens the page of section 15. It is disabled if the to-do has no work or no
assignee. If the work is not approved, the delete question names it: "Delete #4? The work of
#4 is not approved."

New subtask.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-subtask, warm-amber](screenshots/whiteboard-subtask-warm-amber.png) | ![whiteboard-subtask, phosphor-green](screenshots/whiteboard-subtask-phosphor-green.png) | ![whiteboard-subtask, retro-90s](screenshots/whiteboard-subtask-retro-90s.png) |

Delete question with the number of subtasks. The delete includes them.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-delete, warm-amber](screenshots/whiteboard-delete-warm-amber.png) | ![whiteboard-delete, phosphor-green](screenshots/whiteboard-delete-phosphor-green.png) | ![whiteboard-delete, retro-90s](screenshots/whiteboard-delete-retro-90s.png) |

Pointer over "Delete...": the button is solid red.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-delete-hover, warm-amber](screenshots/whiteboard-delete-hover-warm-amber.png) | ![whiteboard-delete-hover, phosphor-green](screenshots/whiteboard-delete-hover-phosphor-green.png) | ![whiteboard-delete-hover, retro-90s](screenshots/whiteboard-delete-hover-retro-90s.png) |

Pointer over "Yes, delete".

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-delete-confirm-hover, warm-amber](screenshots/whiteboard-delete-confirm-hover-warm-amber.png) | ![whiteboard-delete-confirm-hover, phosphor-green](screenshots/whiteboard-delete-confirm-hover-phosphor-green.png) | ![whiteboard-delete-confirm-hover, retro-90s](screenshots/whiteboard-delete-confirm-hover-retro-90s.png) |

"Save or cancel your changes first."

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-unsaved, warm-amber](screenshots/whiteboard-unsaved-warm-amber.png) | ![whiteboard-unsaved, phosphor-green](screenshots/whiteboard-unsaved-phosphor-green.png) | ![whiteboard-unsaved, retro-90s](screenshots/whiteboard-unsaved-retro-90s.png) |

Completed and cancelled to-dos are hidden.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-filter, warm-amber](screenshots/whiteboard-filter-warm-amber.png) | ![whiteboard-filter, phosphor-green](screenshots/whiteboard-filter-phosphor-green.png) | ![whiteboard-filter, retro-90s](screenshots/whiteboard-filter-retro-90s.png) |

A refused change: "Cannot add a subtask below a completed or cancelled to-do."

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-refused, warm-amber](screenshots/whiteboard-refused-warm-amber.png) | ![whiteboard-refused, phosphor-green](screenshots/whiteboard-refused-phosphor-green.png) | ![whiteboard-refused, retro-90s](screenshots/whiteboard-refused-retro-90s.png) |

Drag of the list bar.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-scroll, warm-amber](screenshots/whiteboard-scroll-warm-amber.png) | ![whiteboard-scroll, phosphor-green](screenshots/whiteboard-scroll-phosphor-green.png) | ![whiteboard-scroll, retro-90s](screenshots/whiteboard-scroll-retro-90s.png) |

Other texts: "Select a to-do, or add a new one.", "The board is empty.", "All
to-dos are completed or cancelled.", "No to-do has these tags.", "Someone deleted this to-do.", "Could
not read the to-dos.". Tab moves from the title to the tags and the description. Enter in the title saves.

Empty whiteboard.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![whiteboard-empty, warm-amber](screenshots/whiteboard-empty-warm-amber.png) | ![whiteboard-empty, phosphor-green](screenshots/whiteboard-empty-phosphor-green.png) | ![whiteboard-empty, retro-90s](screenshots/whiteboard-empty-retro-90s.png) |

## 4. Printer

Source: `ui/files.rs`. Window title: "Printer". The printer has all files that get into
the office. The rules of the store are in
[v2-architecture.md](v2-architecture.md#35-printer).

**Known difference:** the window is new in v2. The pictures `printer-*.png` and
`hover-printer-*.png` of the C app show the old window, and no scene compares with
them. This command draws all states in the 3 themes as
`target/captures/v2/v2-printer-*.png`:

```fish
nix develop .#ci --command tools/capture.sh
```

The window has no counts, filters, hints or explanations. It has no toolbar. Only the
button of [14. Way back](#14-way-back) adds a row at the top.

### 4.1 List

The list at the left has 48% of the width, with the newest file first. A row has the
icon of the file kind, the name, the number of the newest ticket that uses it, who
added it ("You", the name of the agent, or the name of the source, for example "Browser",
"Game" or "CI"), and the time.

Empty list: "The printer is empty."

With less than 76 columns, the window shows the list or the file. A click on a row opens the file, with its
name in the top row. `< Files` and Escape go back to the list.

### 4.2 File

The right side has the name, the facts, the preview and the buttons.

| Fact | Text |
| --- | --- |
| From | Who, and the day and time: "Ada, today 12:02", "yesterday 16:05", "Dec 22, 16:05" |
| Size | "131 B". An image has also its width and height. A sound has also its length, sample rate and channels: "15 KB, 0.17 s, 44.1 kHz, mono", "1.2 MB, 0:18, 48 kHz, stereo". A long text adds "only the start is visible". "not readable" if the copy is gone |
| Used in | Each ticket as `#id title`, each to-do as `Todo #id title`, and each mail as "Mail from <name>" with the agent or the tool that started it, or "Mail to <name>" if the user started it. A click opens it. More than 3 rows scroll |
| Until | The end of the 24 hours. Only if no ticket, to-do or mail uses the file, and the user does not keep it |

- Markdown shows as a document. Other text shows its source.
- An image is scaled down to fit and centered. A click on it opens the large image of section 4.4.
- A WAV, OGG or MP3 file of at most 64 MB shows its wave as bars, with a line at the
  current place. The played part has the color `border_active`, the rest is dim. Below are
  Play or Pause, and the time: "0:07 / 0:18", or "0.00 / 0.17" for less than 10 seconds.
  A click or a drag on the wave goes to this place. At its end the sound stops and goes
  back to the start. It stops also when the user selects another file, leaves or closes the
  window, or goes to another floor. It plays also with "Sounds" off (section 8.1).
- A sound with a problem: "Could not decode sound.", "Sound exceeds the preview size
  limit.", or, for example for a WAV with 8 bits, "No preview available for this sound
  format." A problem with the audio device is a notice.
- A supported video shows its first frame with the sign for play. The size is "1280 x 720, 0:14, 4.2 MB". A
  click on it opens the large video of section 4.5. Video previews require
  `ffmpeg` and `ffprobe` on PATH. Open can play a video externally, including if Office
  cannot decode it.
- Other kinds, also FLAC, M4A and OPUS: "No preview available for this file type."
- No copy: "File missing or inaccessible.", and Open is disabled.

| Button | Shows for | Action |
| --- | --- | --- |
| "Delete..." (danger) | A file that no ticket or mail uses | The question "Delete <name>?" with Cancel and "Yes, delete". Escape is Cancel |
| "Copy path" | All | The path of the copy. "Copied the path." |
| Keep | A file that no ticket or mail uses | The file stays. The button is then in the active look. One more click ends it, and 24 hours start |
| Four corners (primary, no label) | An image or a video with a preview | The large image of section 4.4, or the large video of section 4.5 |
| Open (primary, but not for a video with a preview) | All files but images, for example an HTML page. A short row leaves it out for a video, because the large video has it | The default application |

Messages and errors show in the line at the bottom. If the file goes away while the
window shows it: "This file is not in the printer any more."

### 4.3 Add a file

A drop of files on the window and a paste of an image add them, from "You". The window
then shows the new file. There is no button for it, because the user attaches a file
where it is needed.

### 4.4 Large image

Source: `ui/image_viewer.rs`. The case covers the window of the Office, with the usual margin. The image has all
pixels of its file. There are no scanlines over it. The top row has:

- `< Printer`, which goes back to the page of the file, also if another window opened the Printer.
- The file name in `heading`.
- `-`, the zoom in percent, and `+`.
- "1:1" while the image fits into the window, and Fit after a zoom. At 100%, one pixel of the image is
  one pixel of the window. If the complete image fits at 100%, Fit is disabled.
- X, which closes the Printer.

| Input | Action |
| --- | --- |
| `+`, `-`, wheel | One step is 25%. A step stops at 100% and at the size of Fit. The limits are 25%, or Fit if it is smaller, and 800% |
| `0` | Fit |
| Drag with the left button | Move an image that is larger than the view. It stops at the edge of the image |
| Escape, the back button of the mouse | Back to the page of the file |

At the start, the complete image fits into the window, and a small image keeps its size. The wheel keeps the
place at the pointer. The buttons and the keys keep the middle of the view. From 200%, the pixels have
hard edges. If the file goes away, the page of the Printer shows again.

### 4.5 Large video

Source: `ui/video_viewer.rs`. It covers the window of the Office as a large image does, and it closes in the
same ways. The complete video fits into the window, but it is not larger than its own size. It plays at once,
without its sound. The top row has `< Printer`, the file name, Open (the default application) and X. The
bottom row has:

- Play or Pause. Space does the same.
- The time bar. The played part has the color `border_active`, the rest is dim. A click or a drag goes to
  this time, and the picture follows the drag. The video goes on after the drag if it played before.
- The time: "0:04 / 0:14", or "0.40 / 0.50" for less than 10 seconds. A video that does not tell its length
  shows only the time, without a bar.
- Loop, in the active look while it is on. At its end the video starts again, or it stops.

The video stops when the user goes to another floor or, in a small Office, to another window. It closes with
its window. An error of the decoder shows in the line at the bottom.

## 5. Server rack

Source: `office_ui_jobs.c`. Window title: "Server Rack".

A running job with its live output, and a failed job.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack, warm-amber](screenshots/rack-warm-amber.png) | ![rack, phosphor-green](screenshots/rack-phosphor-green.png) | ![rack, retro-90s](screenshots/rack-retro-90s.png) |

The left side has two parts: Commands (section 5.1) and, below them, the jobs of the agents. The pictures
of version 1 show the jobs without the commands. The pictures of version 2 are
`target/captures/v2/v2-rack-*.png`.

The title of the jobs is "Background jobs: N active, M finished". Active jobs are first. In
each part the last start is first. A row has a 6-pixel state dot, the owner, the
state, the duration, the command, the start time, and a danger button: Stop for
an active job, or MULTIPLICATION SIGN and "Delete" for a finished one.

- States: queued, "waits for X", starting, running, stopping, timing out, finishing, done,
  stopped, timed out, terminated, failed. A queued job shows the time since it got its place in the
  queue.
- Durations: `2.8s` below a minute, `5m 00s` below an hour, then `1h 05m`.
- The right side has "Name, job #N state duration, exit code X", "Started ...,
  ended ...", the description (maximum 3 rows), the command (maximum one third of the height), and
  the output. A queued job has "Queued ...".
- The output follows the end while the view is at the end. Scroll up to stop
  this, and scroll to the end to start it again.
- If the start of the output is gone: "(The start of the output is not
  available.)".
- A finished job stays for 1 hour, with a maximum of 16 for each agent.
- Empty list: "No agent has a background job.".

Duration of more than one minute: `1m 03s`.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-minutes, warm-amber](screenshots/rack-minutes-warm-amber.png) | ![rack-minutes, phosphor-green](screenshots/rack-minutes-phosphor-green.png) | ![rack-minutes, retro-90s](screenshots/rack-minutes-retro-90s.png) |

Empty server rack.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-empty, warm-amber](screenshots/rack-empty-warm-amber.png) | ![rack-empty, phosphor-green](screenshots/rack-empty-phosphor-green.png) | ![rack-empty, retro-90s](screenshots/rack-empty-retro-90s.png) |

Order of active and finished jobs.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-order, warm-amber](screenshots/rack-order-warm-amber.png) | ![rack-order, phosphor-green](screenshots/rack-order-phosphor-green.png) | ![rack-order, retro-90s](screenshots/rack-order-retro-90s.png) |

A finished job with exit code 3.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-ended, warm-amber](screenshots/rack-ended-warm-amber.png) | ![rack-ended, phosphor-green](screenshots/rack-ended-phosphor-green.png) | ![rack-ended, retro-90s](screenshots/rack-ended-retro-90s.png) |

Pointer over Stop.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-stop-hover, warm-amber](screenshots/rack-stop-hover-warm-amber.png) | ![rack-stop-hover, phosphor-green](screenshots/rack-stop-hover-phosphor-green.png) | ![rack-stop-hover, retro-90s](screenshots/rack-stop-hover-retro-90s.png) |

Pointer over Delete of a finished job.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![rack-delete-hover, warm-amber](screenshots/rack-delete-hover-warm-amber.png) | ![rack-delete-hover, phosphor-green](screenshots/rack-delete-hover-phosphor-green.png) | ![rack-delete-hover, retro-90s](screenshots/rack-delete-hover-retro-90s.png) |

### 5.1 Commands

New in v2. Sources: `ui/jobs.rs` and `ui/command.rs`. The user saves commands for the project, and
starts and stops them. 4 rows are visible, or 2 in a low window.

- A row has the state dot, the name, the state at the right if it is not running, and a button with only
  an icon: a green triangle starts the command, and a red square stops it.
- The right side shows the selected command: name, description, Load, Priority, Timeout, Status, Time,
  the command after `$`, and the output. Edit is at the bottom right.
- After an edit, `$` shows the new command. A job that runs shows the command of its start until its end.
- After its end, a command keeps its status and its output until the next start.
- "+ Add" and Edit open the form on the complete right side: Name, Description, Command, Folder, then
  Load, GPU, Priority and Timeout in one row. Each label is above its box.
- Save needs a name, a description and a command. An error of the engine is at the bottom, and the
  form stays open. An exclusive command must have a timeout.
- "Delete..." is disabled while the command runs. It asks "Delete X?".
- Another row or "+ Add" does not drop changes: "Save or cancel your changes first.". The form keeps
  its text if the window closes.
- Escape closes an open list, then the question, then the form, then the window.
- With less than 92 columns, the window shows the two lists or the details of one row. A click on a row
  opens the details, with Edit in the top row. `< Jobs` and Escape go back. The form has its buttons in
  the top row, and Name and Folder side by side.

## 6. Coffee table

Source: `office_ui_coffee.c`. Window title: "Coffee Table". Title:
"COFFEE TABLE". Tabs: Team, "Team Retro", "All-Hands".

### 6.1 Team

Team tab.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-team, warm-amber](screenshots/coffee-team-warm-amber.png) | ![coffee-team, phosphor-green](screenshots/coffee-team-phosphor-green.png) | ![coffee-team, retro-90s](screenshots/coffee-team-retro-90s.png) |

The toolbar has "Call idle employees away from their desks to the coffee table."
and "Call Break". Call Break closes the window, and the idle employees walk to the
table. Each card has a face, the name, a role line, and a badge. The role line is
"Boss", "Reports to you", or "Reports to X", with the desk number, and "Temporary
lead" if true. The badge is Lounge, "Coffee table", a state, or a red Away. An
away card also has the reason, the return time, and Return.

New in v2: a card also has the to-do of the employee, its state, and "Show work" if there
is work.

An away lead, Return, and a temporary lead.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-team-away, warm-amber](screenshots/coffee-team-away-warm-amber.png) | ![coffee-team-away, phosphor-green](screenshots/coffee-team-away-phosphor-green.png) | ![coffee-team-away, retro-90s](screenshots/coffee-team-away-retro-90s.png) |

Without employees, Call Break is disabled and the text is "Nobody works here yet.
Click a free desk to hire somebody.".

Coffee table without employees.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-empty, warm-amber](screenshots/coffee-empty-warm-amber.png) | ![coffee-empty, phosphor-green](screenshots/coffee-empty-phosphor-green.png) | ![coffee-empty, retro-90s](screenshots/coffee-empty-retro-90s.png) |

### 6.2 Team Retro

"Start Retro" asks all available employees the same question. When all have
answered, one lead combines the answers. The result is a green card with the role
"Combined takeaways" and a badge for each `.md` file that it names. The user can
then reply to that lead.

During a retro, Start Retro is disabled.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-retro-running, warm-amber](screenshots/coffee-retro-running-warm-amber.png) | ![coffee-retro-running, phosphor-green](screenshots/coffee-retro-running-phosphor-green.png) | ![coffee-retro-running, retro-90s](screenshots/coffee-retro-running-retro-90s.png) |

Combined takeaways with an `AGENTS.md` badge.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-takeaways, warm-amber](screenshots/coffee-takeaways-warm-amber.png) | ![coffee-takeaways, phosphor-green](screenshots/coffee-takeaways-phosphor-green.png) | ![coffee-takeaways, retro-90s](screenshots/coffee-takeaways-retro-90s.png) |

A reply to the lead and the answer.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-retro-reply, warm-amber](screenshots/coffee-retro-reply-warm-amber.png) | ![coffee-retro-reply, phosphor-green](screenshots/coffee-retro-reply-phosphor-green.png) | ![coffee-retro-reply, retro-90s](screenshots/coffee-retro-reply-retro-90s.png) |

### 6.3 All-Hands

The user sends one message to all employees. Each gets a card with its own state
and answer.

Answers of the team.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-all-hands, warm-amber](screenshots/coffee-all-hands-warm-amber.png) | ![coffee-all-hands, phosphor-green](screenshots/coffee-all-hands-phosphor-green.png) | ![coffee-all-hands, retro-90s](screenshots/coffee-all-hands-retro-90s.png) |

"1 of 5 agents did not get the message."

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-all-hands-missed, warm-amber](screenshots/coffee-all-hands-missed-warm-amber.png) | ![coffee-all-hands-missed, phosphor-green](screenshots/coffee-all-hands-missed-phosphor-green.png) | ![coffee-all-hands-missed, retro-90s](screenshots/coffee-all-hands-missed-retro-90s.png) |

Dictation of a message.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![coffee-recording, warm-amber](screenshots/coffee-recording-warm-amber.png) | ![coffee-recording, phosphor-green](screenshots/coffee-recording-phosphor-green.png) | ![coffee-recording, retro-90s](screenshots/coffee-recording-retro-90s.png) |

- Card states: "Gets the message", "Speaking...", "Done", "Failed", "Got a newer
  message", "Not sent", "Did not get it. Answer its question first.", "Away: "
  with the reason, "Does not work here anymore".
- A status line counts the answers: "Tab: a of b answered, n failed".
- The composer has 3 lines, Mic, and Send. Ctrl+R starts and stops Mic.
- Placeholders: "Reply to the takeaways of the retro...", "Reply to X...", and
  "Send a message to everybody in the office...".
- Empty feeds: "Everybody answers here, and the boss combines the takeaways."
  and "Your message and the answers of everybody show here.".
- The Office adds rounds itself: "Temporary lead check-in" when a lead goes away,
  and a handover when the lead returns.

## 7. Building Directory

Source: `office_ui_folder.c`. Case label: "OFFICE BUILDING DIRECTORY". Screen:
134 x 22 cells.

### 7.1 At startup

The standalone Office opens with this screen on black. The title is "Building
Directory". There is no X, and the user must select an office.

Startup screen.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-start, warm-amber](screenshots/directory-start-warm-amber.png) | ![directory-start, phosphor-green](screenshots/directory-start-phosphor-green.png) | ![directory-start, retro-90s](screenshots/directory-start-retro-90s.png) |

First start, without recent offices.

![directory-start-first](screenshots/directory-start-first.png)

### 7.2 From the door

In the room, the same screen is a window with the title "Building Directory -
Switch Office" and X.
A click on the elevator opens it, and so does Ctrl+Space, then S (section 10).

Window from the door.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory, warm-amber](screenshots/directory-warm-amber.png) | ![directory, phosphor-green](screenshots/directory-phosphor-green.png) | ![directory, retro-90s](screenshots/directory-retro-90s.png) |

- **RECENT OFFICES** at the left: cards with a floor number `F<n>`, the folder
  name, and the path. Cards stay in ascending floor number order when you visit
  an office. A floor keeps its number. The list shows the selected card when
  the directory opens or selects a replacement after eviction.
- The keys `1` to `9`, also on the keypad, enter the floor with this number at
  once. A double click on a card does the same.
- An open floor shows at once, and the user can use its room at once. Only a problem with the visit shows a
  window.
- **OPEN ANOTHER FOLDER** at the right: Up, a path field ("/path/to/project"), and
  the subfolders ("No subfolders").
- The heading of the active side has the `heading` color.
- The footer has "Evict..." (danger, only for a selected recent office) and the
  primary button "Enter Office" with RIGHT ARROW.

Folder browser is active. Evict is disabled.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-browse, warm-amber](screenshots/directory-browse-warm-amber.png) | ![directory-browse, phosphor-green](screenshots/directory-browse-phosphor-green.png) | ![directory-browse, retro-90s](screenshots/directory-browse-retro-90s.png) |

Recent list with more offices.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-recent, warm-amber](screenshots/directory-recent-warm-amber.png) | ![directory-recent, phosphor-green](screenshots/directory-recent-phosphor-green.png) | ![directory-recent, retro-90s](screenshots/directory-recent-retro-90s.png) |

30 floors with a scrollbar.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-long, warm-amber](screenshots/directory-long-warm-amber.png) | ![directory-long, phosphor-green](screenshots/directory-long-phosphor-green.png) | ![directory-long, retro-90s](screenshots/directory-long-retro-90s.png) |

Drag of the bar of the recent list.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-scroll, warm-amber](screenshots/directory-scroll-warm-amber.png) | ![directory-scroll, phosphor-green](screenshots/directory-scroll-phosphor-green.png) | ![directory-scroll, retro-90s](screenshots/directory-scroll-retro-90s.png) |

"This folder does not exist."

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-missing, warm-amber](screenshots/directory-missing-warm-amber.png) | ![directory-missing, phosphor-green](screenshots/directory-missing-phosphor-green.png) | ![directory-missing, retro-90s](screenshots/directory-missing-retro-90s.png) |

Small window.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-small, warm-amber](screenshots/directory-small-warm-amber.png) | ![directory-small, phosphor-green](screenshots/directory-small-phosphor-green.png) | ![directory-small, retro-90s](screenshots/directory-small-retro-90s.png) |

### 7.3 Evict

Evict removes the office from the recent list. A red rule and "Evict X?" replace
the footer, with Keep, a gap of 5 columns, and a solid red "Yes, evict".

Evict question.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![directory-evict, warm-amber](screenshots/directory-evict-warm-amber.png) | ![directory-evict, phosphor-green](screenshots/directory-evict-phosphor-green.png) | ![directory-evict, retro-90s](screenshots/directory-evict-retro-90s.png) |

Other texts: "No recent offices yet.", "The path must start at the root folder.",
"Could not read the recent offices.", "Could not save the recent offices.".

Keys: Tab changes the side, Up and Down move, Right enters a folder, Backspace
goes up when no field has the focus, Enter opens the office, Escape is Keep or
closes the window. `1` to `9` enter the floor with this number, but not while the
path field has the focus. A number without a floor does nothing. During the evict
question, Enter and the numbers do nothing.

## 8. Clock settings

Sources: `office_ui_clock.c`, `office_ui_settings.c`. Title: "Office Settings". The window is at most 512 pixels wide at scale 1. X or Escape closes it. A page
that is too high scrolls. The tabs are Office, Accounts, Dictation, and Models.
The images here are 960 x 760, so that the full page shows, unless the text says
something else.

### 8.1 Office

Theme and sound.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-office, warm-amber](screenshots/settings-office-warm-amber.png) | ![settings-office, phosphor-green](screenshots/settings-office-phosphor-green.png) | ![settings-office, retro-90s](screenshots/settings-office-retro-90s.png) |

"Color theme" has one row for each theme: `[x]` or `[ ]`, the name, and 7 color
swatches. A click, or Up and Down, selects a theme at once. "Audio Settings" has
"Sounds" with On and Off. Theme and sound are the same on all floors
and on the start screen.

The same page at 960 x 540.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-office-small, warm-amber](screenshots/settings-office-small-warm-amber.png) | ![settings-office-small, phosphor-green](screenshots/settings-office-small-phosphor-green.png) | ![settings-office-small, retro-90s](screenshots/settings-office-small-retro-90s.png) |

Sounds off.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-sounds-off, warm-amber](screenshots/settings-sounds-off-warm-amber.png) | ![settings-sounds-off, phosphor-green](screenshots/settings-sounds-off-phosphor-green.png) | ![settings-sounds-off, retro-90s](screenshots/settings-sounds-off-retro-90s.png) |

"The saved sound setting is not on or off." Phosphor Green.

![settings-sounds-error](screenshots/settings-sounds-error.png)

A saved theme that does not exist opens this window.

![settings-theme-missing](screenshots/settings-theme-missing.png)

"Another app has browser review."

![settings-browser-issue](screenshots/settings-browser-issue.png)

Other errors: "Could not save the theme.", "Could not read the saved theme.",
"Could not save the sound setting.", "Could not read the saved sound setting.".

### 8.2 Accounts

Accounts with usage bars.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-accounts, warm-amber](screenshots/settings-accounts-warm-amber.png) | ![settings-accounts, phosphor-green](screenshots/settings-accounts-phosphor-green.png) | ![settings-accounts, retro-90s](screenshots/settings-accounts-retro-90s.png) |

One card for each harness: Codex, Claude Code, AGY, Pi, GitHub Copilot. The
status is "Signed in", "Signed out", "Ready", "Checking sign-in...", or "Account
check failed.". Refresh checks again.

A usage row has the period, "N% used", a bar 6 pixels high, and the reset time. The
period is "5-hour limit", "Weekly limit", or "Monthly allowance". Other periods
give "N-day limit", "N-hour limit", "N-min limit", or "N-sec limit", and an unknown
period gives "Usage limit". A mark of 2 x 14 pixels on the bar shows how much of
the period is over. A fill past the mark means that the use is faster than the
time.

Signed out: "Limits unavailable."

![settings-accounts-failed](screenshots/settings-accounts-failed.png)

Other texts: "Checking usage limits..." and "No usage limits reported.".

### 8.3 Dictation

Recorder, microphone, and speech service.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-dictation, warm-amber](screenshots/settings-dictation-warm-amber.png) | ![settings-dictation, phosphor-green](screenshots/settings-dictation-phosphor-green.png) | ![settings-dictation, retro-90s](screenshots/settings-dictation-retro-90s.png) |

Status cards for Recorder ("PipeWire available") and Microphone ("Input
detected"), then the fields "Endpoint URL", Model, and "API key variable"
(placeholder "Optional"), then Save ("Saved."). The key field has the name of an
environment variable, not the key.

"Microphone not detected. Check the default audio input."

![settings-dictation-no-microphone](screenshots/settings-dictation-no-microphone.png)

### 8.4 Models

Models of a harness.

| Warm Amber CRT | Phosphor Green CRT | 90s Cozy Pixel OS |
| --- | --- | --- |
| ![settings-models, warm-amber](screenshots/settings-models-warm-amber.png) | ![settings-models, phosphor-green](screenshots/settings-models-phosphor-green.png) | ![settings-models, retro-90s](screenshots/settings-models-retro-90s.png) |

A harness selector, the list of models with Remove, the fields "Display name"
("Optional") and "Model ID" ("Model ID from harness"), and "Add model". Texts:
"Model added.", "Model removed.", "No models for this harness.".

## 9. Shared UI primitives

Sources: `office_ui.c`, `office_ui_window.c`, `chat_editor.c`, `office_theme.c`.

### 9.1 Scale and text

- `scale` is the whole room scale. It is 1 at 960 x 512 and 2 from 1920 x 1024.
- The font is Iosevka Term (`assets/Iosevka-Term.ttf`). Its size is
  `min(16 + 4 * (scale - 1), 28)` pixels. The line height is the size plus 5. The
  cell width is the width of `M`.
- The border is `2 * scale`. Window margin and padding are 8 pixels each. The gap
  between controls is 6 pixels.
- Long text on one line ends with `...`. Other text wraps at spaces.

Window of 1920 x 1080, scale 2: the art is 2x.

![large-room](screenshots/large-room.png)

The same window: text is 20 pixels, borders are 4 pixels. The computer is still 116 x 27 cells and does not fill the window.

![large-computer](screenshots/large-computer.png)

### 9.2 Window frame

Source: `ui/frame.rs`. The room behind a window keeps its colors. With `b` as the border:

- The title bar is one line plus `3 * b`, in `casing`. It has the title at the left and X at the right. The
  outside line is `border_active`. A window without the keyboard has `casing_dark` and `casing_shadow`.
- The shadow is `2 * b` to the right and down, black at 35%.
- Scan lines cover the screen: each `3 * scale` pixels, `scale` pixels high, in
  `scanline`. There is no curve and no shader.
- The dialogs, the bug report and the Building Directory have the case of version 1: a rim of
  `6 * b` and a chin with the label, 3 vents and a lamp. The room behind it gets black at 60%.

### 9.3 Boxes, buttons, and lists

Boxes have no corner pixels. A field is a sunken box: `input` fill, `border`, and
`border_active` with the focus.

| Button kind | Normal colors | Pointer over it | Use |
| --- | --- | --- | --- |
| Plain | `button`, `button_border`, `text` | Fill 12% lighter | Most buttons |
| Primary | `primary`, `primary_border`, `primary_text` | Fill 12% lighter | Hire, Save, Send, "New to-do", Open |
| Danger | `danger`, `danger_border`, `danger_text` | `danger_solid` fill, `primary_text` | "Delete...", "Yes, delete", Detach, "Fire...", "Evict...", Stop and Delete at the rack, Rec at the coffee table |
| Solid danger | `danger_solid`, `danger_border`, `primary_text` | Fill 12% lighter | "Yes, fire", "Yes, evict", Stop and Rec at the computer |
| Disabled | Plain colors, text in `button_border` | No change | All kinds |

A button is its text plus 2 cells wide, and one line plus 2 borders high. Its
lower edge is 35% darker, as on a key. A disabled button of any kind has the
plain fill. A selected choice or tab uses `accent`,
`accent_border`, and `accent_text`. The selected list row uses `accent`, and the
row under the pointer uses `panel`.

Note: "Yes, delete" at the whiteboard is Danger, but the other two "Yes" buttons
are Solid danger. This document records the difference. It does not say that it
is intended.

### 9.4 Scrollbars

- A bar is 3 pixels wide. The area that takes the pointer is wider than the bar.
- A drag continues when the pointer leaves the bar or the window.
- A click on the track moves the view to that position.
- The wheel moves a list 1 row, a text 3 lines, and the history 3 rows.
- The bar shows only if the content does not fit.

### 9.5 Text fields

- Prompt fields grow to 5 rows and then scroll.
- Enter sends. Shift+Enter adds a line. In a multiline form field, Enter also
  adds a line.
- Editing keys are in [section 10](#10-keyboard-and-mouse-summary).
- A drag selects text and scrolls at the edges. A file dropped on a prompt adds
  its path.
- The caret is 2 pixels wide and blinks with a period of 1 second.
- Texts: "Text field is full." and "Could not allocate text field memory.".

### 9.6 Notices and times

A window has one notice line at its bottom, in `heading`. Short times are `HH:MM`
today or `Dec 24`. Message times are `HH:MM` today or `Dec 24, 16:05`. Full times
are always `Dec 24, 16:05`.

### 9.7 Theme color keys

Themes are JSON files in `assets/office/themes/`. The full value table and the
load rules are in [room-sim-assets.md](room-sim-assets.md).

| Keys | Use |
| --- | --- |
| `casing*`, `bezel*`, `led`, `scanline` | CRT case |
| `screen`, `panel`, `input`, `border`, `border_active` | Surfaces and edges |
| `text`, `muted`, `heading` | Text |
| `accent*` | Selection, active tab, user message |
| `button*`, `primary*`, `danger*` | Buttons |
| `term*` | Terminal in an open tool card |
| `tool*` | Tool card row |
| `ok*`, `run*`, `err*` | State badges |
| `diff_*` | Diff lines |
| `memo_in*`, `memo_out*` | Received and sent memos |

The paper of toasts and bubbles, the hover outlines, the reporting lines, and the
room art do not use theme colors.

### 9.8 Module host status bar

This bar is a part of the C module host, not of the Office. The Rust version does
not need it.

Loader status bar.

![host-status-bar](screenshots/host-status-bar.png)

### 9.9 References

New in v2, so it has no reference picture. Source: `ui/refs.rs`, and `ui/tooltip.rs` for the
card. The command of section 12 draws them in the 3 themes as `target/captures/v2/v2-refs-*.png`.

A number in the text of a mail, a ticket or a chat that names an entry is a chip: a thin box
with the kind and the number, for example `Todo #33`. It uses one column more than its text.

| Text | Entry |
| --- | --- |
| `#33`, `to-do #33`, `todo #33`, `task #33` | To-do |
| `ticket #2` | Ticket |
| `mail #24`, `email #24` | Mail |
| `file #89`, `printer file #89`, `printer #89` | File in the Printer |
| `job #3` | Background job of the agent that wrote the text, or whose chat it is |

- Case and the plural make no difference. In `files #1, #2 and #3` and `file #5-#9`, each
  number that is written is a chip for a file.
- The text stays as it is if the entry does not exist, and in headings, code, links, colors
  such as `#ffdd33`, and after words with other numbers, for example "message", "comment",
  "agent" or "PR". The user has no jobs, so `job #3` in a text of the user in a mail or a
  ticket is no chip.
- The border and the text have the color of the state now: `ok_*` for a completed to-do and a
  job without an error, `run_*` for work in progress and an active job, `err_*` for a blocked
  to-do and a failed job. All others have the colors of a button. The bubble has the
  same chips on its paper in all themes.
- The pointer on a chip shows a card, above all windows. The first line has the kind, the
  number and the title, on at most four lines. A click opens the window of the entry. See [14. Way back](#14-way-back).

| Entry | Second line of the card |
| --- | --- |
| To-do | State, priority, agent. Then the tags in small boxes |
| Ticket | State, source |
| Mail | Author and time of the last message, "Unread", "Archived" |
| File | Size, owner |
| Job | State, duration, agent |

### 9.10 Text to select

The user can select a part of a text that nobody can edit, and copy it. Source: `ui/selection.rs`.
These texts are: messages, memos and open tool calls in the computer and the bubble, messages at the
coffee table, the text and the reason of a ticket, the description of a to-do, mails, text files in the Printer, the preview of a
reply or a ticket, and the details of a call in the Machine Inspector.

- The look is the same as in a text field. There is no button, menu or message for it.
- The office has one selection. It stays in one message. A selection in a text field and a selection
  in such a text are never there at the same time.
- The copy has the line ends of the text, and none where a long line only continues in the next row.
  It has the marks and the spaces of a list, and the name of a chip. It has no lines, bars or
  backgrounds.
- While the pointer is above or below the visible part, a drag scrolls the text.
- A chip, a file, an image and the terminal of a tool act when the button goes up. After a drag of
  4 pixels or more they do nothing, because the drag selects the text.
- The selection ends when another ticket, mail, file, window or floor opens, when the user types in
  a text field, and when the text changes at this place.

## 10. Keyboard and mouse summary

| Context | Input | Result |
| --- | --- | --- |
| Room | `1` to `8` | Open the computer of the desk, or bring its window to the front |
| Any window | Escape | Close an open menu or list, or answer an open question with Keep. Else stop the recording of this window. Else go back one window. The first window closes |
| Any window | X | Close this window |
| Any window | Click | Bring it to the front and give it the keyboard |
| Any window | Drag of the title | Move it |
| Any window | Alt+Left, Alt+Right | The window before, the next window, in the order of opening |
| Room | Click | The room gets the keyboard. The windows stay |
| Floor | F10 | Open the bug report (section 17) over the room or over any window |
| Floor | Ctrl+Space, then S | Open the Building Directory over the room or over any window. Ctrl can be up or down for the S. The windows behind it stay. The shortcut ends after 2 seconds, with Escape, or with another key, which does its usual work |
| Any window | Back button of the mouse | Go back one window. The first window stays |
| Startup directory | Escape | Keep, if an evict question shows. The screen does not close |
| Composer | Enter / Shift+Enter | Send / new line |
| Each box with Mic | Ctrl+R | Start or stop dictation. If another window records, show where |
| Computer history | PageUp, PageDown, wheel | Scroll |
| Work page | Up, Down | Select a changed file |
| Work page | PageUp, PageDown, wheel | Scroll the file |
| Work page | Escape | Close the question, or a box without text that does not record. Else stop the recording. Else go back one window |
| Question | Up, Down, Space, Enter, Tab, Shift+Tab | Move, select, continue, change the focus |
| Lists | Up, Down, wheel | Move the selection, scroll |
| Forms | Tab | Next field |
| Whiteboard | Enter in the title | Save or add |
| Whiteboard | Space, comma, Enter in the tags | Add the tag |
| List of tags | Up, Down, Enter, Tab, Escape | Move, take the tag, close the list only |
| Whiteboard | Backspace in the empty field of the tags | Remove the last tag |
| Ticket form, to-do form, reply | `@` after a space or at the start of a line | List of files |
| List of files | Up, Down, Enter, Tab, Escape | Move, insert, close the list only |
| Ticket form, to-do form, reply | Ctrl+V with an image, or a drop of files | Attach the files and insert them |
| Directory | Tab, Right, Backspace, Enter | Change side, enter a folder, go up, open |
| Directory | `1` to `9` | Enter the floor with this number |
| Directory | Double click on a recent office | Enter this floor |
| Text to select | Drag | Select a part |
| Text to select | Double click, triple click | Select the word, the line. A drag then selects more words or lines |
| Text to select | Ctrl+C | Copy the selected part |
| Text to select | Escape, click | Clear the selection. The next Escape is for the window |
| Text field | Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V | Select all, copy, cut, paste |
| Text field | Left, Right, with Ctrl | Move by character, by word |
| Text field | Home, End, with Ctrl | Start or end of the line, of the text |
| Text field | Backspace, Delete, with Ctrl | Delete a character, a word |
| Text field | Shift with a movement key | Select |

Keys must keep their order, also in a slow frame: text that is typed before Enter
goes into the message, and text after it goes into the next one.

## 11. Known gaps

These states have a description from the source, but no screenshot:

- a job duration of one hour or more;
- the "Redirecting" and "Cancelling" states, which are very short;
- the automatic check-in and handover rounds at the coffee table.

Not captured at all: a real GPU, a real monitor with a fractional scale, and
Windows. Animation, sound, and fades cannot show in a still image. Their numbers
are in [room-sim-assets.md](room-sim-assets.md).

## 12. Tickets

New in v2, so it has no reference picture. Source: `ui/tickets.rs`, `ui/composer.rs`,
`ui/document.rs`, `ui/picker.rs`, `ui/menu.rs`. Window title: "Tickets", or "Ticket #N". Screen, theme
colors and closing are the same as for the Whiteboard. This command draws all states
in the 3 themes as `target/captures/v2/v2-tickets-*.png`:

```fish
nix develop .#ci --command tools/capture.sh
```

The window has only titles, field labels, buttons, the ticket, and texts for an error
or a missing thing. Do not add counts, summaries, hints or explanations.

### 12.1 Room

The tooltip has "Tickets" and who gets them. A new ticket comes out of the machine. See [room-sim-assets.md](room-sim-assets.md#ticket-machine).

### 12.2 List

The toolbar has "New ticket" (primary), "Hide done" or "Show done", and the selector
"Goes to": "Team lead (name)", each agent, "Nobody". The list at the left has 47% of
the width and ends on the line of the buttons at the right. The newest ticket is at
the top. A row has the mark, `#id title`, the source and the time. The source is "You",
"Browser", "Game" or the name that a tool gave, for example "CI". A long name
gets at most 12 columns, and at most a fifth of the row.

| Mark | Status | Color key |
| --- | --- | --- |
| `[*]` | New | `heading` |
| `[~]` | Planning | `heading` |
| `[>]` | Planned | `heading` |
| `[x]` | Done | `heading` |
| `[-]` | Declined | `heading` |
| `[?]` | Needs you | `memo_in_border` |

The titles of ended tickets are `muted`.

Empty list: "No tickets." If all are hidden: "All tickets are done."

### 12.3 Ticket

The right side has the title, the tabs, the content and the buttons. "Delete..." is
always there, with the question "Delete #N?", Keep and "Yes, delete".

The tabs are New > Planning > Planned > Done. A tab that the ticket reached opens its
view. The others are disabled. A finished tab has the mark `x`. If the agent refused
the ticket or gave no result, the last tab is Declined or "Needs you".

| Tab | Content | Button |
| --- | --- | --- |
| New | The facts of the source, see below. The text with its images. The attachments | Edit, only while the ticket is new |
| Planning | Taken, "Working" or "Worked" for a time, and the steps with their times | "Open chat with <name>" |
| Planned | When, a progress bar, and the to-dos as a tree with marks and agents | "Show on whiteboard" |
| Done | The report mail with its files. Without a mail: when, and the same to-dos | "Show on whiteboard", Reply |
| "Needs you" | The mail with the question, with all messages. Without a mail: who, when, and the reason | Reply. Without a mail: "Try again" |
| Declined | The mail with the reason. Without a mail: who, when, and the reason | "Try again", Reply |

- The mail is the same as in the mail window, and it is then read. Reply opens the mail
  window with the reply. See [13. Mail](#13-mail).
- The facts of the source on New are From (the source and the time), and then the rows that the
  sender gave, in its order:
  - Browser: Page with the title and the address, and Element.
  - Game: Game, and Scene if the report has one.
  - Another tool: URL if there is one, and its own rows, for example Branch and Commit.
  The names use at most half of the width. A long name or value is cut.
- An image of the text shows in its place. Another file is a small button. A click on
  one of them opens the Printer at that file. A link to a file that is not there shows "Missing attachment: <name>".
- A line of the text is also a line of the view.
- The numbers of entries in the text, the reason and the report are chips. See
  [9.9 References](#99-references).
- Steps that the transcript lost: "The transcript does not have these steps any more."
- In a low window, the facts scroll with the text. They also do this if they need more than half
  of the height.
- A to-do of a ticket has "Show ticket" on the Whiteboard. A form there keeps its
  changes.

### 12.4 Editor

"New ticket" and Edit show the same form: Title, Description with Mic (section 16), "Write" and
"Preview", the attachments with `x`, "Attach...", Cancel, and "Create ticket" or Save.
The button needs a title. While the engine copies the files, the form is disabled. An
error shows at the bottom of the window, and the form stays. The draft stays in memory
if the window closes.

| Action | Result |
| --- | --- |
| Type `@`, but not inside of a word | A list of the attachments and "+ Attach another file...". More letters filter it |
| Click an attachment | Insert it at the cursor |
| Drop files on the window | Attach and insert them. Without an open form, it opens a new one |
| Paste an image | Attach it as `image.png` and insert it |
| "Attach..." | Attach a file. The text stays the same |
| `x` of an attachment | Remove it. If the text has it: "The text still uses <name>." |

An image gets `![name](attachment:name)`, and another file gets
`[name](attachment:name)`. The file picker has "Up", Printer, a path field and
the entries of the folder.

- If the text after the last `/` is a part of a name, the picker shows the entries that
  fit. Large and small letters are the same. It reads the folder only once. Hidden
  entries show if that text starts with a dot.
- Enter takes the entry with this name, or the only one that fits.
- Printer shows the files of the printer. The ticket then refers to that file, and
  there is no second copy.

## 13. Mail

New in v2, so it has no reference picture. Source: `ui/mails.rs`, `ui/chain.rs`,
`ui/composer.rs`. Window title: "Mail". Screen, theme colors and closing are the same as
for the Tickets. The command of section 12 draws all states in the 3 themes as
`target/captures/v2/v2-mail-*.png`.

The window has no counts, hints, chips or explanations.

### 13.1 Room

The tooltip has only "Mail". An employee brings each letter, and the flag and the number
show unread mail. See [room-sim-assets.md](room-sim-assets.md#mailbox).

### 13.2 List

The toolbar has "New mail" (primary), "Show archived" or "Hide archived", and a box with the
type of the mails.
The list at the left has 47% of the width. The mail with the newest message is at the top. A row has the face of the
agent and two lines:

- `#id subject` with the number of the ticket, and the time of the last message.
- The name of the agent and the first line of the last message, with "You:" if the user
  wrote it, or the name of the tool, for example "CI:". An unread mail has the mark `[*]` in the `heading` color.

The texts of read mails are `muted`. The window opens with the newest mail, and a mail
that shows is read.

The box shows "All", or the names of the chosen types, for example "Work, Questions". A
click opens a list for several choices, as the tags of the Whiteboard: "All", "Work",
"Reports", "Questions" and "Updates". "All" removes the choices. The list stays open for more
clicks, and Escape or a click outside closes it. Each mail has the first type that fits:

| Type | Mails |
| --- | --- |
| Reports | The report about a ticket or a to-do |
| Work | About a to-do with work, so with "Show work" |
| Questions | An agent asked for an answer, also if the user answered it |
| Updates | All other mails |

If the filter hides the open mail, the mail stays open at the right. No other mail opens,
because it would then be read.

Empty list: "No mail." If all are archived: "All mail is archived." If the filter hides
all: "No matching mail."

### 13.3 Chain

The right side has the title, the messages and the buttons "Delete..." (danger), Archive or
Unarchive, and Reply (primary). A click on the number in the title opens the ticket.

The latest message is at the top. A message has the face, the name, "to <name>", the time
("Today, 11:52"), the text as a document, and its files. The user has a box with "You", and a tool
has a box with the start of its name. An agent answers "to <name>" of the one that wrote before it. A
click on a file opens the Printer at that file. All messages scroll together. The numbers of
entries in the text are chips. See [9.9 References](#99-references).

"Delete..." has the question "Delete this mail?" in the row of the buttons, with Keep and
"Yes, delete". Escape is Keep, and another selection also closes the question. The next mail
of the list is then selected. While a reply is open, there is no "Delete...".

### 13.4 Reply

Reply opens a big field above the messages, and the user scrolls down to read them. It is
the editor of section 12.4 without a title: "Reply to <name>", Mic, Write, Preview, the text,
the files, "Attach...", Cancel and Send (primary).

- `@`, a drop of files and a paste of an image work as in the ticket form. A drop without
  an open reply opens it.
- The wheel moves the text while the pointer is over a text that is too long for the field.
  Else it moves the chain.
- While Office copies the files, the reply is disabled. An error shows at the bottom of the
  window, and the reply stays.
- The draft of each mail stays in memory if the window closes.
- If Reply of a ticket opened the window, Send and Cancel go back to the ticket. After an
  error, the reply stays open.

If the user or a tool started the mail and its agent is gone, "<name> left the office." is below the
title. Reply and Send are then disabled, and dropped files give the same text as an error. The
messages stay, and Archive and "Delete..." work.

### 13.5 New mail

"New mail" opens a form at the right, in place of the mail. No row of the list is selected. It
is the editor of section 12.4 with other fields:

| Field | Rules |
| --- | --- |
| To | A list with all agents by desk, for one choice. A new form has the team lead |
| Subject | One line, needed. It has the focus when the form opens. Tab goes to Message and back |
| Message | Mic, Write, Preview, `@`, "Attach...", files and images as in a ticket. A text or a file is needed |

The labels To and Subject are always at the left of their fields. At the bottom are Cancel and
Send (primary). Send is disabled until all needed fields have content.

- A click on a mail, another window and the end of the window keep the form. "New mail" opens
  it again. Only Cancel and Send remove it. Cancel shows the mail from before.
- While Office copies the files, the form is disabled. An error shows at the bottom of the
  window, and the form stays.
- After Send, the new mail is open and at the top of the list. It has the type Updates. If the
  filter hides this type, the filter goes back to "All". If the user reads another mail at
  that moment, nothing changes for them.
- If the chosen agent leaves, "left the office." is beside To, and Send is disabled until the
  user chooses another agent.

## 14. Way back

New in v2, so it has no reference picture. Source: `ui/prop.rs`, and `ui/computer.rs` for
the computer. The command of section 12 draws the buttons in the 3 themes as
`target/captures/v2/v2-back-*.png`.

A window that opened from another window has a button at its top left with the name of the
place before. It has no other text. A window that opened from the room has no button and no
empty space for it.

| Place before | Button |
| --- | --- |
| Tickets with a ticket | `< Ticket #11` |
| Tickets with a new ticket, or the ticket is gone | `< Tickets` |
| Mail | `< Mail` |
| Printer | `< Printer` |
| Whiteboard | `< Whiteboard` |
| Coffee table | `< Coffee Table` |
| Work page of a computer | `< Work` |
| Chat of a computer, or a bubble in the room | `< Chat` |

The button, Escape and the back button of the mouse do the same. Escape first closes a menu
or a list, or answers a question. In the first window, Escape closes it, and the back button
of the mouse does nothing. X closes the window from each depth.

A link opens in the same window. If another window shows this kind of place, or this employee, that window
comes to the front and shows the entry. A link of a bubble, or of a window that records, opens its own
window, because the first one must stay.

- The way back restores the place: the entry, the tab, the scroll positions, "Show archived",
  the types of the mails, "Hide done" and "Hide completed". An open reply has its text, its cursor and its files.
- The places are a stack. A link to the entry directly before in the stack is the same as the
  button, so Mail > Printer > Mail does not grow. Another entry is a new place, also in the
  same window. Reply of a ticket is always a new place, because its end goes back.
- An entry that is gone gives no error. The window then opens as without a selection.
- Unsaved changes at the Whiteboard never get lost. If the way back finds newer changes of
  another to-do, it shows them with "Save or cancel your changes first.". "Show on
  whiteboard" for another to-do also goes back to the changes with this message.
- "Open chat with <name>" opens the computer in front of the Tickets window. If the agent is
  gone, the ticket shows again.
- The computer has links to the to-do on its Work page, and from the chips in its chat. The way
  back to the chat restores the scroll position.
- A chip of a job opens the Server Rack at that job.
- A window from the room, or another floor, starts with an empty stack.

## 15. Work

New in v2, so it has no reference picture. Source: `ui/work.rs`. It is the page "Work" of the
desk computer, between Activity and Settings. The rules of the work are in
[v2-architecture.md](v2-architecture.md#37-work). The command of section 12 draws all states
in the 3 themes as `target/captures/v2/v2-work-*.png`.

The page never says "worktree", "merge", "commit" or "rebase", and has no hints or
explanations.

- **Top row:** `#id title` as a link to the Whiteboard, the branch in `muted`, and at the
  right the changed lines as `+110 -9`.
- **To-dos:** the to-dos of this agent that are not completed or cancelled, with the state at
  the right: "In progress", "Ready for review", or the state of the to-do. "Show work" also
  opens an approved to-do, which is not in this list.
- **Changed files:** first the changes that are still open, under the time of the last one.
  Then each finished part under its title, the newest first. A row has a letter (`M`, `A`,
  `D`, `R`), the name, the folder in `muted`, and the changed lines.
- **Right side:** a terminal in each theme (the `term` and `diff` colors), with the name of
  the file and "Changes" or "File". Long lines wrap. Only the visible lines are drawn. Other
  texts: "Binary file", "No changes.", or an error.
- A to-do without work shows the open changes of the project folder, without buttons.

The page opens with the to-do that is ready for review, else with the one in progress. It
reads the changes again 2 seconds after the last answer, on another thread.

**Review.** Only if the work is ready for review:

- A click on a line opens a box below it, with Mic (section 16), Cancel and "Add comment". A comment is on the
  disk at once. The user has Edit and Delete until it is sent.
- A comment has the name, the time and the text. The answers are below it. If its line is
  gone, the comment is at the top of the file with the old line in `muted`.
- "Send back..." opens a big field with Cancel, Mic and "Send back". The text can be empty if
  there are new comments.
- Approve (primary). With new comments, the question is "Approve without the new comments?".

Approved work has the stamp "APPROVED" and no buttons. If the approval comes while the page is
open, the stamp falls on it in 0.32 seconds. Work that was approved before shows the stamp at
rest. A text that is not saved stays in memory if the window closes.

A mail about a to-do with work has the button "Show work".

## 16. Mic

These boxes have a Mic button: the message to an employee, a free answer, the coffee table, the
ticket form, a new mail, the reply to a mail, the description of a to-do, a comment on a line, "Send back...", and
the instructions of an employee, and the bug report. Fields with one line, tags and filters have none.

- A click records, and the button is a red Rec. The spoken text goes to the end of the box. The next
  click stops. The button is then "..." until the last text is there. Ctrl+R does the same in the window
  with the box.
- There is one recording. It stays with its box while the user clicks, moves, scrolls or writes in other
  windows. While it goes on, the red sign "REC: <window>" with the time is at the top of the office, and the
  title of the window has "REC". A click on the sign shows the window, and its square stops the recording.
- Mic or Ctrl+R in another window does not start or stop anything. It shows "Recording in <window>" with
  Show and Stop.
- A link or a way back does not change the page of a window that records, or that waits for its last text. The
  window comes to the front, with the same question while it records. A link to the page that it shows does not ask.
- Escape in the window that records stops the recording and keeps the window. If a page is behind the box,
  the next Escape goes back only after the last text. X stops the recording and closes the
  window. The last text still goes into the draft.
- The buttons Send, "Create ticket", Add, Save, "Add comment", "Send back" and Hire also work while it
  records. They stop the recording, wait for the last text, and then submit the box. After an error, or
  if nobody spoke, the box stays open. The coffee table and the message to an employee do this only
  for Enter.
- "Create ticket" and Add still need a title, and the Send of a new mail needs a subject.
- An error shows at the place for the errors of the window.
- If the box goes away in its own window, also by a change of the tab, the recording stops and its last text is lost.
  The text that is in the box follows the rules of the box. While a comment records, a click on
  another line does nothing.

## 17. Bug report

New in v2. Source: `ui/feedback.rs`. Case label: "BUG REPORT". F10 opens it over the room and over all
windows of a floor. It does not open over the Building Directory, or while a floor opens. The pictures are
`target/captures/v2/v2-report-*.png`.

- At the left is the screenshot: the window as it was before F10. At the right is Description with Mic
  (section 16). Below them are Cancel, Floor and Send.
- Floor is the floor that gets the ticket. Its list has all open floors, with the name of their folder. Folders
  with the same name show also the folder around them, or the complete path. The choice is for all next
  reports, from each floor, also after a restart. Without a choice, or while the chosen floor is not open,
  the report starts with the floor where the user is. This does not change the choice.
- Send makes a ticket of the floor in Floor. Its title is the first line of the text. Its text is the
  complete text and the picture, which is the attachment `screenshot.png`. Then the report closes, and the
  ticket comes out of the Tickets machine of its floor. If this floor closed since then, an error shows, and
  no floor gets the ticket.
- Send needs a text, and it waits for the screenshot. While the engine saves, the report is disabled.
- An error shows above the buttons. The text and the screenshot stay. If there is no screenshot because
  of an error, the text can go alone.
- If the user goes to another floor, the report stays open on its floor.
- Cancel and Escape drop the report. The windows behind it are as before, but a recording in one of
  them ends when the report opens. A click outside does nothing.

## 18. Utilization

New in v2. Source: `ui/utilization.rs`. Window title: "Utilization". A click on the TV
in the lounge opens it. The pictures are
`target/captures/v2/v2-use*.png`.

- **Left side:** CPU, RAM, GPU and VRAM with a value and a bar. The green part of a bar is this project,
  and the other part is the rest of the computer. If the computer does not tell the part of the
  project, the blocks are hollow. Without a GPU, the two rows have an empty bar and "Unavailable".
- **Disk:** the size of the project with a bar and a row for each part: "Build output", "Work copies",
  "Project files", "Printer files" and "Office state". The scan starts when the window opens. "Scan
  disk" starts it again, and is disabled while a scan runs. A `>` before the size means that the scan
  could not read everything.
- **Processes:** the agents, jobs and commands with CPU, RAM and GPU, the busiest first. An agent and a
  command have their names, and a job of an agent has its description. A `-` is a value that the
  computer does not tell. A `>` before the RAM means that the system did not show all processes.
- With less than 92 columns, the columns of the table are closer. The left side scrolls if it is too high.

## 19. Git

New in v2. Sources: `ui/git.rs` and `ui/graph.rs`. Window title: "Git". A click on the Git station
opens it. This is the only window with the words of Git. The pictures are `target/captures/v2/v2-git*.png`. Only the user can use Sync and Push.

**Commits.** The window reads the commits again 2 seconds after the last answer. It starts with 200
commits, and the end of the list reads 200 more.

- A row has the graph, the names of branches and tags, the title, the author, the short ID and the
  time. Commits that are not on the remote have a brighter row, a mark at the left and a hollow node.
- Below the list is the selected commit: title, Commit, Author, Date, and the changed files with `+41 -6`
  or "binary". It has no text of the changes. In a low window, a click opens the commit alone, with
  `< Commits`.
- With less than 92 columns, the author and the ID are only in the details, and the files are below the
  facts of the commit.
- A click on an ID copies the complete one, in the list and in the details. A click on the title in the details
  copies the title.
- Sync gets the commits of the remote. Push asks first: "Push master to origin/master?" with the commit
  and the complete address. A long address has more rows. Push is disabled if there is nothing to push.
  Both buttons are disabled without an upstream branch.
- An error is at the bottom. Without an upstream branch it is "master has no upstream branch",
  without a branch "HEAD is not on a branch", and for an upstream branch that is not known yet
  "origin/master is not on this computer".
- If the project has no repository, the window shows only X and "The project folder is not in a Git
  repository.".

**GitHub.** The window asks GitHub when the tab opens the first time, and after Refresh.

- "Pull requests" with the state of the checks, the title, the author and the branch. CI with the state,
  the name, the branch and the duration. Releases with the tag, the title and the date.
- A click on a row opens its page in the browser. Only `https` addresses open.
- A row without an address is not a link.
- If it does not work: "GitHub is not connected" with the reason. If only a refresh fails, the old lists
  stay and the error is at the bottom.

## 20. Several windows

New in v2. Sources: `windows.rs` and `ui/frame.rs`. The pictures are
`target/captures/v2/v2-windows*.png`.

- The chats, the computers, the windows of the props and machines, and Office Settings can be open at the
  same time. Each floor keeps its own windows while the user is on another floor.
- An employee has one window, and each prop or machine has one. A second click on it in the room brings its
  window to the front.
- One window has the keyboard, and its edge has the active color. A move of the pointer onto a window gives
  it the keyboard, and the windows keep their order. A click also brings the window to the front.
- Escape closes the window with the keyboard, also if it is behind another one. The front window gets the
  keyboard then.
- Without a move of the pointer, a new window and the window of Alt+Left or Alt+Right keep the keyboard. A
  drag and an open question about a recording keep it too.
- The keyboard stays with its window while the pointer is on the room. A click on the room takes it away,
  and no window closes.
- A window is 57% of the width and 65% of the height of the office, the Whiteboard 64% x 65%, up to its
  largest screen.
- Each new window opens in the middle of the office and in front, also if it covers other windows. A window
  that is already open keeps its place.
- The title moves the window. At least 10 columns of the window and its complete title bar stay in the
  office.
- After Alt+Left or Alt+Right, a list of the windows shows for 1 second.
- The Building Directory and the bug report are over all windows. Both end a recording, and its last text
  still arrives while its floor is open.

**Small office.** With less than 130 columns or 19 rows, for example 640 x 360, one window covers the room.
The others are hidden and stay open.

- The top row has the tabs Room and one for each window, in the order of opening. The tab of a recording has
  a lamp.
- X at the right closes the open window only. The window before it shows then.
- A hidden window still gets the text of its recording.
