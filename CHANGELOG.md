# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.29.0](https://github.com/mnzsss/ivar/compare/v0.28.0...v0.29.0) - 2027-01-02

### Added

- ship memory reflection and scheduled curation ([#672](https://github.com/mnzsss/ivar/pull/672))
- preference pages: repos, precedence and change notices ([#668](https://github.com/mnzsss/ivar/pull/668))
- manage the global instructions of the agents ([#643](https://github.com/mnzsss/ivar/pull/643))
- stop a second T3 thread from coordinating the same run ([#642](https://github.com/mnzsss/ivar/pull/642))

### Fixed

- keep unsent text of a stopped global sync out of the history ([#665](https://github.com/mnzsss/ivar/pull/665))
- keep a .env created after a global skill conflict message ([#655](https://github.com/mnzsss/ivar/pull/655))
- accept codex-cli 0.180.0 as a tested writer ([#662](https://github.com/mnzsss/ivar/pull/662))
- send removal of a file replaced by a folder of ignored files ([#658](https://github.com/mnzsss/ivar/pull/658))
- finish the removal of a global skill that left an empty folder
- only suggest git commands that can be replayed by hand ([#661](https://github.com/mnzsss/ivar/pull/661))
- sync files that differ only in case or accent spelling ([#659](https://github.com/mnzsss/ivar/pull/659))
- run the command after a refused skill push in fish too ([#660](https://github.com/mnzsss/ivar/pull/660))
- sync past a new skill that is staged but deleted from disk ([#656](https://github.com/mnzsss/ivar/pull/656))
- refuse a global sync that would replace an ignored link ([#653](https://github.com/mnzsss/ivar/pull/653))
- keep hall skills named ivar-* linked at the root ([#641](https://github.com/mnzsss/ivar/pull/641))
- replay only feature commits when changing rebase base ([#636](https://github.com/mnzsss/ivar/pull/636))

## [0.28.0](https://github.com/mnzsss/ivar/compare/v0.27.1...v0.28.0) - 2026-12-31

### Added

- reconcile undeclared repo clones during sync ([#626](https://github.com/mnzsss/ivar/pull/626))
- plan a feature from a Linear issue ([#624](https://github.com/mnzsss/ivar/pull/624))

### Fixed

- allow global skill writes with skill-free profiles ([#629](https://github.com/mnzsss/ivar/pull/629))
- keep one copy of imported instructions on profile apply ([#630](https://github.com/mnzsss/ivar/pull/630))

## [0.27.0](https://github.com/mnzsss/ivar/compare/v0.26.2...v0.27.0) - 2026-12-28

### Added

- make memory search, review and graph output precise ([#620](https://github.com/mnzsss/ivar/pull/620))
- import and restore a personal harness profile ([#606](https://github.com/mnzsss/ivar/pull/606))
- rank local skill categories on demand ([#602](https://github.com/mnzsss/ivar/pull/602))
- defer general handoff summaries ([#601](https://github.com/mnzsss/ivar/pull/601))
- fix failures ivar hides from the person using it ([#600](https://github.com/mnzsss/ivar/pull/600))
- show files that repos share in the context inventory ([#596](https://github.com/mnzsss/ivar/pull/596))
- send agents to the code graph before grep ([#569](https://github.com/mnzsss/ivar/pull/569))
- manage global skills with `-g` ([#564](https://github.com/mnzsss/ivar/pull/564))
- guide users to choose the model of each stage ([#540](https://github.com/mnzsss/ivar/pull/540))
- route agents per stage with model fallback ([#538](https://github.com/mnzsss/ivar/pull/538))

### Fixed

- ask before installing any skill of a harness profile ([#608](https://github.com/mnzsss/ivar/pull/608))
- keep repeated profile import, apply and rollback working ([#607](https://github.com/mnzsss/ivar/pull/607))
- read whole words to tell a test file in plan lint ([#592](https://github.com/mnzsss/ivar/pull/592))
- keep env files and renames through conflicts and refusals ([#586](https://github.com/mnzsss/ivar/pull/586))
- keep private files out of a global sync and answer exactly ([#583](https://github.com/mnzsss/ivar/pull/583))
- make global skill syncs settle and name their conflicts ([#576](https://github.com/mnzsss/ivar/pull/576))
- let two commands create the memory database at once ([#577](https://github.com/mnzsss/ivar/pull/577))
- free a lock as soon as its holder drops it ([#574](https://github.com/mnzsss/ivar/pull/574))
- read a feature's base worktree when a graph query names it ([#572](https://github.com/mnzsss/ivar/pull/572))
- bound repo fetches and report lock holders ([#546](https://github.com/mnzsss/ivar/pull/546))
- check attribution against fresh base ([#545](https://github.com/mnzsss/ivar/pull/545))
- scan cleanup automations before teardown apply ([#543](https://github.com/mnzsss/ivar/pull/543))

## [0.26.2](https://github.com/mnzsss/ivar/compare/v0.26.1...v0.26.2) - 2026-12-21

### Fixed

- rank memory_query by fts and drop anchors from fusion ([#535](https://github.com/mnzsss/ivar/pull/535))
- ignore unrelated oauth callback requests ([#534](https://github.com/mnzsss/ivar/pull/534))
- hold the repo refresh lock around every bare fetch ([#536](https://github.com/mnzsss/ivar/pull/536))

## [0.26.1](https://github.com/mnzsss/ivar/compare/v0.26.0...v0.26.1) - 2026-12-19

### Added

- explain skill discovery and missed activation opportunities ([#530](https://github.com/mnzsss/ivar/pull/530))

### Fixed

- confirm memory corruption before recommending cleanup ([#526](https://github.com/mnzsss/ivar/pull/526))

## [0.26.0](https://github.com/mnzsss/ivar/compare/v0.25.0...v0.26.0) - 2026-12-18

### Added

- add skills.expose_at_root to link hall skills at the root ([#519](https://github.com/mnzsss/ivar/pull/519))
- link context to task outcomes and attribute first request ([#517](https://github.com/mnzsss/ivar/pull/517))
- refresh open sessions on skill changes ([#515](https://github.com/mnzsss/ivar/pull/515))
- let discovery research outside the hall under a saved preference ([#512](https://github.com/mnzsss/ivar/pull/512))
- add ivar context usage for per-skill and per-tool use ([#507](https://github.com/mnzsss/ivar/pull/507))
- prove delivery readiness: pinned revisions, honest run outcomes, contracts, attention, MCP and usage per feature ([#493](https://github.com/mnzsss/ivar/pull/493))
- offer ivar updates in interactive agent chats ([#477](https://github.com/mnzsss/ivar/pull/477))

### Changed

- [**breaking**] rename shipped skills for task-based discovery ([#523](https://github.com/mnzsss/ivar/pull/523))
- *(mcp)* [**breaking**] log in to every MCP server once per hall through ivar mcp proxy ([#478](https://github.com/mnzsss/ivar/pull/478))

### Fixed

- prioritize explicit task memory suggestions ([#522](https://github.com/mnzsss/ivar/pull/522))
- report skill.repo_prefixed as info, not error ([#521](https://github.com/mnzsss/ivar/pull/521))
- stop flagging hook-injected or tool-declared skills as unused ([#516](https://github.com/mnzsss/ivar/pull/516))
- allow read-only cmp, diff, git remote and clone from checkout ([#513](https://github.com/mnzsss/ivar/pull/513))
- keep json observation bodies valid when sanitizing ([#508](https://github.com/mnzsss/ivar/pull/508))
- demote follow-ups pages in memory_query ranking ([#499](https://github.com/mnzsss/ivar/pull/499))
- read semantic proposals one by one ([#501](https://github.com/mnzsss/ivar/pull/501))
- *(test)* Detect exited test processes with kill -0 off Linux ([#500](https://github.com/mnzsss/ivar/pull/500))
- serialize default-branch refresh per repo with a lock ([#498](https://github.com/mnzsss/ivar/pull/498))
- keep failed agent tasks pending until a run succeeds ([#496](https://github.com/mnzsss/ivar/pull/496))

## [0.25.0](https://github.com/mnzsss/ivar/compare/v0.24.0...v0.25.0) - 2026-12-15

### Added

- cover T3 sessions, OAuth MCP servers and current harness versions in ivar context ([#474](https://github.com/mnzsss/ivar/pull/474))
- open T3 sessions as threads in the hall project instead of one project per session ([#472](https://github.com/mnzsss/ivar/pull/472))
- log in to Slack's MCP through ivar's proxy with Claude Code's partner client ([#461](https://github.com/mnzsss/ivar/pull/461))
- make ivar context count Codex subagents and report unused MCP servers and skills ([#457](https://github.com/mnzsss/ivar/pull/457))
- verify agent context against captured requests (context management M5) ([#445](https://github.com/mnzsss/ivar/pull/445))
- propose safe context reorganisations (context management M4) ([#440](https://github.com/mnzsss/ivar/pull/440))
- give each planned task its own explained context (context management M3) ([#435](https://github.com/mnzsss/ivar/pull/435))
- add memory repair and memory.fts_corrupt doctor finding ([#432](https://github.com/mnzsss/ivar/pull/432))
- refine lint update number duplicate and allow accepting numbers ([#433](https://github.com/mnzsss/ivar/pull/433))
- compute cleanup record number in ivar and validate it on apply ([#424](https://github.com/mnzsss/ivar/pull/424))
- add ivar-doctor skill ([#422](https://github.com/mnzsss/ivar/pull/422))
- *(doctor)* document context suppressions and warn on unused ones ([#421](https://github.com/mnzsss/ivar/pull/421))
- select agent context with profiles and native filters (context management M2) ([#420](https://github.com/mnzsss/ivar/pull/420))
- warn in context when an allowed shell command is destructive ([#413](https://github.com/mnzsss/ivar/pull/413))
- record guard denials as session observations ([#411](https://github.com/mnzsss/ivar/pull/411))
- keep subagents out of a repo's default checkout ([#407](https://github.com/mnzsss/ivar/pull/407))

### Changed

- *(mcp)* [**breaking**] log in to each MCP server once for every provider ([#446](https://github.com/mnzsss/ivar/pull/446))

### Documentation

- Credit the author in the README ([#447](https://github.com/mnzsss/ivar/pull/447))
- list codex in provider docs and embedded skills ([#425](https://github.com/mnzsss/ivar/pull/425))

### Fixed

- gate macOS-unused test import to Linux ([#452](https://github.com/mnzsss/ivar/pull/452))
- allow cleanup of delivered planning-only features ([#451](https://github.com/mnzsss/ivar/pull/451))
- count context loaded by hall providers ([#449](https://github.com/mnzsss/ivar/pull/449))
- *(context)* make context analysis accurate enough to act on ([#448](https://github.com/mnzsss/ivar/pull/448))
- skip import-only files in duplicate findings ([#428](https://github.com/mnzsss/ivar/pull/428))
- respect quoted shell separators in the guard ([#412](https://github.com/mnzsss/ivar/pull/412))

## [0.24.0](https://github.com/mnzsss/ivar/compare/v0.23.1...v0.24.0) - 2026-12-08

### Added

- warn about project names in feedback previews ([#391](https://github.com/mnzsss/ivar/pull/391))
- embed a tokenizer and estimate tokens as calibrated ranges ([#381](https://github.com/mnzsss/ivar/pull/381))

### Changed

- [**breaking**] measure and diagnose agent context (context management M1) ([#400](https://github.com/mnzsss/ivar/pull/400))

### Fixed

- report agents on an unsupported platform as a warning ([#404](https://github.com/mnzsss/ivar/pull/404))
- use memory tier only as a ranking tie-break ([#401](https://github.com/mnzsss/ivar/pull/401))
- *(repo)* Re-run the setup script when a pull moves the default branch ([#402](https://github.com/mnzsss/ivar/pull/402))
- skip memory query reindex when the lock is busy ([#398](https://github.com/mnzsss/ivar/pull/398))
- recover incomplete base graph indexes ([#392](https://github.com/mnzsss/ivar/pull/392))

## [0.23.1](https://github.com/mnzsss/ivar/compare/v0.23.0...v0.23.1) - 2026-12-06

### Added

- keep repos scope on skill update and add --repos to skill add ([#375](https://github.com/mnzsss/ivar/pull/375))

## [0.23.0](https://github.com/mnzsss/ivar/compare/v0.22.0...v0.23.0) - 2026-12-06

### Added

- add preference memory pages saved from any thread ([#374](https://github.com/mnzsss/ivar/pull/374))
- scope repo skills to the repos a feature session works on ([#373](https://github.com/mnzsss/ivar/pull/373))
- skip mcp auth for providers that already hold a valid token ([#372](https://github.com/mnzsss/ivar/pull/372))
- *(agent)* refresh default branches before every run ([#363](https://github.com/mnzsss/ivar/pull/363))

### Changed

- poll git children sooner and copy test halls from templates ([#361](https://github.com/mnzsss/ivar/pull/361))

### Fixed

- read claude keychain on macos and point unknown mcp state to --live ([#371](https://github.com/mnzsss/ivar/pull/371))
- allow session env hook to fail outside session ([#369](https://github.com/mnzsss/ivar/pull/369))
- count provider sessions when a prompt has no ivar session ([#367](https://github.com/mnzsss/ivar/pull/367))
- refuse codex mcp login in a hall codex does not trust ([#365](https://github.com/mnzsss/ivar/pull/365))
- stop reporting removed providers and prune their empty config dirs ([#364](https://github.com/mnzsss/ivar/pull/364))
- number memory pages past 999 and speed up the memory tests ([#360](https://github.com/mnzsss/ivar/pull/360))

## [0.22.0](https://github.com/mnzsss/ivar/compare/v0.21.0...v0.22.0) - 2026-12-02

### Added

- install skills by category with skill add ([#357](https://github.com/mnzsss/ivar/pull/357))
- continue a feature on another machine through the hall remote ([#349](https://github.com/mnzsss/ivar/pull/349))

### Changed

- *(plan)* [**breaking**] bind approval and execution to the plan bundle ([#341](https://github.com/mnzsss/ivar/pull/341))

### Documentation

- *(readme)* Animate the agent session through delivery ([#343](https://github.com/mnzsss/ivar/pull/343))

### Fixed

- guard config layers opencode and omp load outside the hall ([#359](https://github.com/mnzsss/ivar/pull/359))
- *(sync)* Ignore Codex's .agents/skills in the hall gitignore ([#358](https://github.com/mnzsss/ivar/pull/358))
- tell deliver option mismatches apart from state drift ([#354](https://github.com/mnzsss/ivar/pull/354))
- count forge-extended merged heads as delivered in cleanup ([#353](https://github.com/mnzsss/ivar/pull/353))
- adopt branches that exist only on origin when promoting ([#351](https://github.com/mnzsss/ivar/pull/351))
- refuse an empty deliver fingerprint as preview_required ([#352](https://github.com/mnzsss/ivar/pull/352))
- deliver replaces a remote tip the preview named ([#356](https://github.com/mnzsss/ivar/pull/356))
- record large memory review confirmations in parts ([#355](https://github.com/mnzsss/ivar/pull/355))

### Other

- Add Codex as a session provider ([#340](https://github.com/mnzsss/ivar/pull/340))

## [0.21.0](https://github.com/mnzsss/ivar/compare/v0.20.0...v0.21.0) - 2026-11-28

### Added

- add agent resume, provider preflight and problem notifier ([#329](https://github.com/mnzsss/ivar/pull/329))
- show a running agent in ivar agent status ([#326](https://github.com/mnzsss/ivar/pull/326))
- add --read-only to memory status and review ([#320](https://github.com/mnzsss/ivar/pull/320))

### Documentation

- *(readme)* Redraw the banner and show the agent running ivar ([#339](https://github.com/mnzsss/ivar/pull/339))

### Fixed

- *(deliver)* Keep the current fingerprint out of the mismatch refusal ([#333](https://github.com/mnzsss/ivar/pull/333))
- create missing catchup stamp for agent timers ([#328](https://github.com/mnzsss/ivar/pull/328))
- *(agent)* keep only Claude's final message in run output ([#324](https://github.com/mnzsss/ivar/pull/324))
- treat a search of one memory page as a read, not a followup ([#321](https://github.com/mnzsss/ivar/pull/321))
- block deliver when the branch's PR is already merged ([#319](https://github.com/mnzsss/ivar/pull/319))
- explain and fix cleanup records outside docs/memory/update ([#318](https://github.com/mnzsss/ivar/pull/318))
- report memory calls not attributed to a feature ([#317](https://github.com/mnzsss/ivar/pull/317))
- gate the release commit and drop the legacy graph suffixes ([#322](https://github.com/mnzsss/ivar/pull/322))

### Other

- a relative --body path is published as the PR body, and new PRs default to the branch name as title ([#338](https://github.com/mnzsss/ivar/pull/338))
- repo pull leaves the bare default-branch ref stale, so deliver and memory_review use an old base ([#336](https://github.com/mnzsss/ivar/pull/336))
- Re-anchor memory pages whose anchors broke when the graph changed ([#331](https://github.com/mnzsss/ivar/pull/331))
- Add a retrieval evaluation command to ivar memory ([#332](https://github.com/mnzsss/ivar/pull/332))

## [0.20.0](https://github.com/mnzsss/ivar/compare/v0.19.0...v0.20.0) - 2026-11-16

### Added

- add --keep-conflicts, --continue and --abort to feature rebase ([#308](https://github.com/mnzsss/ivar/pull/308))
- add --no-plan waiver to feature deliver ([#310](https://github.com/mnzsss/ivar/pull/310))
- confirm memory review from the cli ([#296](https://github.com/mnzsss/ivar/pull/296))
- authenticate MCP servers through a client ID metadata document ([#290](https://github.com/mnzsss/ivar/pull/290))
- run manual agent runs in the background ([#289](https://github.com/mnzsss/ivar/pull/289))
- sync the hall when a discovery session ends ([#285](https://github.com/mnzsss/ivar/pull/285))
- resolve hall rebase conflicts with an embedded agent ([#287](https://github.com/mnzsss/ivar/pull/287))
- sync the hall after cleanup, agent run and skill sync ([#286](https://github.com/mnzsss/ivar/pull/286))
- show a blocked hall sync in doctor and session brief ([#284](https://github.com/mnzsss/ivar/pull/284))
- add ivar hall sync to commit and push pending hall changes ([#283](https://github.com/mnzsss/ivar/pull/283))

### Fixed

- block stale base in deliver preview, lease own rebased push ([#307](https://github.com/mnzsss/ivar/pull/307))
- scope memory review stale pages to the feature diff ([#309](https://github.com/mnzsss/ivar/pull/309))
- guard names the connect command after promote denial ([#306](https://github.com/mnzsss/ivar/pull/306))
- read agent logs after a task moves to done ([#300](https://github.com/mnzsss/ivar/pull/300))
- accept markdown-wrapped BLOCKED/FAILED agent outcome lines ([#299](https://github.com/mnzsss/ivar/pull/299))
- serialize host agent runs per tool ([#295](https://github.com/mnzsss/ivar/pull/295))
- accept a folder of skills in skill add --path ([#292](https://github.com/mnzsss/ivar/pull/292))
- count only memory searches as followup misses ([#291](https://github.com/mnzsss/ivar/pull/291))
- report unsupported platform for agents off Linux ([#288](https://github.com/mnzsss/ivar/pull/288))
- let memory_review and page tools take an explicit feature ([#281](https://github.com/mnzsss/ivar/pull/281))

## [0.19.0](https://github.com/mnzsss/ivar/compare/v0.18.0...v0.19.0) - 2026-11-10

### Added

- add automation checkpoint to feature cleanup ([#277](https://github.com/mnzsss/ivar/pull/277))
- warn when a claude host agent cannot write /tmp ([#278](https://github.com/mnzsss/ivar/pull/278))
- update ivar-agent skill for live signals and removal ([#276](https://github.com/mnzsss/ivar/pull/276))
- ship the ivar-automate skill and reference agent ([#274](https://github.com/mnzsss/ivar/pull/274))
- check approved scripts before launching an agent ([#273](https://github.com/mnzsss/ivar/pull/273))
- add ivar plan lint and packet brief for task packets ([#267](https://github.com/mnzsss/ivar/pull/267))
- classify orphan worktrees in doctor and add --fix ([#268](https://github.com/mnzsss/ivar/pull/268))
- flag dead ivar:product-docs and ivar:updates regions in doctor ([#266](https://github.com/mnzsss/ivar/pull/266))
- export TMP and TEMP in host agent runs ([#262](https://github.com/mnzsss/ivar/pull/262))
- add script execution approvals ([#257](https://github.com/mnzsss/ivar/pull/257))
- *(automation)* report existing automations with state and retirable mark ([#259](https://github.com/mnzsss/ivar/pull/259))
- record automation decisions and suppress declined candidates ([#258](https://github.com/mnzsss/ivar/pull/258))
- add ivar automation scan for recurring requests ([#256](https://github.com/mnzsss/ivar/pull/256))
- add hall scripts folders and list them in the brief ([#254](https://github.com/mnzsss/ivar/pull/254))
- record request fingerprints in memory.db ([#253](https://github.com/mnzsss/ivar/pull/253))
- add one-shot Agent Tasks with at: ([#255](https://github.com/mnzsss/ivar/pull/255))
- record BLOCKED/FAILED declared by agent run output ([#247](https://github.com/mnzsss/ivar/pull/247))
- add memory handoffs and messages ([#238](https://github.com/mnzsss/ivar/pull/238))
- require a memory review before delivery ([#237](https://github.com/mnzsss/ivar/pull/237))
- link hall memory to the code graph ([#234](https://github.com/mnzsss/ivar/pull/234))
- *(agent)* pass a literal env to host agents and warn on /proc writes ([#233](https://github.com/mnzsss/ivar/pull/233))
- *(agent)* let host agents write to listed paths ([#232](https://github.com/mnzsss/ivar/pull/232))
- consolidate conversations into session memory pages ([#231](https://github.com/mnzsss/ivar/pull/231))
- send telegram run notifications as an html card ([#229](https://github.com/mnzsss/ivar/pull/229))
- serve memory over the ivar MCP server ([#230](https://github.com/mnzsss/ivar/pull/230))
- notify agent runs on telegram ([#228](https://github.com/mnzsss/ivar/pull/228))
- index memory pages and query them ([#227](https://github.com/mnzsss/ivar/pull/227))
- record delivery events and sweep expired session memory ([#226](https://github.com/mnzsss/ivar/pull/226))
- authenticate slack mcp through claude code's partner app ([#225](https://github.com/mnzsss/ivar/pull/225))
- pull a stale default branch before reading it ([#224](https://github.com/mnzsss/ivar/pull/224))
- capture session events into hall memory ([#223](https://github.com/mnzsss/ivar/pull/223))
- add global -C <dir> option to run from another directory ([#220](https://github.com/mnzsss/ivar/pull/220))
- split the hall graph and memory databases ([#222](https://github.com/mnzsss/ivar/pull/222))

### Changed

- prefilter edge ids in graph callers query ([#217](https://github.com/mnzsss/ivar/pull/217))

### Fixed

- keep /ivar-connect in the current T3 thread ([#280](https://github.com/mnzsss/ivar/pull/280))
- stop false cleanup drift and point agents to memory_query ([#272](https://github.com/mnzsss/ivar/pull/272))
- keep agent timers working on the boot catchup ([#271](https://github.com/mnzsss/ivar/pull/271))
- record oauth requirement after mcp auth succeeds ([#265](https://github.com/mnzsss/ivar/pull/265))
- allow cleanup of reviewed hall-only features ([#264](https://github.com/mnzsss/ivar/pull/264))
- count memory_usage queries in analysis_without_query gap ([#263](https://github.com/mnzsss/ivar/pull/263))
- remove read-only worktrees and report unregistered checkouts ([#252](https://github.com/mnzsss/ivar/pull/252))
- skip empty legacy docs dirs and make doctor mv safe ([#251](https://github.com/mnzsss/ivar/pull/251))
- read handoff queues from a pre-schema-5 memory.db ([#239](https://github.com/mnzsss/ivar/pull/239))
- use unix commands in hall hints when hall is not git ([#236](https://github.com/mnzsss/ivar/pull/236))
- accept wave 0 in execute checkpoint and validate against plan ([#221](https://github.com/mnzsss/ivar/pull/221))

## [0.18.0](https://github.com/mnzsss/ivar/compare/v0.17.2...v0.18.0) - 2026-10-29

### Added

- add catchup for missed agent schedules ([#214](https://github.com/mnzsss/ivar/pull/214))
- report weak graph_explore matches as an honest miss ([#212](https://github.com/mnzsss/ivar/pull/212))
- add --git and --origin flags to ivar init ([#207](https://github.com/mnzsss/ivar/pull/207))
- report the indexed commit and staleness in MCP graph answers ([#205](https://github.com/mnzsss/ivar/pull/205))

### Documentation

- fix on-disk format versions and add drift test ([#208](https://github.com/mnzsss/ivar/pull/208))

### Fixed

- keep graph path queries in their repo and flag unindexed hall dirs ([#211](https://github.com/mnzsss/ivar/pull/211))
- reject --compact on verbs outside graph ([#209](https://github.com/mnzsss/ivar/pull/209))
- prioritize requested source over callers in graph_explore budget ([#210](https://github.com/mnzsss/ivar/pull/210))
- resolve explicit worktree paths in graph_explore to their own layer ([#204](https://github.com/mnzsss/ivar/pull/204))

## [0.17.2](https://github.com/mnzsss/ivar/compare/v0.17.1...v0.17.2) - 2026-10-26

### Added

- ignore the hall-root .tmp/ scratch dir ([#201](https://github.com/mnzsss/ivar/pull/201))

### Fixed

- gate name-only callers by language and generic names ([#203](https://github.com/mnzsss/ivar/pull/203))
- treat integrated children as delivered after parent rebase ([#202](https://github.com/mnzsss/ivar/pull/202))
- page and filter the skill picker, skip existing skills ([#191](https://github.com/mnzsss/ivar/pull/191))
- copy and paste in the repo view ([#190](https://github.com/mnzsss/ivar/pull/190))
- keep repo view drag selection highlighted ([#186](https://github.com/mnzsss/ivar/pull/186))

## [0.17.1](https://github.com/mnzsss/ivar/compare/v0.17.0...v0.17.1) - 2026-10-22

### Added

- add the ivar-agent skill ([#184](https://github.com/mnzsss/ivar/pull/184))

## [0.17.0](https://github.com/mnzsss/ivar/compare/v0.16.2...v0.17.0) - 2026-10-20

### Added

- add scheduled agents ([#182](https://github.com/mnzsss/ivar/pull/182))
- select and copy text in the repo view ([#180](https://github.com/mnzsss/ivar/pull/180))
- add mcp edit/remove, stdio servers, provider default and skill toggles ([#179](https://github.com/mnzsss/ivar/pull/179))
- remove a demoted repo's worktree and flag stray promotions ([#178](https://github.com/mnzsss/ivar/pull/178))
- add t3 as a provider hosting Claude Code ([#177](https://github.com/mnzsss/ivar/pull/177))
- ship discovery as the ivar-explore skill ([#176](https://github.com/mnzsss/ivar/pull/176))
- list sessions and start one with an initial prompt ([#171](https://github.com/mnzsss/ivar/pull/171))

### Fixed

- log in to t3 MCP servers through Claude Code ([#181](https://github.com/mnzsss/ivar/pull/181))
- *(deliver)* name prefixed remote refs in preview and lease recovery ([#174](https://github.com/mnzsss/ivar/pull/174))

## [0.16.2](https://github.com/mnzsss/ivar/compare/v0.16.0...v0.16.2) - 2026-10-15

### Added

- add ivar mcp add to declare MCP servers ([#169](https://github.com/mnzsss/ivar/pull/169))

### Fixed

- skill sync follows the hall providers ([#168](https://github.com/mnzsss/ivar/pull/168))

## [0.16.0](https://github.com/mnzsss/ivar/compare/v0.15.0...v0.16.0) - 2026-10-14

### Added

- reconcile the graph with the hall and index hall paths ([#167](https://github.com/mnzsss/ivar/pull/167))
- compressed release assets and smaller builds ([#166](https://github.com/mnzsss/ivar/pull/166))
- approve hall MCP servers in claude settings ([#162](https://github.com/mnzsss/ivar/pull/162))

### Fixed

- guard target sessions, agent feedback submit and status help ([#163](https://github.com/mnzsss/ivar/pull/163))

## [0.15.0](https://github.com/mnzsss/ivar/compare/v0.14.0...v0.15.0) - 2026-10-08

### Added

- feature tree in list and cascading delete/cleanup ([#161](https://github.com/mnzsss/ivar/pull/161))
- view unpromoted repos at the feature's base ([#160](https://github.com/mnzsss/ivar/pull/160))
- deliver repo instructions to session agents ([#159](https://github.com/mnzsss/ivar/pull/159))
- rebase onto the remote base tip and select repos ([#158](https://github.com/mnzsss/ivar/pull/158))
- add ivar feedback and check every omp write target ([#145](https://github.com/mnzsss/ivar/pull/145))
- add semantic subfeature integration titles ([#144](https://github.com/mnzsss/ivar/pull/144))
- restyle cli output with tables, spinner and source snippets ([#142](https://github.com/mnzsss/ivar/pull/142))

### Documentation

- describe the read-only guard per platform ([#148](https://github.com/mnzsss/ivar/pull/148))
- describe ivar as multi-repo worktrees for coding agents ([#146](https://github.com/mnzsss/ivar/pull/146))

### Fixed

- style the deliver preview labels and show the demo in the README ([#154](https://github.com/mnzsss/ivar/pull/154))
- show the latest run receipt and align project text with the product ([#147](https://github.com/mnzsss/ivar/pull/147))

## [0.14.0](https://github.com/mnzsss/ivar/compare/v0.13.0...v0.14.0) - 2026-10-03

### Added

- orchestrate subfeatures with subagents from the parent session ([#141](https://github.com/mnzsss/ivar/pull/141))
- harden the feature and session lifecycle ([#140](https://github.com/mnzsss/ivar/pull/140))
- project repo skills into sessions ([#135](https://github.com/mnzsss/ivar/pull/135))

### Fixed

- always replace MCP credentials and scope omp tokens per hall ([#139](https://github.com/mnzsss/ivar/pull/139))
- register ivar commands through the omp extension ([#138](https://github.com/mnzsss/ivar/pull/138))
- bound compact and JSON graph MCP responses ([#137](https://github.com/mnzsss/ivar/pull/137))

### Fixed

- Bound compact and JSON graph exploration MCP responses with explicit omissions and source follow-up, while preserving complete machine-readable CLI output.

## [0.13.0](https://github.com/mnzsss/ivar/compare/v0.12.0...v0.13.0) - 2026-09-30

### Added

- add ivar upgrade and a release notice ([#134](https://github.com/mnzsss/ivar/pull/134))
- add a goal execution mode ([#133](https://github.com/mnzsss/ivar/pull/133))
- tighten graph explore precision and bound its output ([#131](https://github.com/mnzsss/ivar/pull/131))
- add opt-in install count to shell installer ([#129](https://github.com/mnzsss/ivar/pull/129))
- add ivar provider remove ([#127](https://github.com/mnzsss/ivar/pull/127))

### Fixed

- stop silent traps in the subfeature workflow ([#132](https://github.com/mnzsss/ivar/pull/132))
- normalize guard target resolution and clarify denial guidance ([#130](https://github.com/mnzsss/ivar/pull/130))

## [0.12.0](https://github.com/mnzsss/ivar/compare/v0.11.0...v0.12.0) - 2026-09-28

### Added

- add mcp status and single-consent all-providers auth ([#125](https://github.com/mnzsss/ivar/pull/125))
- keep the graph fresh with a file watcher ([#124](https://github.com/mnzsss/ivar/pull/124))
- *(graph)* index all git-tracked text files and unify retrieval ([#122](https://github.com/mnzsss/ivar/pull/122))
- prevent AI attribution in deliveries ([#121](https://github.com/mnzsss/ivar/pull/121))
- let sessions write the hall root outside .ivar ([#120](https://github.com/mnzsss/ivar/pull/120))
- *(deliver)* select repos with --only ([#119](https://github.com/mnzsss/ivar/pull/119))

### Fixed

- *(graph)* reindex dirty worktrees on the index fast path ([#123](https://github.com/mnzsss/ivar/pull/123))
- *(graph)* report real graph misses ([#117](https://github.com/mnzsss/ivar/pull/117))
- *(deliver)* Update pull requests idempotently ([#115](https://github.com/mnzsss/ivar/pull/115))

### Other

- Add ivar repo view: one shell per repo on its default branch ([#118](https://github.com/mnzsss/ivar/pull/118))

## [0.11.0](https://github.com/mnzsss/ivar/compare/v0.10.0...v0.11.0) - 2026-09-21

### Added

- *(graph)* report graph misses ([#113](https://github.com/mnzsss/ivar/pull/113))
- report the installed version and warn when another ivar wins ([#106](https://github.com/mnzsss/ivar/pull/106))
- *(graph)* report query usage in graph stats ([#103](https://github.com/mnzsss/ivar/pull/103))
- add review comments and worktree paths ([#102](https://github.com/mnzsss/ivar/pull/102))
- ship multi-file skills with plan and execute templates ([#99](https://github.com/mnzsss/ivar/pull/99))

### Changed

- [**breaking**] fix and lock the crate's lint debt ([#112](https://github.com/mnzsss/ivar/pull/112))

### Fixed

- *(repo)* Remove guarded worktrees and purge the graph on repo remove ([#110](https://github.com/mnzsss/ivar/pull/110))
- *(session)* a detached session launches the provider ivar would have launched ([#105](https://github.com/mnzsss/ivar/pull/105))
- allow canonical hall source writes ([#104](https://github.com/mnzsss/ivar/pull/104))
- treat squash-merged branches as delivered ([#101](https://github.com/mnzsss/ivar/pull/101))
- copy symlinks correctly when adding skills ([#100](https://github.com/mnzsss/ivar/pull/100))
- Unblock feature teardown, plan progress, and non-tty session start ([#97](https://github.com/mnzsss/ivar/pull/97))

### Other

- Resolve feature worktrees via git and report orphans ([#114](https://github.com/mnzsss/ivar/pull/114))
- Remove the friction from the gated feature flow ([#109](https://github.com/mnzsss/ivar/pull/109))
- Publish versioned manifest schemas ([#108](https://github.com/mnzsss/ivar/pull/108))
- Give every session a scratch directory ([#107](https://github.com/mnzsss/ivar/pull/107))

## [0.10.0](https://github.com/mnzsss/ivar/compare/v0.9.1...v0.10.0) - 2026-09-14

### Added

- add codebase graph ([#92](https://github.com/mnzsss/ivar/pull/92))
- *(repo)* Add repository creation ([#96](https://github.com/mnzsss/ivar/pull/96))
- *(execute)* harden execution and integration lifecycle ([#94](https://github.com/mnzsss/ivar/pull/94))

### Fixed

- *(execute)* keep plan fingerprints consistent ([#95](https://github.com/mnzsss/ivar/pull/95))
- *(session,feature)* address audit findings for Landlock rules and list scaling ([#90](https://github.com/mnzsss/ivar/pull/90))

## [0.9.1](https://github.com/mnzsss/ivar/compare/v0.9.0...v0.9.1) - 2026-09-08

### Added

- guided wave execution skill and shipped skill reconciler ([#89](https://github.com/mnzsss/ivar/pull/89))
- *(cli)* interactive feature selection and batch execution for omitted positionals ([#88](https://github.com/mnzsss/ivar/pull/88))
- *(session)* kernel-enforced write guard via Landlock LSM ([#87](https://github.com/mnzsss/ivar/pull/87))

### Fixed

- *(skill)* Make status and remove act on the paths sync writes ([#85](https://github.com/mnzsss/ivar/pull/85))
- authorise structured writes by their target's session ([#83](https://github.com/mnzsss/ivar/pull/83))

## [0.9.0](https://github.com/mnzsss/ivar/compare/v0.8.0...v0.9.0) - 2026-09-06

### Added

- move working documents into the feature directory ([#81](https://github.com/mnzsss/ivar/pull/81))
- open the generated workspace in the editor ([#80](https://github.com/mnzsss/ivar/pull/80))
- complete feature names in OMP and generate multi-root workspaces ([#79](https://github.com/mnzsss/ivar/pull/79))
- route omp through Ivar's OAuth flow ([#78](https://github.com/mnzsss/ivar/pull/78))
- add OMP profile command bridge ([#76](https://github.com/mnzsss/ivar/pull/76))
- task packets carry literal code, not descriptions of it ([#74](https://github.com/mnzsss/ivar/pull/74))
- packets declare the blast radius they must defend ([#73](https://github.com/mnzsss/ivar/pull/73))
- support draft pull requests in deliver ([#72](https://github.com/mnzsss/ivar/pull/72))
- *(session)* refuse commits on a default branch ([#69](https://github.com/mnzsss/ivar/pull/69))
- *(deliver)* configure pull request metadata ([#68](https://github.com/mnzsss/ivar/pull/68))
- *(mcp)* Persist OAuth client secrets locally for OpenCode ([#65](https://github.com/mnzsss/ivar/pull/65))

### Changed

- *(mcp)* [**breaking**] close the transport vocabulary and publish a manifest schema ([#77](https://github.com/mnzsss/ivar/pull/77))

### Documentation

- *(commands)* mark waves complete in the plan, drop the run receipt lifecycle ([#67](https://github.com/mnzsss/ivar/pull/67))

### Fixed

- *(test)* Wait for editor marker file to have content ([#82](https://github.com/mnzsss/ivar/pull/82))
- enforce the invariants ivar documents ([#75](https://github.com/mnzsss/ivar/pull/75))
- *(mcp)* send the client secret on a fresh Figma registration ([#71](https://github.com/mnzsss/ivar/pull/71))
- *(mcp)* correct PKCE challenge derivation in Figma OAuth flow ([#70](https://github.com/mnzsss/ivar/pull/70))

### Added

- *(providers)* Add OMP (Oh My Pi) harness provider support with native commands, skills, `mcp.json` auth lifecycle rendering, pre-tool guard hooks, and profile-scoped OAuth broker integration ([#65](https://github.com/mnzsss/ivar/pull/65))
- *(architecture)* Provider-first facade boundary in `src/providers` unifying launch contracts, MCP configs, managed artifacts, guard outcomes, and credential adapters across Claude Code, OpenCode, and OMP
- *(sync)* Shared multi-provider instruction reconciliation with joint `AGENTS.md` ownership between OpenCode and OMP

## [0.8.0](https://github.com/mnzsss/ivar/compare/v0.7.0...v0.8.0) - 2026-08-31

### Added

- *(deliver)* land root features on default branches ([#63](https://github.com/mnzsss/ivar/pull/63))
- *(discovery)* add committed discovery docs ([#64](https://github.com/mnzsss/ivar/pull/64))
- one `/ivar-connect`, and a smaller shipped binary ([#62](https://github.com/mnzsss/ivar/pull/62))
- *(session)* session env contract, guard, and harness config ([#58](https://github.com/mnzsss/ivar/pull/58))

### Changed

- *(commands)* Run the plan review on the harness's small model ([#61](https://github.com/mnzsss/ivar/pull/61))

### Fixed

- *(harness)* Emit Claude Code hooks in the matcher/hooks shape ([#60](https://github.com/mnzsss/ivar/pull/60))
- *(commands)* make /ivar-session-connect feature-only and imperative ([#56](https://github.com/mnzsss/ivar/pull/56))

### Other

- remove feature review subcommand (VSCode workspace) ([#59](https://github.com/mnzsss/ivar/pull/59))

## [0.7.0](https://github.com/mnzsss/ivar/compare/v0.6.2...v0.7.0) - 2026-08-29

### Added

- *(feature)* add `ivar feature cleanup` with approval-gated teardown ([#55](https://github.com/mnzsss/ivar/pull/55))
- *(feature)* ivar feature rename ([#54](https://github.com/mnzsss/ivar/pull/54))
- *(skill)* add a personal, gitignored skills root ([#52](https://github.com/mnzsss/ivar/pull/52))
- *(plan)* implement wave-based execution planning ([#53](https://github.com/mnzsss/ivar/pull/53))

### Fixed

- *(commands)* preserve session working directory context ([#50](https://github.com/mnzsss/ivar/pull/50))

## [0.6.2](https://github.com/mnzsss/ivar/compare/v0.6.1...v0.6.2) - 2026-08-27

### Added

- *(hall)* append 'For AI Agents' directive block to HALL.md ([#48](https://github.com/mnzsss/ivar/pull/48))

## [0.6.1](https://github.com/mnzsss/ivar/compare/v0.6.0...v0.6.1) - 2026-08-27

### Fixed

- *(harness)* Consume $ARGUMENTS in every command that declares one ([#46](https://github.com/mnzsss/ivar/pull/46))

## [0.6.0](https://github.com/mnzsss/ivar/compare/v0.5.0...v0.6.0) - 2026-08-26

### Changed

- *(mcp)* [**breaking**] hall-qualified MCP server names at every provider boundary ([#44](https://github.com/mnzsss/ivar/pull/44))

## [0.5.0](https://github.com/mnzsss/ivar/compare/v0.4.0...v0.5.0) - 2026-08-26

### Added

- *(mcp)* authenticate the hall's declared MCP servers per name ([#43](https://github.com/mnzsss/ivar/pull/43))
- *(harness)* Review a feature or pull request on two axes ([#40](https://github.com/mnzsss/ivar/pull/40))

### Fixed

- *(harness)* Stop the review when the harness has no subagent ([#41](https://github.com/mnzsss/ivar/pull/41))

## [0.4.0](https://github.com/mnzsss/ivar/compare/v0.3.0...v0.4.0) - 2026-08-25

### Added

- *(plan)* Make SPDD's upstream gates optional by absence ([#39](https://github.com/mnzsss/ivar/pull/39))

### Changed

- *(lib)* [**breaking**] Drop `action` and `cli` from the public API

### Documentation

- *(readme)* Refresh ivar repository landing page ([#37](https://github.com/mnzsss/ivar/pull/37))

### Fixed

- *(doctor)* report orphaned in-flight run receipts ([#36](https://github.com/mnzsss/ivar/pull/36))

## [0.3.0](https://github.com/mnzsss/ivar/compare/v0.2.1...v0.3.0) - 2026-08-22

### Added

- *(execute)* adopt provider-native run receipts ([#34](https://github.com/mnzsss/ivar/pull/34))

## [0.2.1](https://github.com/mnzsss/ivar/compare/v0.2.0...v0.2.1) - 2026-08-19

### Documentation

- *(harness)* Align the shipped commands with what the CLI does
- *(cli)* Say what session stop and prune actually do
- add a trademark policy ([#32](https://github.com/mnzsss/ivar/pull/32))

### Fixed

- *(plan)* Prefix scaffolded write_contract paths with the repo name
- *(feature)* Match promote's behaviour to its documented contract

## [0.2.0](https://github.com/mnzsss/ivar/compare/v0.1.0...v0.2.0) - 2026-08-18

### Added

- *(repo)* Resolve duplicate-only diverged branches with repo pull --resolve
- *(repo)* Add --diagnose to repo pull for diverged branches

### Other

- ivar-run-domain-cutover ([#28](https://github.com/mnzsss/ivar/pull/28))

## [0.1.0](https://github.com/mnzsss/ivar/compare/v0.0.0...v0.1.0) - 2026-08-18

### Added

- *(install)* Point the installer at the published releases

### Documentation

- Document AUR installation and the post-release pipeline

### Fixed

- *(release)* Ship the asset layout the install script fetches

## [0.0.0](https://github.com/mnzsss/ivar/releases/tag/v0.0.0) - 2026-08-18

### Added

- *(install)* add canonical POSIX-sh installer with offline harness
- *(execute)* scope completion evidence to the current plan revision
- *(execute)* adopt a complete revised graph via stable-id replan merge
- *(execute)* carry session provider into preparation
- *(execute)* resolve provider from caller session
- *(execute)* persist workstream targeting in plans
- *(deliver)* deliver only verified feature roots
- *(feature)* integrate nested leaves into parents
- *(feature)* observe protected pull request merges
- *(git)* stage verified local integrations
- *(feature)* guard partial integration per promotion
- *(feature)* expose and reparent nested subfeature trees
- *(feature)* derive nested tree health
- *(action)* run confirmed integration checks
- *(manifest)* configure verified integration
- *(feature)* persist nested lifecycle evidence
- *(feature)* model nested integration evidence
- *(feature)* Make every verb read the base ([#13](https://github.com/mnzsss/ivar/pull/13))
- *(execute)* Earn done by producing something
- *(git)* Read HEAD and the paths a commit range changed
- *(progress)* Say which repo a fetch is waiting on
- *(relations)* add guided repository context workflow
- *(session)* derive instructions from HALL.md
- *(actions)* maintain hall instruction topology
- *(config)* reconcile canonical hall instructions
- *(session)* continue a job across providers
- *(execute)* Audit the write contract against the worktrees
- *(git)* Report which paths in a worktree changed
- *(execution)* Derive board status from its workstreams
- *(execute)* Journal that a harness cannot ask before it launches
- *(proc)* Feed a streamed child on stdin
- *(harness)* Materialise the per-session write guard
- *(harness)* Add the headless execute command and stream parsing
- *(execute)* Render an executor's prompt from the plan
- *(execute)* Choose provider, model and agent from the graph
- *(proc)* Add a streaming spawn for line-protocol children
- *(session)* Start a discovery session when no feature is named
- *(feature)* let create name a branch its feature name cannot spell
- *(promote)* adopt a branch that already exists
- *(setup)* complete the setup-script environment contract
- *(deliver)* gate delivery on the plan approval gate
- *(doctor)* diagnose workflow command drift
- *(commands)* bootstrap workflows during setup
- *(sync)* materialise official workflow commands
- *(commands)* reconcile managed workflow files
- *(commands)* embed official workflows
- *(commands)* add provider command paths
- *(migrate)* Add the `ivar migrate` verb the error text already promised
- *(color)* Apply the colour decision to failures and warnings
- *(proc)* wire port discovery into session connect
- *(closing)* port discovery via /proc, lazygit view-dir test, drop unused deps
- *(plan)* refuse plan approve execution-graph, naming the execute path
- *(verbs)* implement repo setup/upstream, feature prune, plan status, provider add
- *(session)* implement stop, prune, and relay as a verb
- *(deliver)* restore PR creation with part-of sibling linking
- *(execute)* implement approve, tick, guard-check, reply
- *(skill)* implement sync, add, update, remove, detach, status, doctor
- *(git)* clone with auth via the credential helper and test the cascade
- *(git)* add GitHub auth cascade and credential helper
- *(skill)* add skill domain, sync planner, and golden vectors
- *(cli)* declare full v1 surface — all ~20 new CLI variants wired to stub actions
- *(store)* wire v1→v2 board migration into execution board store
- *(ivar-gaps)* implement remaining bifrost gaps ([#1](https://github.com/mnzsss/ivar/pull/1))
- *(hall)* implement status, doctor, cleanup, and provider list
- *(skill)* list and create hall skills
- *(plan)* scaffold, list, and show SPDD artifacts
- *(session)* view dir, harness spawn, and master-detail TUI
- *(feature)* implement create, list, promote, demote, status
- *(feature)* add domain types and store persistence
- *(repo)* implement list, add, remove, pull subcommands
- *(manifest)* add with_repo_added and with_repo_removed mutation helpers
- *(git)* add fetch and list_branches to Git trait
- Implement ivar sync
- *(store)* Add the setup-script receipt, and move the .gitignore writer here
- *(harness)* Keep an ivar-managed block in each harness's instruction file
- *(git)* Add the git module — git2 for reads, the binary for mutations
- *(infra)* Add the subprocess boundary
- Implement the hall data layer and ivar init

### Fixed

- *(execute)* reapprove invalidated graph gates
- *(harness)* scope the OpenCode guard to direct mutation tools
- *(harness)* export the OpenCode guard plugin as a function
- *(harness)* pin the OpenCode executor to its session view dir
- *(infra)* keep a spawned child's PWD in step with its cwd
- *(git)* name the config commands when git has no identity
- *(feature)* validate every repo before promoting any parent
- *(infra)* drain a streamed child's stderr while reading its stdout
- *(feature)* report the pull request url on a missing merge commit
- *(execute)* rewrite targeting only at canonical headings
- *(execute)* persist plan-authored selectors to the board
- *(execute)* complete session provider targeting
- *(execute)* launch the session-selected provider
- *(feature)* round-trip integration state in previews
- *(feature)* classify integrated close outcome
- *(store)* support versioned migration baselines
- *(release)* publish only merged release prs
- *(execute)* Say why a tick could not launch anything
- *(execute)* Hand the executor the whole operation entry
- *(execute)* Refuse a graph the plan cannot back before it is approved
- *(plan)* Tell plan authors the shape the executor parses
- *(execute)* Say when a tick blocked every workstream it found
- *(execute)* Audit a run against the commit it started from
- *(deliver)* Ask the remote whether the work is pushed
- *(git)* Record a push git will not record itself
- *(deliver)* Keep the PR urls the sibling pass reads
- *(deliver)* Ask gh for a PR url the way gh gives it
- *(git)* Give a hall's bare clone remote-tracking refs
- *(git)* Answer the operation git appends to a credential helper
- *(feature)* Reclaim the prefix dir a slashed branch leaves behind
- *(term)* Fall back when a pty answers zero columns
- *(relations)* surface executor instruction warnings
- *(clippy)* satisfy the -D warnings gate
- *(tui)* Scroll with the wheel, and let a dead shell be left
- *(sync)* Lift the read-only guard while a setup script runs
- *(fs)* Restore only the owner write bit when lifting a read-only guard
- *(tui)* Size and resize the shell to the panel it draws in
- *(tui)* Render the shell's colours, and mark a shell that has exited
- *(tui)* Move the navigation prefix off Ctrl+B and make it configurable
- *(tui)* Send the editing keys and control chords a shell needs
- *(tui)* Keep the terminal emulator's state across feeds
- *(tui)* Unfreeze the feature view when a shell falls silent
- *(plan)* accept a plan path projected through a session view dir
- *(execute)* Compare a changed path in the shape a contract names
- *(harness)* Leave no permission prompt nobody can answer
- *(execute)* Give the executor the operation, not its name
- *(execute)* Let a finished wave hand the board to the next tick
- *(harness)* Parse the OpenCode event shape 1.18.16 emits
- *(harness)* Invoke opencode with flags it accepts and a prompt on stdin
- *(execute)* Make tick launch the provider it only pretended to
- *(session)* Give the agent a real .claude dir it actually reads
- *(tests)* Pass session start's feature as a positional
- *(tests)* give the outside-a-hall test a cwd outside a hall
- *(lint)* clear the clippy gate across the v1 surface
- *(git)* remove stale debt comment claiming infra::github does not exist
- *(board)* complete execution board v2 schema bump

### Other

- *(gitignore)* Ignore local agent settings
- *(conduct)* Fix the reporting paragraph and update the address
- *(cargo)* Correct the claim that the crates.io name is reserved
- *(security)* Add a security policy
- *(install)* Document install paths that work today
- *(license)* Consolidate the dual licence into Apache-2.0
- *(execute)* correct the replan merge doc to describe the refusal
- *(cli)* pin replan's expanded input contract
- *(execute)* protect completed workstreams from accidental removal
- *(execute)* extract graph resolution into a shared resolver
- *(feature)* canonicalise the worktree the shell reports back
- *(plan)* restore the drift clause on the fingerprint helper
- *(cli)* name the prepare args for their verb
- *(architecture)* refuse a unit test that compiles nowhere
- *(store)* move the facade tests onto their owners
- *(action)* share the hall and session fixtures
- *(action)* share the worktree environment core
- *(feature)* split integrate into orchestration and plumbing
- *(execute)* move wave planning beside the launcher
- *(action)* let pull own the smart fetch sweep
- *(execute)* let plan_ops own the operation parser
- *(plan)* give the facade the shared artifact helpers
- *(git)* route the captured reads through run
- *(infra)* give the streaming runner its own module
- *(domain)* move the write contract out of the board
- *(tui)* give the scrollback decoder its own module
- *(feature)* collapse the checks lookup and the blocker walk
- *(feature)* drop suppressions that outlived their reason
- *(domain)* compile the integration invariants
- *(execute)* track rewritten plan blocks with a flag
- *(contributing)* drop the Signed-off-by requirement
- *(feature)* fmt nested integration
- *(feature)* polish nested integration acceptance
- *(feature)* cover nested subfeature integration
- *(workflow)* automate nested subfeature coordination
- *(execute)* Ask who runs what before the board is prepared
- simplify session canonical read and sync label
- *(relations)* cover canonical context lifecycle
- apply rustfmt to instruction topology code
- *(layout)* distinguish hall instructions from aliases
- *(tui)* Name what capturing the mouse costs
- Scope the read-only guarantee to the worktree root
- make the lenient path resolution and write check explicit
- teach the workflows the session plan path and continuation
- State what the execution guard cannot see
- *(execute,harness)* split tick and guard into focused modules
- *(unit)* relocate tests from modules added on main
- *(test)* reflow relocated action test modules
- *(architecture)* map the split tree, test layout, and retained exceptions
- *(tui)* separate the concrete PTY adapter from the generic driver
- *(harness)* isolate MCP config materialisation
- *(harness)* separate the shipped-command catalog from reconciliation
- *(infra)* extract Linux port attribution from subprocess execution
- *(infra)* split filesystem capabilities into io, symlink, guard
- *(action)* split delivery into repos, preview, and pull requests
- *(action)* split sync internals behind one verb
- *(action)* split hall verbs into one file per command
- *(git,store)* extract focused error submodules
- *(store)* split manifest into model, persistence, and error
- *(domain)* split feature domain by concept behind a facade
- *(architecture)* enforce centralized test layout and relocated layering
- *(unit)* relocate action test modules under tests/unit
- *(unit)* relocate foundation test modules under tests/unit
- *(support)* centralize unit and integration scaffolding under tests/support
- *(execute)* Describe the graph schema the parser accepts
- *(execute)* Extract the plan's Operations parser
- *(session)* Say how a discovery session is created
- *(session)* Cover discovery start, conversion and the relay refusal
- *(session)* allow indexing in the hook tests
- *(cli)* convert args to inputs by exhaustive destructuring
- *(commands)* simplify slash-name assertion
- *(commands)* name each workflow's slash command
- *(commands)* simplify command reconciliation
- *(commands)* complete workflow bootstrap coverage
- *(commands)* document shipped workflow ownership
- Add concepts, getting started, guides and the glossary
- *(reference)* Generate the command reference from clap
- *(cargo)* Replace two stale rationales with what is actually true
- *(deps)* drop six unused dependencies and dead github_auth_url
- *(board)* cover WriteContract, seq, event_id, and provider fields
- order skill module declarations
- deduplicate worktree-state counting and drop dead driver helpers
- apply rustfmt
- simplify session loop, pull outcome, and doctor probing
- Add the Rust crate skeleton, toolchain pin and lint policy
- Add the offline pull-request gate and the release workflow
- Record the stack decision, architecture and format contracts
- Add the README, licences and contribution rules
- Initial commit
