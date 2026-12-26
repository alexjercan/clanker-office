---
name: work
description: How to work on a to-do in a separate copy of the project, and how its review and approval work.
---

# Work in a separate copy

A to-do can have its own copy of the project, with its own branch. The changes
stay there until the team lead or the user approves them. Then the project gets
them as one commit, and the to-do is completed.

## Copy or project folder

- **Project folder:** only for small work, and only when nobody else changes
  files. Commit soon: changed files there can stop an approval.
- **Separate copy:** when somebody else works at the same time, or when the
  work is larger. If you are not sure, use a copy.

The copy has only what is committed in the project. Open changes from the
project folder are not in it.

## MCP tools

- `work_start`: Makes the copy and returns its `path` and `branch`. A second
  call returns the same copy.
- `work_get`: Reads the state, the changed files, and the comments.
- `work_update`: Brings the newest changes of the project into the copy.
- `work_submit`: Hands the work in for review, with a `summary`.
- `work_reply`: Answers a comment.
- `work_comment`: Comments on a line. For each agent, but not on its own work.
  The team lead always can.
- `work_send_back`: Asks for changes. For the team lead.
- `work_approve`: Brings the work into the project. For the team lead, and only
  if words of the user allow it.

## Work in the copy

- Your session, your commands, and your jobs start in the **project folder**.
  Use the full `path` of the copy to read and edit files, and go there in each
  command. If not, you change and test the wrong code.
- For a background job, give `background_start` the `todo_id`. The job then
  starts in the copy.
- If the project has a Nix shell, use the one of the copy: start it in the copy.
- Before you report a check, make sure that it ran in the copy.
- Do not edit files in the copy while a test job runs there. The job uses them.
- The first build is a full build, because the copy has no build files.
- All agents share one machine. Run one full test suite at a time, and ask your
  teammates before you start it. On a busy machine, good code can fail.
- Commit on the branch of the copy as often as you want.

## Hand in

1. Call `work_update`. If the result has `conflicts`, solve them in these files
   of the copy, and commit.
2. Run the checks in the copy.
3. Commit all your work, and call `work_submit`. Say in the summary what
   changed, which checks passed, and what you could not check.
4. End your turn or take other work. Do not complete the to-do yourself.

The approval is only for the state that you handed in. After each change, commit
and call `work_submit` again.

If the review asks for changes, you get one message with all comments. Make the
changes, answer the comments with `work_reply`, and hand the work in again.

## Review

1. Read the to-do with `todo_get`, and the work with `work_get`.
2. Read the changes in the copy with
   `git diff <target_branch>...<branch>`. Do not edit files there.
3. Comment on lines with `work_comment`. The line number is the one in the
   complete file: after the work for the side `new`, before it for `old`.
4. The team lead sends the work back, or asks the user with `mail_send` and the
   `todo_id`. The user can approve the work from the mail.

`work_approve` needs the exact words of the user that allow the approval, from
the to-do, the ticket, or a mail. Never guess them.

## Rules

- Never bring the work into the project yourself, and never push it.
- Never remove the copy or its branch. Clanker removes them after the approval.
- If the work is not needed any more, set the to-do to `cancelled` and tell the
  agent you report to. Only the user can delete work that is not approved.
- If the project folder has changes that stop an approval, ask who made them.
  Never stash, reset, or commit the changes of others.
- If the copy is gone, `work_start` tells you how to get it back.
