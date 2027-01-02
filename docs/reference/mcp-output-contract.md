# MCP output contract and tool groups

Part of [MCP tools](mcp-tools.md). Every tool of the `ivar` server follows one output
contract, so an answer never floods the agent's context, and tools are enabled by named
group.

## The contract

| What | How |
| --- | --- |
| Size cap | An answer over `max_bytes` is cut. The default is 24000, the range 1000 to 48000. |
| Truncation | A cut answer is followed by a second text block that says how many bytes were shown and which `cursor` fetches the rest. |
| Cursor | Repeat the same call with `cursor` set to the `next_cursor` of the cut answer. The call runs again and returns the next part. |
| Projection | `fields` keeps only the named keys of a JSON answer. `error`, `errors`, `evidence`, `warnings` and `drain_error` always stay. |
| Measured size | `result._meta["ivar/output"]` holds `bytes`, `returned_bytes`, `max_bytes`, `truncated` and `next_cursor` on every answer, cut or not. |

- A JSON answer is cut by whole items of its largest array, so it still parses. The
  cursor is `i<index>`. If one item alone exceeds the cap, the answer is cut by bytes.
- Any other answer is cut at a line break. The cursor is `b<byte offset>`.
- An error answer (`isError`) is never cut.
- A tool that changes state (`memory_write_page`, `memory_patch_page`,
  `memory_delete_page`, `memory_review`, `memory_learning_review`, the handoff and message tools that write,
  `refresh_index`, `graph_feedback`) reports its size but is never cut and takes no cursor,
  because a cursor repeats the call.
- `context_inspect` and `memory_read_session_observations` keep their own `cursor` and
  `limit`. The contract reports their `truncated` and `next_cursor` in `_meta`.
- `max_bytes`, `cursor` and `fields` are declared on every read-only tool except those two.
  A malformed value, or a cursor that does not belong to the answer, is a tool error.

## Groups

| Group | Tools |
| --- | --- |
| `graph` | `graph_explore`, `graph_feedback`, `refresh_index` and the `get_*` tools |
| `memory.read` | `memory_query`, `memory_status`, `memory_read_page`, `memory_recent`, `memory_read_session_observations`, `memory_lint` |
| `memory.write` | `memory_write_page`, `memory_patch_page`, `memory_delete_page`, `memory_review`, `memory_learning_review` |
| `handoff` | `memory_handoff_*` and `memory_message_*` |
| `context` | `context_inspect`, `context_suggest` |

`ivar graph mcp --groups graph,memory.read` serves only the tools of those groups, among
the tools `--tools` lists. A call to a tool of another group is a tool error.

## Size of the default surface

| | Tools | `tools/list` bytes |
| --- | --- | --- |
| Before the contract | 21 | 16974 |
| After the contract | 21 | 17852 |

`--tools all` went from 31 tools and 23087 bytes to 31 tools and 24955 bytes. The added
bytes are the three arguments of the contract on each read-only tool; the cap is what
bounds the answers.
