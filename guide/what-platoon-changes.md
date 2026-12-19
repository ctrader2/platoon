# What platoon changes on your computer

platoon runs against your real Claude Code and Codex setups. This page says plainly what it adds to each, what it
writes, what it starts, and how to take it out again.

## In Claude Code's settings

[`platoon setup`](install-and-setup.md#set-it-up-platoon-setup) adds these to Claude Code's `settings.json`
(`~/.claude/settings.json`, or the one in `CLAUDE_CONFIG_DIR`). Each one runs the platoon that ran setup, by its full path.

| What | Where in `settings.json` | What it does |
| --- | --- | --- |
| Status line | `statusLine`: `<platoon> statusline` | Claude Code hands it the plan usage and the session's context percentage; platoon keeps those figures in its cache and prints the status line, ending it with the [`/hand-to-squad` reminder](tasks-and-squads.md#hand-to-squad-in-a-session) while the conversation has agreed on work (for that it reads the last 256 KB of the conversation's transcript) |
| Session guard | a `UserPromptSubmit` hook: `<platoon> hook guard` | refuses a message in a second copy of a conversation that is already running, and passes a project's changed notes to a running session |
| Project notes | a `SessionStart` hook: `<platoon> hook session-start` | hands a project's notes to a session when it starts, resumes, is cleared or compacted (at most 8,000 characters) |
| Notes updates | a `Stop` hook: `<platoon> hook stop` | notes that a project's session finished answering, so its notes can be brought up to date later |

Before it writes the file, setup copies it to `settings.json.platoon-bak` beside it. Everything else in the file is left
as it was, including your own hooks. A status line of your own is never replaced: setup leaves it and says so.

