---
name: background-jobs
description: How to run long commands on the office server rack.
---

# Background jobs

Long commands run on the **server rack**. Its lights blink while a job runs.
All open floors share the queue. Each agent job belongs to the agent that started it.

## MCP tools

- `background_start`: Queues an executable and returns a `job_id`. Give it a
  non-empty `description` and pass the command as an `argv` array. There is no shell, so use `["bash", "-c", "..."]`
  for pipes. Optional `load` is light, medium (default), heavy, or exclusive.
  Set `gpu` for jobs that need the GPU slot. Optional `priority` is low, normal
  (default), high, or urgent. `timeout_seconds` defaults to 30 minutes from
  launch and has a six-hour cap. The job starts in the project folder. With `todo_id` it starts in the separate copy of
  the project for this to-do.
- `background_list`: Lists your jobs with their state and exit code.
- `background_output`: Reads the state, exit code, and recent output of a job.
- `background_stop`: Cancels a queued or running job.
- `background_delete`: Removes a finished job from your list.

## Rules

- Use a job for builds, test suites, and other commands that take more than
  about 15 seconds. Do not use shell `&` or `nohup`.
- Do not poll. Continue with other work or end your turn. You are woken when
  the job ends.
- Read the output and the exit code before you report a result.
- Stop a job when its result is no longer necessary. Delete finished jobs
  after you read them. Your list holds at most 16 jobs.
