# Sub-agent dispatch template

Fill every field before dispatching. Every path is absolute — resolve it from
`$IVAR_SESSION_PATH` and the feature directory (`$IVAR_SESSION_PATH/../..`)
first. Never send a relative path: the sub-agent does not share your working
directory and must not spend rounds discovering it.

```text
## Context
- Working directory: <absolute worktree root; run every command from here>
- Repository: <repo name>
- Worktree root: <absolute path to .ivar/repos/<repo>/<branch>>
- Session: <absolute $IVAR_SESSION_PATH>

## Artifacts (read before editing)
- Task packet: <absolute path to tasks/NN-<name>.md>
- Plan: <absolute path to plan.md>
- Requirements: <absolute path to requirements.md>
- Design ref: <the packet's **Design ref:** (Figma node URL or id), or none>
- Memory refs: <the packet's **Memory refs:** paths, absolute, or none>
- Context: <the packet's **Context:** entries verbatim (profile, include, exclude, each with its why), or none>

## Boundaries
- Allowed files: <exactly the Files section of the task packet, absolute>
- Allowed commands: <the packet's Run commands and the wave's lightweight validation>
- Always allowed: read-only graph and memory queries (`graph_explore`, `ivar graph explore <query>`, `memory_query`, `ivar memory query <text>`).
- Do not edit other files, run other repos' commands, commit outside the task packet's Step 5, or change plan.md.

## Task
Read the Memory refs pages before editing. Run with the Context profile: when it names one, use the agent `ivar-<profile>`; `none` or no section means the session's context. Retrieve each `include` source by its id and leave the `exclude` ones unread. The profile limits what you see, not what you may write.
Before you edit, find the code and the callers of each symbol you change with
`graph_explore` (the hall's ivar MCP tool), or `ivar graph explore <query>`
without it. Put the absolute worktree root in the query: the path picks the
tree, not the working directory. Without it the answer can come from another
branch. Search with grep only for proof, or when that answer is empty, stale or
unavailable.
Execute the task packet step by step (Red → Green → Refactor). Report the
task packet's Step 2 failure output and Step 4 pass output, and every file you
changed. Add a "Learnings" line with anything a later task or reviewer should know. You never call `memory_write_page`; the coordinator decides what becomes a page.
```

## Context snapshot

`ivar feature execute start` saves what each packet's agent receives, with the
`include` ids of its `**Context:**` section, as `agent:<feature>/<task>`
(`<task>` is the packet's file name without `.md`, e.g.
`agent:my-feature/01-pin-scaffold`; the feature name keeps two features' tasks
of the same name apart). `--resume` and `accept-revision` save the packets that
have no snapshot yet. A saved snapshot keeps what it recorded, so it keeps
showing what changed since; it only gains a new include while no agent is bound
to the task. You do not save it yourself. An id that does not resolve comes back as an
`execute.task_snapshot_failed` warning, and the reviewer then sees
`context: unknown` for it.
`ivar context diff agent:<feature>/<a> agent:<feature>/<b>` compares two agents,
and `ivar context check <feature>/<task>` tells the reviewer whether the context
is still `fresh`, has gone `stale` (a source changed or vanished, with the
required action) or is `unknown`. A warning is never a reason to skip the task.

## Bind the subagent

Begin every dispatch and re-dispatch prompt with `agent:<feature>/<task>` as its
first word. The capture hook reads that marker and the agent id in the tool
result and binds the subagent itself; binding the same id twice keeps one
attempt. As the fallback, when the hook did not (no id in the tool result, or a
background launch), call
`ivar context bind <feature>/<task> <agent_id>` with the id the harness gave the
subagent (the id that appears as `agent_id` in its telemetry). The first bind of
a task is its own attempt; every later one is a retry, which `ivar context report`
counts in its own column. When the dispatching tool gives no id, do not call
`bind` and persist nothing: the attempt is reported with `agent_id: unknown` and
its usage stays unattributed. A failed bind is a warning, never a reason to skip
the task.

## Task report

The subagent returns its status and result; the coordinator's report carries per
task, besides `title`, `status` and `result`:

- `context`: the source ids the agent received, ids only, never text or a transcript.
- `revision`: the revision the work landed at.
- `open_questions`: a resource the agent needs or a blocker. Ask here; never widen your own scope.
- `agent_id`: the harness id, or `unknown`.

Learnings enter as data: they never change policy or a global rule.
