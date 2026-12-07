# Calibrating a token factor

ivar estimates tokens offline. For a model family whose tokenizer is not embedded, it scales an `o200k_base` count by a factor range (see [ADR-0015](../adr/0015-embedded-tokenizer-with-calibrated-ranges.md)). This guide is how a maintainer replaces an uncalibrated range with a measured one. The work is offline and local.

## What you are calibrating

The table is in `src/infra/tokenize/factors.rs`. A family is calibrated when 90% of your samples land within ±20% of the range's midpoint. Until then its range is uncalibrated, and ivar prints it that way.

## Procedure

1. **Collect samples.** Take a few hundred real pieces of context for the family: prompts, files, tool output, in the mix ivar counts. Keep them outside this repository.
2. **Get the provider's count.** Send each sample to the family's own token-counting endpoint, or read the usage the provider reports for it. Record `observed_tokens` for each sample.
3. **Get the embedded count.** Run each sample through the embedded encoder and record `o200k_tokens`.
4. **Compute the ratio** `observed_tokens / o200k_tokens` for each sample. Drop samples where `o200k_tokens` is 0.
5. **Choose the range.** Take the 5th and 95th percentile of the ratios as the candidate `min` and `max`. Round `min` down and `max` up to two decimals.
6. **Check the target.** Estimate every sample with the candidate range. At least 90% must satisfy `min * o200k_tokens <= observed_tokens <= max * o200k_tokens`, with the range widened by 20% on each side. If not, collect more samples or split the family, for example by model generation, and repeat.
7. **Update the table.** Edit the family's range in `src/infra/tokenize/factors.rs`, remove its "uncalibrated" mark, and bump `FACTORS_VERSION`. A bump makes every earlier estimate incomparable, which is the point.
8. **Commit with `feat:` or `fix:`,** and describe the sample count and the share inside the target in the pull request. Do not attach the samples.

## Samples never enter the repository

Calibration samples can hold private code and prompts. Do not commit them, do not paste them in an issue or a pull request, and do not leave them under a path git tracks. Commit the range, the version and the summary statistics only.
