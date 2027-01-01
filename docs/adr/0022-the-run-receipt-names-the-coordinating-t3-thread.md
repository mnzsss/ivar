# ADR-0022 — The Run Receipt names the coordinating T3 thread

- **Status:** accepted
- **Date:** 2027-01-01

## Context

With the `t3` provider, a second thread could be opened on the session of an active run, and it would resume that run. The receipt held the session and the provider of each coordinator, which are the same for both threads, so ivar could not tell them apart. Only the writer reservation of a packet kept them from writing the same files.

## Decisions

- Each coordinator entry records the T3 Code thread it attached from, as `t3_thread`. It comes from `T3CODE_THREAD_ID`, read once by the binary. `run.json` moves to version 3.
- This changes the earlier decision to record no provider conversation id. That decision still holds for resuming a conversation: ivar does not resume one, and the id is only compared.
- While a run is `active`, another thread is refused by `execute start --resume`, `execute checkpoint`, `execute finish` and `workflow select` with a writer.
- A missing id is not a conflict. A plain terminal, a harness outside T3 and a run recorded before this field behave as before.
- A person takes over a run by pausing and resuming it. There is no takeover flag, and `pause`, `interrupt`, `accept-revision` and `start --restart` check no thread.
- The id travels in the snapshot of `ivar feature push`, with the receipt. It is an opaque id and not a credential.

## Accepted risks

- A harness in T3 that does not receive the variable is not told apart.
- An ivar that only knows version 2 refuses a version 3 receipt, including one it pulled.
