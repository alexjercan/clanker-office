# Decisions of the user

These rules come from the user. They are stronger than the rest of the documents. If a document or
a task says something else, stop and ask the user. Do not choose one yourself.

## Rule 1: no backward compatibility

- The app reads only its current formats. No import, no conversion, no fallback for an older file, no
  settings from another app. Another version in a file is a clear error.
- If a saved format changes, change it directly. Tell the user which files are affected before the
  commit. If real data matters, write a script that the user runs by hand, outside the app.

## User interface

- No text that explains, counts or sums up. The user removed "2 new, 2 in work", "2 unread" and "It
  stays as it was". Only titles, labels, buttons, content, metadata and errors.
- No labels such as "Question" or "Report" on a mail.
- The mail has "Show archived" and a filter for the type: Work, Reports, Questions, Updates. No filters
  in the printer for now.
- Each window has one job: mails in Mail, files in the Printer, work at the computer of the agent. A
  jump to another window shows a button with the name of the place to go back, as on iOS.
- Escape goes back one step. `X` and a click outside close everything.
- Reference chips in mail, chat, and tickets show a hover preview card. No other floating previews for now.
- Never wrap reference mentions (to-dos, mails, tickets, printer files, or jobs — e.g. to-do #112,
  Mail #73, ticket #14, file #350, job #23) in backticks. Inline code spans prevent them from
  rendering as clickable reference chips.
- The feeling is an office and a game, not a tool for Git. Say "Work", "Ready for review", "Approve",
  "Send back...". Never "worktree", "merge", "commit" or "rebase" in the rest of the app. The branch
  name can be there, small. Exception: the dedicated **Git station** window (user-approved in v2.1)
  uses `Commits`, `Sync`, `Push`, hashes, branches, and GitHub `Pull requests` / `CI` / `Releases`.
  In the Server Rack, the existing `Background jobs: N active, M finished` header stays as-is.
- For a genuinely new window or unfamiliar look, first show the user a mock (HTML and pictures) and
  build it after approval. For small dialogs built from existing controls, the team lead may skip
  the mock and go straight to implementation with 3-theme captures.
- After each step, show pictures of the real app.

## Tickets, mail, printer

- The Tickets machine is only for tickets. All tickets have the same form: a title and a Markdown text
  with files. Tickets from the browser look the same.
- An agent chooses how to ask. A question in the chat stops it. A question by mail does not: the
  agent does other work until the answer comes.
- One report by mail for each finished ticket and each bigger task, not for single to-dos.
- Keep all mail for a topic (a ticket or a bigger task: questions, mocks, subtask reviews, approval
  requests, merge confirmation, and the final report) in one single mail chain using `mail_reply`.
  Do not open separate mail threads for the same topic.
- "Needs you", "Done" and "Declined" show the mail that belongs to the ticket.
- The printer keeps all files of the app. The user attaches a file where they need it, and it goes to the
  printer by itself. A file that nothing uses goes away after 24 hours.

## Work

- The work belongs to the to-do, and the user sees it at the desk of its agent. There is no own
  machine and no tab in the Whiteboard for work review. (The room's dedicated **Git station** is only
  for repository history, GitHub overview, and user-initiated `Sync` / `Push`.)
- The user and the team lead approve. For simple, self-contained tasks (bug fixes, small UI polish,
  tests, refactors, additive changes that do not break the running app or saved formats), the team
  lead may approve and merge directly after review without waiting for the user (posting an optional
  update in the topic's mail chain with `needs_answer: false`). Always ask the user for approval
  first on big architecture changes, saved-format/breaking changes, new windows/looks, or anything
  that breaks the currently running version. Engineers never bring work into the project themselves.
- Team lead autonomy and throughput: make routine operational decisions directly without waiting for
  the user (task ordering, starting independent work in parallel in separate work copies while
  earlier work is in review, skipping mocks for simple standard-control UI, and balancing both
  implementation and review work across any idle teammate — specialties are only a rough guide,
  everyone on the team can implement or review anything, while keeping at most one `tools/check.sh`
  running at a time).
- The tool `sprout` is not used.

## Automation

- MCP tools serve core agent workflows: to-dos, printer files, mail, tickets, agent messages,
  work copies, and ad-hoc background jobs.
- The authenticated local TCP bridge is the control plane for user actions. Add user controls
  there as they become available to automation, and use the same validation as the UI.
  Git synchronization and pushing require the user at the Git station.

## Code

- Use the crate `raylib`. Do not write own bindings.
- No silent fallbacks, no magic strings, no fixed limits for the text of the user.
- `README.md` has only the overview and the Quickstart. All documents are in `clanker/`.
- `flake.nix` uses `flake-parts` and `rust-flake`.
- Commits have no AI attribution and no co-author lines. Never push without a request.
- Dictation, browser review and the Work tab must also work on Windows.
- Checks on the computer of the user are for Linux only: the format, Clippy, the tests of the changed
  code, and `tools/check.sh` with at most 100 tests.
- Windows, Wine, the AppImage, all tests and all pictures are for CI and releases
  (`tools/check.sh --full`). Do not run them locally, except to repair a failure of CI or to make a
  release.
