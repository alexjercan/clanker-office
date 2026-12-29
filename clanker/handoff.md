# Handoff

Clanker Office is a Rust app with Raylib. It shows a team of agents as a pixel-art office. The C
version was the model for the look. Rust v2 is complete and works. From here, the team in the office
itself continues the work.

## Read first

1. [Decisions of the user](decisions.md)
2. [Development](development.md): shells, tests, packages
3. [Specification](spec/README.md), only the part for your task. It has a lot of text.

`spec/prompt.txt` is the first task of the project. It is done.

## The code

| Crate | Job |
|---|---|
| `office-core` | data, saved formats, the interface between the engine and the windows |
| `office-harnesses` | the five CLIs: Claude, Pi, Codex, Antigravity, Copilot |
| `office-mcp` | the MCP server, and the host for the browser extension |
| `office-machines` | tools of the machines, own machines, trust |
| `office-sim` | room, walking, animations |
| `office-engine` | floors, agents, to-dos, tickets, mail, files, work, saving |
| `office-app` | windows, input, drawing, sound |

- The window thread reads the input and draws. Everything slow runs on another thread.
- `office-engine/src/copies.rs` has the calls of Git, and `works.rs` has the rules for the work.
- The windows are in `office-app/src/ui`, one file for each.

## How to check

```fish
tools/check.sh
```

It runs the format, Clippy, the build and at most 100 tests, only for Linux. Only one agent runs it at
a time, on the server rack. During the work, run only the tests of your crate. Windows, the packages,
all tests and all pictures are for CI and releases: `tools/check.sh --full`. See
[development.md](development.md).

- The pictures of the C version are the reference. Many pictures are different on purpose, because the
  user changed the design: the computer of an agent, the Whiteboard, the Coffee Table, the settings
  and the elevator. For your change, compare with the pictures from before it, and name each one that
  changed.
- Read each changed picture yourself, in all three themes.
- The tests use fake CLIs. They never use the accounts of the user.

## Next

1. **The room shows the review.** When work is handed in, the agent carries a folder to the desk of
   the team lead. An approval plays a stamp sound (`tools/gen_sfx.py`), and the stamp drops in on the
   Work tab. The user likes the stamp.
2. **PR status** in the Work tab. Idea of the user for later. Show a mock first.
3. **Floating previews**, for example for images in mails. Only after the user asks.
4. **Own machines.** They are in `.office/machines.json` now. The user prefers to add them in the app, and
   decides when a first machine is needed. Do not build it before.

## Not tested, and known limits

- A real Windows computer: browser review, dictation, and the Work tab with Git.
- A real browser with the extension, a real microphone, a graphics card, a touchpad, Wayland.
- How well real agents choose between chat and mail, and how good their reports and reviews are.
- Signed commits, submodules, Git LFS and very large repositories in the Work tab.
- Files that are dropped on Office are ignored if no window that takes files is open.
- The draft of a reply stays when the window closes, but not when the app closes.
- A circle of three or more windows makes the way back longer.
- A long error can be cut in the bottom line.
- Claude gets the credential for the MCP server in its arguments, so other users of the same computer
  can possibly read it.

Work:

- `work_update` sets the work back to in progress, so the agent must hand it in again.
- Work of a cancelled to-do keeps its copy until the user deletes the to-do.
- The text of a comment that is not saved is lost at a restart.
- If the order for a report goes away before its delivery, the team lead gets no message about that
  approval.
- With the real Git for Windows (MinGit 2.56.1) in Wine, the tests of `copies.rs` pass if
  `core.autocrlf` is off. With its default, 3 of 14 fail only because of the line ends in the expected
  texts. The other Work tests cannot run there, because the fake CLIs are Python scripts.

Two tests failed one time on a very busy computer, and pass alone:

- `an_idle_agent_sleeps_and_wakes_in_the_same_session` (error 401, the cause is not proven)
- `the_picture_follows_the_pointer_in_a_quiet_room` (it has a limit of 30 ms)

## The computer of the user

- Office runs from this repository. Never stop the Office of the user, and never change its state in
  `~/.local/state/clanker-office-v2`. Use a private folder for each test.
- A new version needs a restart of Office, and all agents live in it. Ask the user to do it.
