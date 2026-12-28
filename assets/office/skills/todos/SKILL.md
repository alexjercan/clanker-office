---
name: todos
description: How to plan and track work on the office whiteboard.
---

# To-dos

The **whiteboard** shows the to-dos of the office. The user and all agents see
the same list. Tasks have numeric IDs and can have subtasks.

## MCP tools

- `todo_list`: Lists tasks. Filter by status, assignee, parent, root, priority,
  or tag. The `priority` and `tag` filters match exact values on each task.
  Entries include the ID, name, and path of each attachment.
- `todo_get`: Reads one task with its description, ancestors, and subtasks.
- `todo_create`: Adds a task. Pass a `title`, and optionally `description`,
  `parent_id`, `assigned_to`, `status`, `priority`, and `tags`. The defaults
  are `normal` priority and an empty tag list. Fails under a completed or
  cancelled task.
- `todo_claim`: Assigns a pending task to you and sets it to `in_progress`.
  Start the work only if the claim succeeds.
- `todo_update`: Changes the title, description, status, assignee, priority,
  or tags. Null removes the assignee. Supply `tags` to replace the list, or
  `[]` to clear it. Omitted fields keep their values.
- `todo_create` and `todo_update` accept `file_ids` for Printer files and
  `paths` for files to copy. You can attach up to eight. On update, include
  the IDs to keep when you supply either field. Use `file_ids: []` to clear
  attachments. Use their returned names in Markdown, for example
  `![Example](attachment:example.png)`.
- `todo_delete`: Deletes a task. A task with subtasks needs `recursive: true`.

The statuses are `pending`, `in_progress`, `completed`, `blocked`, and
`cancelled`.

The priorities from highest to lowest are `urgent`, `high`, `normal`, and
`low`. Each tag uses one or more lowercase ASCII letters, digits, hyphens, or
underscores. Repeated tags are stored once.

## Rules

- Look at the whiteboard before you add a task, so that there are no
  duplicates.
- Write each description so that a teammate can do the work without your chat:
  the request, the goal, the files, the decisions, and how to check the result.
- Keep the status correct. Set `blocked` with the reason. Set `completed` only
  after you checked the result.
- A to-do can have work in a separate copy of the project: `todo_get` then shows
  its state in `work`. Read it with `work_get`. If you get such a to-do, go on in
  its copy. You cannot complete or delete it before its work is approved. Hand
  the work in with `work_submit`, and the approval completes the to-do.
- An idle agent gets its assigned pending tasks automatically, one at a time.
  An agent with auto-claim also takes unassigned tasks. It takes its own tasks
  first, then uses priority and ascending ID within each group. The `backlog`
  tag on a task or any parent stops automatic pickup. `todo_claim` still works
  for an otherwise eligible task.
