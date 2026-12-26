---
name: questions
description: How to get a decision from the user, or from the agent you report to.
---

# Questions

Ask only when you need a decision. First look for the answer in the code, the
documents, and the to-do.

## Who to ask

Find your `parent_id` with `list_agents`.

- **No parent:** you report to the user. Write a mail with `mail_send` and
  `needs_answer: true`. You can do other work until the answer comes. Call
  `ask_user` only if nothing else can be done: a `?` appears above your
  employee, and you are blocked until the user answers.
- **A parent:** you report to that agent. Send it the question with
  `send_message`, then end your turn. The answer wakes you. `ask_user` is not
  available to you.

If an agent that reports to you asks a question, answer it. Ask the user only
if you cannot decide.

## MCP tools

- `mail_send`: Writes a mail and returns at once. Give it a `subject` and a
  `body` in Markdown, and the `ticket_id` or `todo_id` that it is about.
  `paths` and `file_ids` attach files. The answer comes as a message.
- `mail_reply`: Adds a message to a mail with its `id`.
- `mail_list` and `mail_get`: Read the mails.
- `ask_user`: Takes 1 to 3 `questions` and ends your turn until the user
  answers. Each question has:
  - `question`: The text.
  - `options`: 1 to 4 choices. Optional.
  - `allowMultiple`: The user can select more than one option.
  - `allowFreeform`: The user can type an answer.

## Rules

- Give concrete options and put your recommendation first.
- Put all open questions in one call or in one mail.
