# Global skills

A global skill belongs to you, not to a hall. Chosen agents can read it in every folder on this machine. The commands are the hall skill commands ([skills](skills.md)) with `-g` or `--global`:

```sh
ivar skill create -g prepare-release-notes --description "Draft release notes from merged changes"
ivar skill add -g acme/skills --path skills/rust-review
ivar skill list -g
```

There is nothing to prepare first. Bringing a skill from GitHub uses the login ivar always uses, even for a public repository ([authenticate before either path](../getting-started.md#before-either-path-authenticate)).

## Choosing the agents

Each agent reads one folder in your home. ivar puts a link there for each global skill.

| Provider | Folder |
| -- | -- |
| `claude-code`, `t3` | `~/.claude/skills/` |
| `codex` | `~/.agents/skills/` |
| `opencode` | `~/.config/opencode/skills/` |
| `omp` | `~/.omp/agent/skills/` |

Only Claude Code receives skills until you name every agent you want: `ivar init -g --provider claude-code --provider codex`. This list replaces the previous one; an agent left out loses its links. ivar changes only links it made. If an agent already has a skill you put there by hand with the same name, that agent keeps yours and the command warns.

## Global instructions

Write the rules you want in every project in `~/.ivar/global/repo/instructions/AGENTS.md`, then run `ivar init -g` or `ivar skill sync -g`. Either one puts a link to that file where each chosen agent reads its own instructions, and takes it away from an agent you left out or when you delete the file.

| Provider | Link |
| -- | -- |
| `claude-code`, `t3` | `~/.claude/CLAUDE.md` |
| `codex` | `~/.codex/AGENTS.md` |
| `opencode` | `~/.config/opencode/AGENTS.md` |
| `omp` | `~/.omp/agent/AGENTS.md` |

When `CLAUDE_CONFIG_DIR` or `CODEX_HOME` holds an absolute path, ivar also puts the link in that folder (`$CLAUDE_CONFIG_DIR/CLAUDE.md`, `$CODEX_HOME/AGENTS.md`) and keeps the one in the home folder. ivar sees only the variables of the terminal it runs in: run `ivar skill sync -g` once with each folder you use, including after you delete the file or leave an agent out. Skill links do not follow these variables.

Codex reads `AGENTS.override.md` instead of `AGENTS.md` when both are in its folder. ivar still links `AGENTS.md`, warns and exits with 1 until you move or remove the override.

Once a repository is linked ([sharing](#sharing-them-between-your-machines)), `ivar skill sync -g` sends and receives the file with your skills, its deletion included, with no commit of yours. Nothing else in `instructions/` travels. A `.gitignore` that names the file, before it was ever sent, keeps it on this machine, as does making it a link, which is never sent.

That holds only while no other machine sends instructions. Once one does, a sync here stops, and no skill is received or sent, when the file is ignored and its text differs, or when it is a link. To have rules of its own on one machine and go on syncing its skills, move the file out of `instructions/` and put the rules in a file of your own where the agent reads them, such as `~/.claude/CLAUDE.md`, in place of any link ivar made there. If the file was synced before, moving it out removes it from every machine: copy your text, then run `git -C ~/.ivar/global/repo checkout -- instructions/AGENTS.md` instead. The shared instructions then arrive, your file [stays in place of the link](#a-file-of-your-own), and the command warns and exits with 1.

Without the file nothing happens. An `AGENTS.md` at the root of `~/.ivar/global/repo/` documents that repository and does not count.

### A file of your own

A file of your own already at one of these places stays, as does a link of yours to somewhere outside `~/.ivar/global/`: the command links the other agents, warns and exits with 1. To adopt the file, copy its text into `instructions/AGENTS.md`, move or remove it, then run `ivar skill sync -g`. A link into `~/.ivar/global/` is replaced by the link to the instructions. Without the instructions it stays as it is. A file installed by an active [harness profile](global-harness-profile.md) also stays. If the instructions or the active profile cannot be read, every link stays as it is and the command says why. `ivar skill doctor -g` names what is missing or in the way.

A harness profile with instructions cannot be previewed, applied or imported over the link to the global instructions. See [global instructions and profiles](global-harness-profile.md#global-instructions-and-profiles).

## Day to day

| To | Run |
| -- | -- |
| write a skill | `ivar skill create -g <id> --description "..."` |
| bring one from GitHub | `ivar skill add -g <owner>/<repo>` |
| bring the newest versions from GitHub | `ivar skill update -g` |
| edit one that came from GitHub | `ivar skill detach -g <id>`, then edit it |
| turn one off, or on again, on this machine | `ivar skill disable -g <id>`, `ivar skill enable -g <id>` |
| delete one | `ivar skill remove -g <id>` |
| see what you have | `ivar skill list -g`, `ivar skill status -g` |
| find out what is wrong | `ivar skill doctor -g` |

An agent already running may need a new conversation to see a change. Without `-g`, a command that changes something acts on the hall you are in. If only one global skill has that name, ivar shows the command with `-g`. Outside a hall it fails and suggests `--global`. `list`, `status` and `doctor` show global skills in every folder. In a hall they appear beside hall skills, with a warning when both have the same name; each agent has its own rule for choosing.

## Versions

A skill you wrote is the folder `~/.ivar/global/repo/skills/<id>/`. Editing it there or through an agent link edits the same files. A GitHub skill is a small file there with its repository, folder and exact version. Its content is downloaded separately and never enters your repository. Every machine uses the same version until someone runs `ivar skill update -g`.

If you chose skills by category ([installing by category](skills.md#installing-by-category)), `update -g` also brings skills newly added to those categories. A skill you removed can return this way; `ivar skill disable -g <id>` keeps it away from agents.

A downloaded skill that you edited stays in use: `update -g` does not overwrite it, `remove -g` refuses it, and `ivar skill status -g` shows `changed on this machine`. `ivar skill detach -g <id>` keeps your edits and makes the skill yours, no longer following GitHub. `ivar skill doctor -g` says what to delete to discard those edits.

## Sharing them between your machines

Any git repository you can write to works, empty or not:

```sh
ivar init -g --origin git@github.com:me/skills.git
ivar skill sync -g
```

A sync that stops, for any reason, leaves nothing of yours in the history the next one sends: its commits are taken off the branch, and your files stay as they are.

`init` only connects it. `sync` is the only command that exchanges skills with the repository: it receives what other machines sent, downloads missing content, updates agents, and sends your changes. Use the same two commands on each machine. `ivar skill status -g` shows what still needs sending. ivar only reads and writes `skills/` and `instructions/AGENTS.md` in this repository.

A skill removed on one machine leaves the others at their next sync. A downloaded skill edited on another machine stays until you decide. Chosen agents and disabled skills belong only to this machine.

What git ignores, any file named `.env` and a skill that is itself a git repository are not sent. List other private files, such as `.env.local`, in a `.gitignore` inside the skill. When somebody committed a `.env` by hand it arrives like any file, and sync stops instead of replacing one you filled in: move yours somewhere else and sync again, and the new one arrives. It also stops when a skill arrives with the name of a folder that is a git repository here: rename one of the two. A file that the repository renames only in case or accents arrives under its new name; on a disk that takes the two spellings for one, sync stops only if yours was never sent, or has a change that sync has not committed.

A change from another machine never makes ivar send a file that git ignored here, even when the `.gitignore` that named it is gone. ivar goes on ignoring it on this machine, with a line in `~/.ivar/global/repo/.git/info/exclude`; delete that line to send the file. A file you create later has no such line, so look at what `ivar skill status -g` says before you sync. A `!` rule in a `.gitignore` wins over that line, so when one that arrives would bring back an ignored file, sync stops and names it: move yours out of the way, or delete it, or take the rule out in the repository. When the repository brings something to the place of an ignored file, sync stops and names it: move yours somewhere else, or delete it, and sync again. If a secret was ever sent, revoke it. Taking it out of the history does not last, because the next machine that syncs sends the old commits back.

To stop sending a file that was sent before, name it in a `.gitignore`, move it out of the skill, sync, and put it back. `git rm --cached` does the same without moving it. The other machines lose their copy at their next sync. A `.env` needs no `.gitignore`: ivar never sends a change to it, only that it is gone.

Git uses access you already have. For GitHub over HTTPS, ivar supplies the `gh` login first, then `GITHUB_TOKEN`, then `GH_TOKEN`. An address containing a password or token is refused because git would keep it in a file. Commits use your git name, hooks and signature.

### The same skill changed on two machines

Git combines changes to different parts of a skill. If it cannot, sync stops: nothing is received or sent, and agents keep what they have. The message names the skills and gives two commands. Run the first, then sync again, to keep the repository version. To keep yours, do that first, then run the second, which brings yours back, and sync once more. The version of this machine stays only here, in `refs/ivar/global/unsent`, until another sync stops. Both commands write over the files of these skills: if you changed them after the message, sync again first and use the new commands. Neither writes over a `.env`: they only write one that is missing from this machine when they run. The second also leaves a `.env` that came with the repository version, unless you had removed the skill: then it deletes that `.env`, and stops instead if you have changed it. Sync also stops when two machines that have never synced have different skills with the same name. It also stops when one machine removes or renames a skill that another one changed, or makes it a GitHub skill; deleting files from a skill does not count as a change here, so the removal or the GitHub skill wins without a message.

The same goes for the global instructions, with the same two commands: changes to different parts of the text are combined, and a conflict names `instructions/AGENTS.md`. Two machines that have never synced stop only when their texts differ.

### When the repository refuses what you send

A repository can refuse what a machine sends, for example when a file holds a token or is too large. Sync then stops and shows what the repository said. Take that content out of the skill or the global instructions and sync again. When it refuses the commits themselves, for a private e-mail or a missing signature, correct your git settings and sync again. For any other reason, such as a protected branch, fix the repository and sync again.

The message gives a command only when there are commits you made by hand and did not send. Run it before you sync again. The command changes no file: it joins what was not sent into one commit, without the content you took out. What you took out of git stays out, and so does a file git ignores that was new there: add that one again. The commits you made by hand are undone, and their files stay: of those, the next sync commits again only what is in `skills/` and `instructions/AGENTS.md`.

## In a session

An agent in a hall session, or at its root, can edit skills you wrote and run every command with `-g`. Those edits do not enter the feature or its pull requests. Its file tools cannot edit a downloaded skill; the refusal gives the `detach` command. Linux sandbox limits are in [session limitations](../reference/limitations-sessions.md).

File tools can edit `~/.ivar/global/repo/instructions/AGENTS.md` directly or through an existing agent link, in or outside a session. If Landlock prevents creating the link in a Linux session, the command reports `skill.global.instructions_failed`. Run `ivar skill sync -g` outside the session to create it.

See the [global skills on-disk format](../reference/on-disk-format-global.md).
