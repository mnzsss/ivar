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
- Do not edit other files, run other repos' commands, commit outside the task packet's Step 5, or change plan.md.

## Task
Read the Memory refs pages before editing. Run with the Context profile: when it names one, use the agent `ivar-<profile>`; `none` or no section means the session's context. Retrieve each `include` source by its id and leave the `exclude` ones unread. The profile limits what you see, not what you may write.
Execute the task packet step by step (Red → Green → Refactor). Report the
task packet's Step 2 failure output and Step 4 pass output, and every file you
changed. Add a "Learnings" line with anything a later task or reviewer should know. You never call `memory_write_page`; the coordinator decides what becomes a page.
```

## Context snapshot

Before dispatching, record what the agent receives:
`ivar context inspect --save agent:<task>` (`<task>` is the packet's file name
without `.md`, e.g. `agent:01-pin-scaffold`). `ivar context diff agent:<a> agent:<b>`
then compares two agents. A failed save is a warning, never a reason to skip the task.
