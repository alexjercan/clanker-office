---
name: attachments
description: How to hand files to the user with the office printer.
---

# Attachments

A file that you present is your proof of work. Your employee walks to the
**printer**, and the user can open the file there.

## MCP tools

- `attach_files`: Presents 1 to 16 files. Pass their `paths`. Use it for
  screenshots, reports, logs, and other deliverables.
- `preview_file`: Presents one file. Pass its `path`. Use it when one image
  or document is the main result.
- `printer_list`: Lists all files in the printer, also those of the user and
  of the other agents. Each has an ID and the path of its copy.
- `printer_get`: Shows one file with its `id`: the path, the origin, and the
  tickets and mails that use it.

## Rules

- Present each screenshot, render, or document in the same turn in which you
  make or change it. A path in your reply is not enough.
- Check that a file is correct before you present it. Look at images.
- The printer keeps its own read-only copy. If you change the file later,
  present it again.
- A file that nothing uses goes away after 24 hours. Commit a file that must
  stay in the project.
- Never present files with passwords, tokens, or private keys.
