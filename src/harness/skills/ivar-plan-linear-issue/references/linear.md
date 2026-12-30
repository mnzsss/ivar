# Writing to Linear

The tools come from the Linear MCP server of the hall. Their prefix changes with the harness. Read a tool's schema before the first call: Linear changes them.

## Three rules

- **Never set a delegate.** It hands the issue to another agent, and two agents then do the same work. This holds for the issue, its sub-issues and any new issue. Removing a delegate is the person's decision.
- **Add no label and move no project.** Either can start an automation.
- **Write what was approved in chat.** The exception is the analysis document, which is written to be read in Linear before its gate.

## Operations

| Operation | Tool | Detail |
| --- | --- | --- |
| Read the issue | `RetrieveEntities` | takes `ABC-123` or the link; ask for `description`, `comments`, `relations`, `subIssues`, `documents`, `parentIssue`, `delegate` and `project` |
| Find the next one | `ListIssues` | filter by project and by the status types `backlog` and `unstarted`; page through all of it |
| Change the description | `UpdateIssue` | send the whole text |
| Change the status | `UpdateIssue` | read the team's own status names first |
| Create the analysis | `CreateDocument` | its parent is the issue itself, not the project |
| Change the analysis | `UpdateDocument` | keep the same document: ivar follows it by its id |
| Create a sub-issue | `CreateIssue` | same team and project as the parent; set the blocking in the same call |
| Link a pull request | `UpdateIssue` | the issue's links |

A free Linear workspace has a limit of issues, and sub-issues count. When a creation fails for that, do not leave the split half done: tell the person, and offer to keep the tasks only in the packets, all with the marker of the issue itself.

When a creation fails on the connection, read the sub-issues before you repeat it: it may have been saved.

## What Linear does to the text

Linear rewrites Markdown when it saves. ivar copies what Linear saved, so compare with the saved text, never with what you sent. The title, the description, the analysis document, the blocking between tasks and a canceled task all count as changes.

The link of an image or a file in the copy has no signature, because Linear signs it again on each read. Open the file from the issue, with your Linear tools.