The hooks are quick and quiet. Each one finishes in a moment, and the guard is the only one that ever stops anything (a
message typed into a second copy of a conversation). The sessions platoon starts get one more hook of their own, not
in this file: see [Sessions platoon starts](#sessions-platoon-starts).

## In Codex's hooks

When Codex is on this computer, [`platoon setup`](install-and-setup.md#codex) adds nine hooks to Codex's `hooks.json`
(`~/.codex/hooks.json`, or the one in `CODEX_HOME`), each running the platoon that ran setup by its full path, and the
same for every session:

| What | Where in `hooks.json` | What it does |
| --- | --- | --- |
| Project notes | a `SessionStart` hook: `<platoon> hook session-start --agent codex` | hands a project's notes to its Codex session when it starts (at most 8,000 characters) |
| Changed notes | a `UserPromptSubmit` hook: `<platoon> hook guard --agent codex` | passes a project's changed notes to a running Codex session; it never refuses a message (Codex keeps one window per conversation itself) |
| Notes updates | a `Stop` hook: `<platoon> hook stop --agent codex` | notes that a project's Codex session finished answering, so its notes can be brought up to date later |
| Tasks | `SessionStart`, `PreToolUse` (on `Bash`, `apply_patch` and `request_user_input` only), `PermissionRequest`, `PostToolUse`, `UserPromptSubmit` and `Stop` (given 12 minutes) hooks: `<platoon> hook task-start --agent codex`, `hook task-before`, `hook task-notify`, `hook task-tool`, `hook task-prompt`, `hook task-stop`, each with `--agent codex` | run a [task in Codex](tasks-and-squads.md#tasks-on-codex): write down its session, hold back a push until you say yes, hold back edits while a plan waits for you, commit what it changed at each stop (Codex can't, in its sandbox), and move the task along. In a Codex session that isn't a task's (no `PLATOON_TASK` in its environment) each ends at once without reading anything |

Before it writes the file, setup copies it to `hooks.json.platoon-bak` beside it (when there was one); everything else
in the file stays as it was.

Codex runs a hook only once it is trusted, and keeps that record in its `config.toml` (under `[hooks.state]`, one entry
per hook with its fingerprint). Setup has Codex write those records for its own hooks, so Codex doesn't ask you
about them: it asks Codex's app-server (`codex app-server`, started for a moment) to trust exactly those, the way
Codex's own "Trust" does, and Codex works out the fingerprints and writes the file itself. platoon never edits
`config.toml`, and never trusts any other hook. [Uninstall](install-and-setup.md#uninstall) has Codex take those
records out again. If Codex can't be asked, setup says so and Codex asks you the next time it starts.

A task that runs in Codex has its worktree's folder trusted in Codex the same way, through its app-server, so Codex
doesn't ask about it in the window: one entry, `[projects."<the worktree's folder>"] trust_level = "trusted"`, written by
Codex itself when platoon makes the worktree, and taken out again when platoon removes the worktree after the work. An
entry of your own for that folder is left as it is. Uninstall takes out any that are left.

## One Claude Code skill

[`platoon setup`](install-and-setup.md#the-hand-to-squad-skill) writes one skill, `/hand-to-squad`, to
`~/.claude/skills/hand-to-squad/SKILL.md` (or under `CLAUDE_CONFIG_DIR`): typed in a session, it
[turns the work agreed there into tasks](tasks-and-squads.md#hand-to-squad-in-a-session). It names the platoon that wrote it
by its full path, and its last line says platoon wrote it, with a checksum of the rest. A skill of that name platoon
didn't write, or that you changed, is never overwritten or removed. Uninstall removes platoon's copy. The skill was
`/to-tasks` in platoon 1.4 (`skills/to-tasks/`) and `/to-tickets` up to 1.3 (`skills/to-tickets/`): setup deletes
platoon's unchanged copy under each once `/hand-to-squad` is in, and uninstall removes them too.

## Sessions platoon starts

A session platoon starts or resumes in one of its hosts carries `PLATOON_PROJECT=<id>` in its environment when it is one
of a project's, and is started with the program's own arguments: nothing else is added to your settings for it. (A
task's own session is different: see [Tasks](tasks-and-squads.md).) Sessions platoon 1.0 started were given a hook,
`<platoon> hook offer-tasks`, for that session only; it does nothing now, so they carry on unchanged after an upgrade.

## Your plan: nothing until you say yes

The features that ask an AI through your plan (`claude -p` with a Claude model, `codex exec` with one of OpenAI's) are
**off until you say yes**, in `platoon setup` or in the settings: smart names and summaries, find a session by
description, project notes, project descriptions, and, only when you ask for them, the hand-off and tasks from a
conversation. Each call runs with no tools (on Codex: in its read-only sandbox), no settings of yours and no saved
session, under a daily token limit. What each one sends is on [Features that use tokens](tokens.md). The one call that
is not a smart feature is the check of a task's work, below.

## Tasks

A task's session is a Claude Code or Codex session that platoon starts for the task, in a platoon host: the squad's
model decides which. What a task on Codex is started with, and how platoon commits for it and holds back its pushes,
is in [Tasks on Codex](tasks-and-squads.md#tasks-on-codex) and [In Codex's hooks](#in-codexs-hooks) above. A task on
Claude Code is started with:

- `--permission-mode acceptEdits` (or `plan` first, for a squad that plans first): **Claude edits files without asking
  you first**, in the task's copy of its folder (a git worktree), or, for a folder that isn't in git, **in the folder as
  it is**. The task's own folder in platoon's config is one of its working folders (`permissions.additionalDirectories`
  in the same `--settings`, not `--add-dir`, which asks the trust question for a new folder), so it can read its squad
  and the others.
- The squad's model (`--model`), and the squad with platoon's rules for the task added to its system prompt
  (`--append-system-prompt-file`).
- Hooks for that session only (`--settings`), never written to your own settings: `platoon hook task-plan`,
  `task-question`, `task-notify`, `task-tool`, `task-prompt` and `task-stop`. They set the task's state from what the
  session does. Your own Claude Code settings and hooks still apply to it too.
- One more hook there, `platoon hook task-before`, run before each shell command: in accept edits mode it lets a `mv`
  run without asking when everything it moves stays inside the task's worktree (or its folder) and the task's own
  folder (see [Moving files and reading git](tasks-and-squads.md#moving-files-and-reading-git)). For any other command
  it says nothing, and Claude Code decides as it would have.
- `ask` rules in the same `--settings`: Claude Code asks you before `git push` (also written `git -C <dir> push`,
  `git -c ... push`, `git --git-dir ... push` or `git --work-tree ... push`, and inside `cd x && ...`), `gh pr create`, `gh pr merge`,
  `gh release`, `gh api` calls with `-X`, `--method`, `-f`, `-F`, `--field`, `--raw-field` or `--input`, `glab`,
  `cargo publish` and `npm publish`, whatever your own settings allow. Claude Code matches them also when a command is
  written with quotes (`git 'push'`), with the program's full path (`/usr/bin/git push`) or after `sudo` or `env`. They
  are Claude Code's own permission rules, not a sandbox: something they don't name (another tool, a script that pushes,
  `sh -c 'git push'`, or an MCP server that publishes) is not stopped by them.
- `permissions.blockWritesOutsideWorkingDirectories` in the same `--settings`: Claude's file tools write only in the
  task's worktree and its own folder (see [It writes only in its worktree](tasks-and-squads.md#it-writes-only-in-its-worktree)).
- One `allow` rule in the same `--settings`, `Bash(<platoon> task step:*)`, so the session marks the
  [squad's steps](tasks-and-squads.md#watching-it-work) without asking you each time. It allows only that command,
  written with platoon's full path.
- platoon's own status line (`statusLine`: `<platoon> statusline`, run again every 2 seconds), in place of yours in a
  task's session only: it shows the task, the step it is on, its helpers and the check of its work. Every other
  session keeps the status line you set up. The `Stop` hook also says, while the check runs, which model is checking
  the work (`statusMessage`).

**When a task's session stops, a fresh call checks the work.** From the session's `Stop` hook platoon runs, on the
squad's `verdict_model`, `claude -p` (or, for one of OpenAI's models, `codex exec` in Codex's read-only sandbox) in the
task's worktree, with only the tools that read files (`Read`, `Grep`,
`Glob`: no shell, no edits), no settings (`--setting-sources ""`), no saved session, for 10 minutes at most. It is sent
the task's text, the session's last message and the change on the task's branch (`git diff`), and its answer is kept as
`verdict.json` in the task's own folder. It runs for every task whatever the smart features' switches say (it is part of
the task, like its session), and its tokens are counted with the others in `platoon tokens`, as **Task checks**.

In your git repositories, a task makes a worktree beside the repository, `<repo>-worktrees/task-<N>`, on a new branch
`task/<N>` made from the repository's default branch. platoon removes the worktree folder (with `git worktree remove`)
once the task is Done or Cancelled and its session has stopped, unless it has changes not yet committed or was opened in
an editor with a window of its own. It never deletes the branch. See [Starting a task](tasks-and-squads.md#starting-a-task).

## Folders platoon writes

**Config** (`~/.config/platoon`, or `$XDG_CONFIG_HOME/platoon`, or `$PLATOON_CONFIG_DIR`): things you made or chose, kept
because they would be lost or cost tokens to make again.

- `settings.json`, `keys.json` (yours; platoon never writes it)
- `names.json` (names you gave), `archive.json` (archived conversations), `summaries.json` (smart names and summaries)
- `projects.json`, and `projects/<id>/`: the notes (`project.md`), their `history/`, `project.md.bak` (the notes as
  they were the first time an update condensed them), `notes-state.json`, and the tasks (`tasks.json`, `tasks/` with
  each task's text and its own folder: the squad it was started with (`squad.md`, `squads/`), its plan (`plan.md`),
  the last check of its work (`verdict.json`), and for a task on Codex `plan-pending` (its plan still waits for your
  answer) and `held-command.json` (the command held back for your yes)); `tasks.json` and `tasks/` at the top for
  tasks in no project
- `projects.lock`, `project.lock` and `tasks.lock`: empty files beside `projects.json`, a project's notes and each
  `tasks.json`, which platoon's parts (the app, the hooks, the notes helper, `platoon task add`) lock so that only one
  writes at a time
- `squads/` (your own squads, and built-in ones you replaced, `<id>.md`), `prompts/` (system prompts you changed, and
  `built-in.json`), `themes/` (your own themes)
- `.bak` copies: of a file platoon couldn't read, kept before it wrote a fresh one (`settings.json.bak`,
  `names.json.bak`, `archive.json.bak`, `summaries.json.bak`, `projects.json.bak`; `.bak.1` and on when there is one
  already), of a system prompt you restored (`prompts/<name>.md.bak`) and of a squad you deleted (`squads/<id>.md.bak`)

**Cache** (`~/.cache/platoon`, or `$XDG_CACHE_HOME/platoon`, or `$PLATOON_CACHE_DIR`): things platoon can make again, or
small marks its parts leave for each other.

- `index.json` (and `codex-index.json`, for Codex's conversations) and `prompts.jsonl`: the index of your conversations
  and the messages you typed, for the list and search. Deleting them is harmless: they are rebuilt.
- `hosts/`: one small file and one socket per session platoon runs, in a folder only you can enter
- `status/`: the figures the status line reports, per session
- `ai-usage.json`: tokens used per day (numbers only), with `ai-usage.lock` beside it so two writers take turns, and
  `ai-work/`, the empty folder the `claude -p` and `codex exec` calls run in
- `notes-sent/`, `notes-due/`, `notes-updating/`, `notes-editing/`, `notes-helper/`: marks for the project notes
- `background-tool/`, `scheduled/`: one small file (a time) per Claude Code conversation whose last turn ended with a
  tool still at work in the background, or with a `/loop` or scheduled task still to run, for
  [idle stop](sessions.md#automatic-clean-up); taken away by the next turn that ends without it
- `tickets-hint/`: one small file per conversation the notes update last judged for the
  [`/hand-to-squad` reminder](tasks-and-squads.md#hand-to-squad-in-a-session) (yes or no, and when); tidied after 30 minutes
- `project-launches/`, `editor-open/`, `stale/`: marks for sessions started in a project, folders open in an editor, and
  copies of a conversation the guard has turned away
- `offer-asked/`, if platoon 1.0 made it: marks of its offer to make tasks. Nothing reads them now; it can be deleted
- `deleted-projects/`: one backup of each project you deleted
- `task-drafts/`: a task drafted from a conversation (`t`) while you edit it with `e`, as a file of its own; it goes
  when the editor is done
- `version-check.json`: when platoon last asked GitHub for its latest version, what it said, and which new platoon,
  Claude Code and Codex versions it has already told you about (see [below](#one-network-request-no-telemetry))
- `setup-notice.json`: what platoon has already told you `platoon setup` has to add (see
  [Install and set up](install-and-setup.md#the-hand-to-squad-skill))
- `sign-in.json`: the date your Claude Code sign-in ends, as Claude Code's last answer said it (a date and nothing
  else), and `sign-in-notice.json`, the sign-in platoon has already told you about (see
  [Install and set up](install-and-setup.md#when-your-claude-code-sign-in-ends))
- `diagnostics.log` and `diagnostics.log.1`: platoon's errors, and with "Keep a diagnostics log" on what it decided and
  why, in words and numbers only, never more than about 2 MB together (see
  [Reporting a problem](troubleshooting.md#reporting-a-problem))
- `reports/`: only when `platoon report` couldn't write its file in the current folder or your home folder

**Beside your repositories**: the `<repo>-worktrees/` folders for tasks, described [above](#tasks).

**In Codex's folder**: only what setup adds to `hooks.json`, the backup beside it, the records that Codex trusts
platoon's hooks, and the trust in the folders of tasks' worktrees while they are there, which Codex writes in its
`config.toml` when platoon asks it to.

**In Claude Code's folder**: only what setup adds to `settings.json`, and the backup beside it (setup makes the file,
and the folder, when Claude Code hasn't yet).
platoon never writes Claude Code's conversations or its other files. Claude Code itself makes one empty folder under
`~/.claude/projects` for platoon's `claude -p` calls, and the sessions platoon starts are ordinary Claude Code sessions,
saved by Claude Code like any other.

## Processes

- Each session started in platoon runs under a small background host, which keeps running when platoon closes. A host
  stops its own session after it has sat unused for the time in the settings (2 hours unless you change it), unless a
  command Claude or Codex started is still going. A host started by an older platoon keeps that platoon's rules, so
  platoon applies its own to such a session from outside and stops it (the session's own program, and only when it is
  still that host's).
- On its own, platoon only stops sessions it runs. Ending any other copy of a conversation (archiving one that runs in a
  terminal platoon didn't start, or opening one platoon can't share) asks you first. A Codex conversation open in a Codex
  window platoon didn't start (or in Codex's background server) is never stopped at all: platoon says where it is.
- After stopping a session, platoon asks the MCP servers that session had started to exit too, and never any other
  process.
- The project notes helper runs in the background, one per project, for at most half an hour.

## One network request, no telemetry

platoon has **no telemetry**: it sends nothing about you or your use anywhere. It makes **one network request**, to see
whether a newer platoon is out:

- **What**: an HTTPS `GET` of `https://api.github.com/repos/ctrader2/platoon/releases/latest`, made with your `curl`
  (if there is none, nothing is asked). All it says about itself is platoon's version, in the `User-Agent` header
  (`platoon/1.0.0`), which GitHub requires: no account, no token, nothing about your computer, your sessions or your
  use. Like any request, it shows GitHub your IP address.
- **How often**: once a day at most, when platoon starts, off to the side (the list never waits for it), and it gives
  up after five seconds. The time of the last try is kept in `version-check.json` in the cache folder.
- **What comes of it**: if GitHub names a newer version, platoon says so once, with the command that updates it (see
  [When Claude Code, Codex or platoon is newer](install-and-setup.md#when-claude-code-codex-or-platoon-is-newer)). If the request
  fails for any reason, nothing is said.
- **Switching it off**: "Check for a newer platoon" on the General tab of the settings (`"update_check": false` in
  `settings.json`), or `PLATOON_NO_UPDATE_CHECK=1` in the environment, which also stops platoon asking `claude` and
  `codex` for their versions. With either, platoon makes no network request at all.

When something goes wrong, [`platoon report`](troubleshooting.md#reporting-a-problem) writes what a bug report needs
into a file on your computer and says where it is; it sends nothing. You read it, and you decide whether it goes
anywhere.

Otherwise platoon talks only to the programs it starts on your computer (`claude`, `codex`, `git`, `curl` for the check
above, your editors) and, over sockets in its cache folder, to its own session hosts. `claude` itself talks to
Anthropic and `codex` to OpenAI, as they always do, and so do the calls of the features you switch on.

## It reads Claude Code's and Codex's own files

To list your conversations, platoon reads Claude Code's files: the transcripts under `~/.claude/projects`, the registry of
running sessions in `~/.claude/sessions`. When Codex is installed it reads Codex's too, in `~/.codex` (or `$CODEX_HOME`): the saved
sessions under `sessions/`, the names in `session_index.jsonl`, which conversations are open (who holds the lock files in
`thread-writer-locks/`, looked up without touching them: on Linux in `/proc/locks`, on macOS with `lsof`). It never writes Codex's conversations, and never edits `config.toml` itself
(Codex writes the trust records for platoon's hooks, see [above](#in-codexs-hooks)). These files are
not a documented interface, so **a Claude Code or Codex update can break platoon**. It was last checked with Claude
Code 2.1.353 and Codex 0.179.0. When your Claude Code or Codex is newer than that, platoon says so once (it runs
`claude --version` and `codex --version` when it starts, each where it is installed), and `platoon setup` says so each
time it runs.

## Removing platoon

`curl -LsSf https://raw.githubusercontent.com/ctrader2/platoon/main/scripts/uninstall.sh | sh` removes everything above
but your conversations, after asking about your own data and any running sessions; task worktrees are listed, not
deleted. [Uninstall](install-and-setup.md#uninstall) says exactly what it does, and `platoon uninstall` does the same
but for removing the program.

### Removing platoon by hand

If you'd rather do it yourself, or the uninstaller can't:

1. **The settings.** Open Claude Code's `settings.json` and delete the `statusLine` entry (if its command ends in
   `platoon statusline`) and each hook whose command ends in `platoon hook guard`, `platoon hook session-start` or
   `platoon hook stop`. In Codex's `hooks.json`, delete each hook whose command ends in `platoon hook guard --agent
   codex`, `platoon hook session-start --agent codex`, `platoon hook stop --agent codex` or `platoon hook task-...
   --agent codex`; Codex's records that you trusted them (the `[hooks.state."<...>/hooks.json:..."]` entries in its
   `config.toml`) are harmless once the hooks are gone, and can go too, as can the `[projects."<...>-worktrees/task-N"]`
   entries of tasks' worktrees. `settings.json.platoon-bak` is the file as it was before the last run of setup that changed it;
   copy it back only if nothing else has changed the file since.
   platoon won't start again without the status line and the guard: running `platoon setup` puts them back.
2. **The skill**: delete `~/.claude/skills/hand-to-squad/` (and `~/.claude/skills/to-tasks/` and
   `~/.claude/skills/to-tickets/`, its old names) if its
   `SKILL.md` ends with the line saying platoon setup wrote it (otherwise it is your own).
3. **platoon's own folders.** Delete `~/.config/platoon` and `~/.cache/platoon`. The config folder holds your projects'
   notes, tasks, squads and settings: keep a copy if you want them.
4. **Task worktrees and branches.** Any `<repo>-worktrees/task-<N>` still there can go with
   `git worktree remove <path>`, and the `task/<N>` branches with `git branch -D task/<N>`, once you no longer need the
   work on them.
5. **The program**, the way you installed it: `brew uninstall platoon`; `cargo uninstall platoon-tui`; for the install
   script, delete `~/.local/bin/platoon` (or where it put it), `~/.config/platoon-tui/`, and the line it added to your
   shell's startup files (`. "$HOME/.config/platoon-tui/env.sh"`); with Nix, remove it from your profile or
   configuration.

Sessions platoon was running keep running until they stop on their own or you end them; your conversations themselves
are Claude Code's and Codex's and stay where they are.
