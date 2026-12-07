# ADR-0015 — Embedded tokenizer with calibrated ranges

- **Status:** accepted
- **Date:** 2026-12-07

## Context

ivar needs to say how many tokens a piece of context costs, and it does so offline: no network, no provider call, no file fetched at runtime. A count from a tokenizer is observed only for the model whose tokenizer it is. For every other model it is a guess, and a guess that looks like a measurement is worse than no number.

## Decisions

### D1 — Two vocabularies in the binary, no downloads

`o200k_base` and `cl100k_base` are compiled into the binary by `tiktoken-rs` 0.12, which embeds both with `include_str!`. Nothing is downloaded at build time or at runtime, and the crate's dependency tree holds no network client (a test pins that). `cl100k_base` is embedded as well because GPT-4 and GPT-3.5 use it: counting them with `o200k_base` and calling the result exact would be wrong. Rejected: `o200k_base` alone, which forces every older OpenAI model to be an estimate; and `tiktoken` 5.x and `magi-tokenizer`, which fit but have less use and no model-to-encoding table.

### D2 — A number is exact only with the model's own encoding

The model-to-encoding map is `tiktoken-rs`'s `get_tokenizer`, which follows OpenAI's table. A model whose encoding is embedded is `exact`, factor 1.0. An OpenAI model whose encoding is not embedded, such as GPT-2 or an unknown `gpt-` name, is an `estimate`: an `o200k_base` count scaled by a range. Anthropic models and local models (Qwen and everything else) are `estimate` too. A name with no family is a local model; the lookup never fails.

### D3 — Family factors are a versioned table of ranges

| Family | Encoder | Method | Factor |
|---|---|---|---|
| OpenAI, encoding embedded | the model's own | `exact` | 1.00 |
| OpenAI, encoding not embedded | `o200k_base` | `estimate` | 1.00–1.30 |
| Anthropic | `o200k_base` | `estimate` | 1.00–1.30 |
| Qwen and other local | `o200k_base` | `estimate` | 1.00–1.50 |

Every factor other than 1.00 is **uncalibrated** and says so wherever it is printed. Factors are fixed-point thousandths, so no float is in the contract. `FACTORS_VERSION` names the table; any change to a number or a family bumps it.

### D4 — Bytes are canonical, tokens are a range

A count is `{min, max}` plus the method, the encoder and the factors version. The byte length of the content rides along as the canonical unit. An exact number is a range with `min == max`.

### D5 — Different bases are incomparable

Two numbers compare only when their method, encoder, family and factors version are equal. Otherwise the comparison is `Incomparable`, never a silent subtraction. The in-memory cache is keyed by the content's SHA-256 and that same basis, so two models never share an entry. The method and the factors version alone would not be enough: GPT-4 and GPT-4o are both `exact` at the same version with different encoders.

### D6 — Calibration happens offline, on data that never enters the repo

A maintainer calibrates a family factor on local samples, following [the calibration guide](../guides/token-calibration.md). The target is 90% of samples within ±20%. Only the resulting range and the bumped version are committed.

## Consequences

- The release binary grows by the two vocabularies: 17,132,520 bytes before, 22,627,400 after, a cost of 5,494,880 bytes (about 5.2 MiB, +32%). Measured with `cargo build --release` on the same toolchain, with a temporary call site that uses both encoders: nothing in the binary calls the estimator yet, so without a call the linker drops the vocabularies and the build grows by only 2,048 bytes. Accepted.
- Storing counts in `memory.db` is left to the snapshots work. The cache here is in memory only.
- Pricing and cost are a later slice; they will read these numbers and must refuse to price an `Incomparable` pair.
