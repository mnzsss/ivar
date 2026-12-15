# ADR-0019 — A hall capture proxy for harnesses ivar does not launch

- **Status:** accepted
- **Date:** 2026-12-15

## Context

[ADR-0018](0018-request-captures-live-in-local-files.md) captures the requests of a session
that `ivar session start --capture` launches, through a per-launch proxy whose secret token is
never written to disk. A harness that another program launches, such as Claude Code under
T3 Code, never passes through that path, so 24k to 32k tokens of each first request had no known origin.

## Decisions

- One detached loopback proxy per hall, opt-in through `.ivar/local.json`
  (`context.capture.enabled`; `ivar.json` never enables it: a `context.capture` key there is rejected as an unknown field,
  not ignored). Claude Code only.
- It is wired through `env.ANTHROPIC_BASE_URL` in the hall's `.claude/settings.local.json`.
  `ivar sync` writes only `.claude/settings.json` and never touches it.
- Captures go to `.ivar/context/captures/<proxy-id>/`, with a new proxy id on every `on`, and
  are matched to sessions by the `request-id` response header, equal to the transcript `requestId`.
  A capture without the header matches no session.
- State lives in `.ivar/context/capture-proxy.json` (0600). The proxy generates its token, so it
  is never in an argv.
- `ivar context capture off` removes only the value ivar wrote.

## Accepted risks

- The token is on disk, readable by agents in the hall.
- A dead proxy fails every Claude Code request in the hall until `capture off`;
  `ivar doctor` reports it as `context.capture_proxy_down`. There is no fallback to the
  upstream: a silent fallback would send requests uncaptured while `on` still looks active, and
  a loud failure is the signal that capture is broken.
- Claude Code's precedence between the settings `env` and a base URL set by a launcher is not
  runtime-verified, so the T3 capability is `partial`.

## Amends

ADR-0018's rule that the capture token is never on disk, for this proxy only.
`ivar session start --capture` keeps it.
