# Limitations of the codebase graph

What the graph index covers and where it stops. See [Limitations and failure modes](limitations.md) for the rest of `ivar`.

## Codebase graph indexing and plain-text bounds

The codebase graph indexes all Git-tracked UTF-8 text files, but applies clear operational bounds:

- **Searchable content bound:** Each file is indexed up to a maximum of 256 KiB of UTF-8 content.
  Content beyond this bound is not indexed for full-text search, and the file record marks
  `content_truncated: true`. Exact requested-file retrieval still reads the full current file from disk.
- **Binary and unparseable files:** Files containing NUL bytes or invalid UTF-8 within the content probe
  are rejected as binary and skipped without failing the repository index.
- **Excluded files:** Untracked files, Git-ignored files, and ignored build/dependency directories
  (such as `target/`, `node_modules/`, `.git/`, `.ivar/`) are not indexed.
- **Hall files:** Directories listed in `graph.paths` (including the hall's committed
  `.ivar/skills`) are indexed from the filesystem under the repo id `hall`, tracked or not, with
  hall-relative paths. Other `.ivar` state is never indexed.
- **Path queries stay in their repo:** A path in a query resolves by exact path first, then as the tail
  of an indexed path. A shorter indexed path matches only behind a workspace prefix that names its own
  repo (`services/api/src/a.ts`, `.ivar/repos/api/main/src/a.ts`), so `brand/DESIGN.md` never returns a
  `DESIGN.md` from another repo. A query that names only paths the index lacks returns no symbols
  instead of unrelated fuzzy matches. The miss says which paths are missing, and when the first directory
  of the path exists in the hall but is not indexed it points at `graph.paths` (`ivar graph index --path <dir>`).
  A basename without a directory still matches across repos, and every match names its repo.
- **Plain-text files without grammars:** Text files lacking tree-sitter grammars participate in path,
  basename, and full-text search, but do not produce synthetic AST symbols, callers, callees, or
  call graph edges.
- **Response budgets and truncation:** Exploration outputs enforce deterministic budgets (18,000 characters
  for standard exploration; 24,000 for explicit file requests). When files or sources exceed budgets,
  omitted files are listed under `not_shown` with an exact JSON `paths` continuation call.
- **Relevance floor:** `graph_explore` compares the words of an intent query with each candidate file's
  path, symbol names and content. A file that covers less than half of the query's distinct words (after
  generic words are dropped) is `weak`, unless the query names it by path, basename or exact symbol. When
  every candidate is weak the answer says `confidence: none` and lists them as locations without source;
  see [graph_explore precision](../product/012-graph-explore-precision.md). Matching is by whole word
  (plurals folded), so a query whose words are synonyms of the code's names can still miss.
- **Library calls are left out of explore:** an outgoing call the index did not link is listed by
  `graph_explore` and `ivar graph explore` only when a hall symbol could be it, judged by name. The name is
  split on `::` and `.`, and the last two parts count. A bare `foo` stays when a symbol of any kind is
  named `foo`. `Type::foo` or `a.foo` stays when the qualifier is a hall type (struct, enum, class, trait,
  interface or impl). It also stays when `foo` is a hall function or method and the qualifier is `Self`, a
  hall module, a hall constant exported on its own declaration, or the file name of a TypeScript or
  JavaScript file (`api.foo` with an `api.ts`). A constant that is not exported does not count, nor does one
  exported apart (`export { log }`). So `Vec::new` and `out.push` are left out, and so are calls through a
  variable, `self` or `this` that the index did not link. A TypeScript or JavaScript import under another
  name than the file's (`import * as userApi from './api'`, or a folder's `index.ts`) is left out too,
  unless that name is itself a hall type, module or exported constant. Unlinked HTTP client calls, linked
  calls and callers are never left out, and `ivar graph callees` lists every call.
- **Markdown sections are read, not indexed:** `ivar graph file` and `get_file_outline` list the
  sections of a `.md` or `.mdx` file with their first and last lines, read from the file on each call, and
  a `graph_explore` answer that cuts such a file lists the sections after the cut (up to 40, within 2,000
  characters). A section runs to the line before the next heading of the same or a higher level. Only `#`
  to `######` headings count: not one inside a code fence or the frontmatter, not one without a title, and
  not the `===` or `---` underlined form. Headings are not symbols, so no search finds them and no call
  asks for a section by name. The list after a cut is told from the whole file, so it also names sections
  past the end of a requested line range.
- Pages under `docs/memory/` are not in the content index: find them with `memory_query`, or read one by exact path.

## The graph hint on an agent's first repo search

The first time an agent searches a repo of the hall without having asked the graph, the guard adds one
line to that call's context, naming `graph_explore` and `ivar graph explore`. The search still runs: the
hint never changes the guard's decision.

- **What counts as a search:** the Grep and Glob tools, and a shell command whose pipeline starts with
  `rg`, `grep` or `git grep`, when the call names a path under `.ivar/repos/` or runs in one. A search
  rooted above the repos does not count, and neither does reading a file with `cat` or `sed`.
- **Files outside the code:** an `rg` or `grep` command whose targets are all outside the code is neither
  hinted nor recorded by `ivar graph misses`. Outside the code are paths under `/tmp`, `/private/tmp`,
  `/var/folders` or `/dev`, paths with a `.tmp` directory, paths starting in `dist`, `build`,
  `node_modules`, `target` or `.next`, and `.log`, `.txt`, `.out` and `.err` files. A relative `tmp/` is
  code, and a search with no target counts. A redirection is neither a target nor the pattern, wherever
  it is written. The Grep and Glob tools and `git grep` are not filtered this way.
- **Once per agent:** an agent that called `graph_explore` or ran an `ivar graph` command is never
  hinted. A subagent counts as its own agent. OMP names its main agent `main` in every chat, so outside
  an `ivar` session only the first chat is hinted until its file is removed.
- **Where it is remembered:** in an empty file per agent, under the session's view dir or, outside a
  session, in `.ivar/context/graph-hint/`. A new agent's file removes those older than seven days, so
  an old file stays until then. When the file cannot be written there is no hint.
- **No index, no hint:** a hall without `.ivar/graph.db` never shows it.
- **`git grep` is not a miss:** it earns the hint, but `ivar graph misses` does not record it, because a
  task packet asks for its output as proof after a graph query.
