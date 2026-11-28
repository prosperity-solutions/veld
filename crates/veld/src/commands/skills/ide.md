# Showing the human a file (`veld ide open`)

**A capability worth knowing you have.** When you run in a Veld terminal, the
human is looking at a Veld window, and you can put a file or a page in it — in a
tab beside your terminal — instead of printing a path and hoping they go and look.
A plan you wrote, a CSV you produced, the function you want them to read, the
report you rendered, the dev server's page you just changed.

```sh
veld ide open plans/rollout.md --notify      # stop and read this
veld ide open src/api.ts:120 --quiet     # here it is, when you get to it
veld ide open http://localhost:5173 --quiet
veld ide open out/report.csv --quiet --json
```

**Use it for deliverables, not for every file you touch.** Each call opens a tab
in somebody's window. Open the thing you want them to read or decide on; do not
open the eleven files you edited on the way there — they have a *Changed files*
list for that (below).

## `--notify` or `--quiet` — you must say which

One of the two is **required**; with neither the command exits 2 and prints
`veld: say --notify (ping the human) or --quiet (just open the tab)`. There is no
default because the two are different requests, and only you know which this is.

- **`--quiet`** opens the tab. Nothing else. Right for "here is the file, for
  reference", or anything they will see because they are already watching.
- **`--notify`** opens the tab **and** asks for attention: an unread mark on the
  worktree in the rail (a book glyph, cleared by looking at the tab), a toast with
  a *Show* button, and an OS notification when the window is not focused. Right for
  "I need you to read this before I go on" — a plan to approve, a question
  answered in a document. Do not use it for progress. The toast and the OS
  notification follow the human's *A coding agent is waiting for you* switch
  (`activity.notifyAgentWaiting`, on by default) and Focus mode; with that off,
  `--notify` still leaves the unread mark but pops nothing.

## What opens where

| Target | Opens in |
|---|---|
| Markdown, CSV/TSV, source code, JSON/YAML/TOML, SQL, logs, other text | a **file pane** |
| HTML, PDF, images | a **browser pane** |
| an `http://` or `https://` URL | a **browser pane** |

`path:line` scrolls to and highlights that line (`src/api.ts:120`); a compiler's
`path:line:col` and a reference's `path:12-18` open at the line too. A relative
path is resolved against **your** working directory, not the worktree root. A file
whose name really ends in `:12` wins over the line reading.

Opening the same path again in the same worktree **re-uses the tab** and moves it
to the new line; it does not stack duplicates. It never switches which worktree
the window is showing, and never steals focus across worktrees.

## Where it opens, and when it refuses

Run from a Veld terminal, it opens **beside that terminal** (it reads
`VELD_PTY_SESSION`). Anywhere else, it uses the worktree that contains the current
directory. It **never falls back to the system opener** — that is the difference
from `veld ide open-url`, which stands in for `open` and must fall through. So a
non-zero exit means nothing was shown, and the message says why:

| Exit | Meaning |
|---|---|
| 0 | opened (or an existing tab activated) |
| 1 | failed: no such file, a kind Veld cannot show, the daemon is not running |
| 2 | usage: neither `--notify` nor `--quiet` |
| 3 | not in a Veld terminal, and the cwd is not inside a worktree Veld knows |
| 4 | no Veld window is showing that worktree |

Exit 1 also means Veld refused the file itself — binary, over 5 MB, a secret or
credential, or a kind it cannot show (see *Limits* below). Retrying will not
change that; say so in your reply instead. With `--json`, a failure prints
nothing on stdout; the message goes to stderr.

On 4, tell the human in your reply instead — they are not looking at that
worktree, so a tab there would go unseen anyway.

`--json` prints `{"opened":"file"|"browser","worktree":…,"path"|"url":…}` on
stdout; the human-readable line always goes to stderr.

## What the human sees in a file pane

Read-only — **nothing in Veld writes files**, so this is a way to show, never to
edit.

- **Markdown** is rendered, with a *Rendered | Source* toggle. Raw HTML in the
  markdown is not rendered and remote images are not loaded (their alt text shows),
  so write the document to stand on its own. A relative link to another `.md`
  opens in the file pane too.
- **CSV/TSV** is a sortable table, every row, however long.
- **Code and other text** has line numbers and syntax highlighting, and — for a
  file git knows — markers in the gutter for lines added, modified and deleted
  since the branch left the default branch. They can switch on **Show deletions**
  (`files.showDeletions`) to see the deleted lines as red rows of a diff instead,
  or **Side by side** (`files.splitDiff`) to give the old text a column of
  its own; line numbers in a reference still refer to the file as it is now.
  **Wrap long lines** (`files.wrapLines`) wraps instead of scrolling sideways.
  All three are switches in the pane's header and settings that stick.
- **It reloads itself** while visible when the file changes, keeping the scroll
  position. Rewrite the file and they see the new version; you do not need to open
  it again.

Limits: about 5 MB; binary files are refused with a message in the pane;
secrets (`.env*`, keys, `.ssh`, and their neighbours) are always refused.

## What comes back: references

The human can select lines (or a rendered markdown block) and **copy a
reference**, which they will paste to you as:

```
plans/rollout.md:12-18
> the first quoted line
> the second quoted line
```

The path is worktree-relative when the file is inside the worktree and absolute
otherwise; a single line is `plans/rollout.md:12`. The quoted lines are the excerpt as
it was when they copied it — if you have edited the file since, find the text, do
not trust the line numbers.

**Copy file contents**, beside it in the header, copies the whole file's text with
no path or quoting — what you get when they paste a file rather than point at
part of one.

## Files outside the worktree

A file pane can show:

- anything inside the worktree;
- anything inside a folder the user listed in **`files.extraFolders`** (*Settings
  → Browser panes → Local files*), e.g. a notes folder;
- an exact file the user opened from the UI, or that **`veld ide open` named** —
  naming an absolute path is what grants it, so you can open
  `~/notes/today.md` without the user configuring anything. Grants are per
  worktree and remembered.

Secrets are refused everywhere, outside the worktree included — and outside it,
so are the places CLIs keep logins (`~/.ssh`, `~/.aws`, `~/.config/gh`, `~/.docker`,
`~/.codex`, `.netrc`, an `auth.json`, …). Of `~/.claude` only Markdown under
`plans/` and `projects/` opens, which is where Claude Code's plans and memories are.

## The other ways a file reaches a file pane

You do not need to know these to use the command, but they explain what the
human may already have open:

- **Clicking a path in terminal output** offers *View in Veld* first. If the
  project declares editor actions (`accepts: "file"` — see `veld agent skills
  ide-extensions`), they are listed under it, and the user's first choice is
  remembered (`terminal.fileAction`, where `"veld"` means the file pane).
- **`open notes.md`** in a Veld terminal, for a text file inside the worktree,
  opens the file pane quietly — **only** when the user has Veld showing that
  kind: *Plain text* on (`files.viewPlainText`, off by default) or a
  `files.viewPatterns` entry that selects it. Otherwise, and for anything outside
  the worktree, `open` hands the file to the system opener as it always did. Use
  `veld ide open` when you want it shown; do not rely on `open`.
- **Changed files** — one click from a new pane — lists every file changed on this
  branch (against the merge-base with the default branch) plus uncommitted and
  untracked ones. This is the human's cheap review surface; it is why you do not
  need to open every file you edited.

## Naming the worktree you are in (`veld ide worktree name`)

The rail lists every worktree by its title, and that title is how the human
tells four agents apart. **Name yours in your first turn** — once you know what
the task is, not necessarily before your first tool call:

```sh
veld ide worktree name "Fix login timeout"
veld ide worktree name "Review PR 412" --json   # {"id", "path", "name", "previous"}
```

- A few words in sentence case saying what the work is, at most 18 columns (a
  wide character such as 漢 or an emoji counts as two). Not the branch name, not
  a sentence. A blank or longer title is refused with exit `2`.
- **Name the task, not the steps to reach it.** When the message points at the
  task somewhere else — "pick up the task from Slack", an issue, a PR, a link —
  read it first and name what you found: "Fix CSV export", never "Fetch Slack
  task".
- **Rename it at most once more, and only early**: when what you learn next —
  what a PR, issue or link is actually about — shows the first name was off.
  After that, leave it alone; a title that keeps changing is no landmark.
- **A name somebody chose is kept.** The command refuses, with exit `9`, on the
  project's main checkout and on a worktree already named — by the human (in the
  window, or typed in the create dialog), by a hand-off, or by an agent in another
  terminal. Only the conversation that named it may correct it, once — not a
  later one in the same terminal (a new agent launch, or in Claude a `/clear`). On exit
  `9`, keep the name and go on with the task, and do not retry. If the human
  asks you to rename it, tell them to do it in the Veld window (the worktree's
  rename dialog) — the command will refuse you.
  A name the create dialog borrowed from its prompt is not a chosen one: the
  first agent replaces it.
- **In Claude Code this is enforced once**, when *Notice when a coding agent is
  waiting for you* is on as well. Veld adds a reminder to the first
  prompt of a new conversation, and refuses that turn's stop once if the worktree
  is still unnamed (except on Veld's Claude mod where Claude Code's built-in
  policy mod is seated, typical on a Team plan: there a stop cannot be refused). Naming it first means you never see either.
  A `/clear` in the same terminal is not nudged again; a new `claude` launch is.
  Nothing is nudged in the main checkout or in a worktree already named.
- It retitles the worktree containing your working directory (or, when that
  cannot be read, the one your terminal runs in). Only the label changes — never
  the branch, the directory, or the run's hostname.

Exit status: `0` named; `1` failed (the daemon is not running, or refused);
`2` not a usable title; `3` not inside a worktree Veld knows; `9` the name is
kept (the main checkout, or already named).

## Pinning links to the worktree (`veld ide link`)

The human keeps coming back to a few pages while your work is open. Pin them:

```sh
veld ide link set https://github.com/acme/api/pull/412 --kind pr --label "#412 · draft"
veld ide link set https://web-412.preview.acme.dev --kind preview --id web --label "Web preview"
veld ide link set https://api-412.preview.acme.dev --kind preview --id api --label "API preview"
veld ide link list [--json]
veld ide link rm <id-or-url>        # or --all
```

- **What belongs**: the pull requests you opened (across repositories too), the
  preview deploy, the tracking issue or spec, an important doc. **Not research
  links** — pages you read on the way do not go here.
- **Kinds**: `pr`, `preview`, `issue`, `doc`, `link` (the default). Optional
  `--label` (at most 60 characters), `--tone` (`neutral`, `info`, `success`,
  `warning`, `danger`), `--icon` (a Tabler name such as `git-merge`, or an emoji),
  `--tooltip`, `--id`, `--json`. A click opens it the way a link printed in the
  terminal opens: a pane, or the system browser for an exempt origin, a ⌘-click or
  `terminal.openUrlsInApp` off.
- **Setting again merges.** The same id updates the link: a flag you leave out
  keeps its value, and `""` (`--label ""`) resets it. The default id is the URL
  without query, fragment and trailing slash. A preview whose URL changes with
  every deploy gets an id per service (`--id web`, `--id api`), so the next deploy
  replaces it rather than adding another; a new URL under an id starts over, so
  the last deploy's tone and tooltip do not carry across. Without `--id`, a URL
  also finds the link it was pinned under with one.
- **Label a pull request with its number and state, not its topic**:
  `#412 · draft`, `#412 · CI failing`, `api#412 · merged` (repository prefix
  when it is not this worktree's). The title is one click away; the state is
  what the human glances at.
- **Pull requests: pin every one, always.** Even when the project has its own PR
  badge: the rail shows only pinned pull requests, the badge covers one repository
  at most, and the top bar hides a pinned link the badge already links to.
- **Otherwise, don't duplicate the top bar.** It already opens this worktree's
  live runs (`set` refuses any URL on a live run's origin) and shows the
  project's own top-bar badges and buttons. `list` and `set` name both, with what
  a status badge currently shows and links to.
- **Keep it current, as you learn things.** Veld checks nothing against a forge;
  a link is as current as its last `set`. Set it again the moment its state
  changes — opened, marked ready, CI red or green, review, merged, a preview
  redeployed — not once at the end. A pull request's life:

```sh
veld ide link set "$PR" --kind pr --label "#412 · draft"                   # opened
veld ide link set "$PR" --label "#412 · CI failing" --tone danger --tooltip "2 checks failing"
veld ide link set "$PR" --label "#412 · merged" --tone success --icon git-merge
```

- **It is your bookkeeping, not the human's.** Never tell them about `veld ide
  link`, show them the command, or suggest they update a link — just keep it
  right.
- A worktree holds at most 20 links. The worktree is your terminal's
  (`$VELD_PTY_SESSION`), then your working directory.
- The window shows them in the top bar grouped by kind (one link of a kind is a
  pill, two or more a counted pill that opens a menu, tinted by the worst tone),
  and `pr` links beside the worktree's name in the rail. Links set on another
  branch are dimmed.

Exit status: `0` done; `1` failed (the daemon is not running, or did not answer);
`2` not a usable link (bad URL, kind, tone, icon or id, a label too long, a
control or invisible character, a URL on a live run's origin, or the worktree is
full); `3` not inside a worktree Veld knows; `4` `rm`: no such link.

## Handing a task to the human in a new worktree (`veld ide worktree new`)

When your reply points out something outside the current task that somebody
would have to fix later — a bug you noticed on the way, an outdated or missing
doc, a refactor the change made obvious, the second half of a plan — do not
quietly do it, do not leave it as a note or an issue for somebody to pick up
later, and do not start a sub-agent in a checkout nobody can see. **Finish that
reply with one short question asking whether to hand it off** as a worktree of
its own — even when they told you to leave it alone, because leaving it is their
call. Most people do not know Veld can do this, so the offer is worth making —
once per piece of work, not on every turn. When they agree, or ask for it
themselves:

```sh
veld ide worktree new --branch fix/login-timeout --name "Fix login timeout" --prompt-file /tmp/task.md
veld ide worktree new --branch docs/api --name "API docs" --prompt "Document the v2 endpoints in docs/api.md"
veld ide worktree groups                       # the groups you can file into
veld ide worktree new --branch spike/cache --name "Cache spike" --group Experiments --from-here --prompt-file - < plan.md --json
```

Veld creates the worktree in **the project your working directory is in** — run
it from the checkout you mean; a directory outside any project Veld knows is
refused (exit `3`), not guessed at. With a prompt it lands in the rail's
**Waiting for you** section and an agent pane **starts there right away**, in the
background, with your prompt as its first message — nobody has to open it first.
When the human opens the worktree they find that agent already working, and from
then on it is theirs. If they turned that off (`worktree.autostartHandoffs`), the
worktree is marked as not started instead, and the agent starts the first time
they open it. It also waits for them with `--from-here` (your own commits), when
the agent pane's command in the new worktree differs from the one in the
project's main checkout — committing a pane of your own does not get it run
unwatched — when the agent you named cannot start there, when only the human's
last few terminal slots are free, or when the agent never shows the prompt in
its input. `--json`'s `starting`
is `true` when Veld took the start on — that last case can still send it back
to waiting about a minute and a half later — and `false` when it waits from
the start. **Nothing comes back to you** — no status, no result.
Write the prompt for an agent that has none of your context: what to do, why,
which files, how to tell it is done.

- `--branch` is the new branch, and must not exist yet (exit `1` if it does). It
  is cut where a new branch normally starts (`git.createFrom`), or from this
  checkout's `HEAD` with `--from-here` — which brings your commits, not your
  uncommitted changes.
- `--prompt` or `--prompt-file` (`-` for stdin) is the agent's first message. A
  long or structured one belongs in a file; the limit is 64 KiB. Without a prompt
  you get a plain worktree, filed with the user's other new worktrees, and no
  agent.
- By default your prompt is sent **as you wrote it**, before anyone reads it.
  Whenever it waits instead — the human turned the immediate start off, or one
  of the cases above applied — they open the worktree first, and then — unless
  they also turned off the review (`worktree.reviewHandoffs`) — they see your
  prompt before anything runs, and
  can edit it, start it in the agent you named or another agent pane of the
  project, or move it to the trash. Write it for both: an instruction a person
  can judge at a glance, and one that is safe to run unread.
- `--group` files it into one of the human's existing groups instead of
  **Waiting for you** (`--lane` is the same flag). `veld ide worktree groups` lists
  them (`--json` for `{"project", "groups"}`); a name that is not one of them is
  refused before anything is created (exit `4`). With a prompt its agent starts
  the same way.
- `--agent` names the pane to start (an `ide.panes` id). Leave it out and the
  project's first agent pane starts (or, when the start waits for the human, the
  agent they usually pick). Name it when the project declares several. An agent
  this project does not declare is refused before anything is created (exit
  `5`); if the new checkout turns out not to declare it (a branch cut from
  `origin` without it), another agent starts instead. It is the default, not a
  guarantee: the review can start the prompt in another agent, so keep the
  prompt free of one agent's slash commands unless it only makes sense there.
- `--outfit` names the outfit profile the new worktree wears — see the next
  section. In a project with outfit profiles it is usually **required**; without
  outfit it does nothing and you can leave it out.
- `--name` is the title the rail shows, and it is **required**: a few words
  saying what the task is, in sentence case — "Fix login timeout", "API docs",
  "Cache spike" — not the branch name and not a sentence. It must fit the
  sidebar: at most 18 columns (a wide character such as 漢 or an emoji counts as
  two). A missing or longer title is refused before anything is created (exit
  `2`).

Exit status: `0` created; `1` refused, so nothing was created; `2` bad flags, a
missing or too-long title, or an unreadable prompt file; `3` not inside a worktree Veld knows; `4` no such
group; `5` no such agent pane; **`6` it may exist without everything you
asked for** — a large checkout can take longer than the command waits (up to
ten minutes, since a git-cow create refreshes its template first: give the
command a timeout that long), or the
hand-off failed partway — so check the rail and **do not run it again** (the
retry would collide with its branch); `7` an outfit profile is needed and none
was named, or the one named is not offered here (nothing created); `8` the
worktree was created but outfit could not put it in that profile, or — when
git-cow made it (`worktree.gitCow`) — its `post-checkout` hook failed, so no
agent waits in it — the message says why. `--json` prints `{"id", "path",
"branch", "alias", "name", "waiting", "starting", "agent", "outfit"}` on stdout,
where `waiting` says an agent goes with the worktree, `starting` that Veld took
its start on (false: it waits until the human opens the worktree; true can
still fall back to waiting, see above), `agent` is the pane Veld is starting —
or, when it waits, the pane you named, `null` for the human's usual one — and
`outfit` is the profile it wears or `null` when it follows the clone's.

Hand off one task per worktree, and only when the human would want it as its own
branch. Each one is a checkout on their disk and a row in their rail until they
deal with it.

## outfit profiles (`--outfit`)

[outfit](https://outfit.oss.life.li) gives one person their own copies of a few
tracked files — their `AGENTS.md`, their `.claude/skills` — as **profiles**,
without changing anything for the team. A worktree wears one profile; `base` is
the team's files. Veld takes part only where outfit is **in play**: the `outfit`
binary installed and at least one profile besides `base` (committed in
`.outfit/profiles/`, or local to this clone). Everywhere else, none of this
applies and nothing changes. For everything else about outfit, use outfit itself
— `outfit ls`, `outfit status`, `outfit use`, and `outfit skills agents`.

```sh
outfit ls                                     # the profiles, and what each swaps
outfit show lean                              # everything one profile swaps
veld ide worktree new --branch fix/x --name "Fix X" --outfit lean --prompt-file /tmp/task.md
outfit use lean --here && veld agent restart  # switch this worktree, then restart you to read it
```

- **Handing off.** Where outfit is in play, `veld ide worktree new` **must** be
  told `--outfit <profile>` (exit `7` without one, listing each profile and the
  first three files it swaps; `outfit show <profile>` has the rest). `base` is
  a valid choice. Pick the one the task calls for; if nothing tells you, **ask
  the human** rather than guess — the profile decides
  which instructions the next agent reads. The project can relax this
  (`"ide": { "outfit": { "required": false, "default": "<profile>" } }` in
  `veld.json`), and so can the person (`outfit.required` in Settings → Git:
  *as the project says*, *always*, *never*); relaxed, a create without
  `--outfit` gets the project's `default`, or follows the clone's profile. A
  repository where `outfit init` was never run is set up by the first pick.
- **Switching where you are.** `outfit use <profile> --here` switches the
  worktree you are in (without `--here` it switches the whole clone). If outfit
  answers with the fix `outfit init`, run plain `outfit init` — never with
  `--agents` or `--team`, which write files other people share — and retry. You read
  your instructions when you started, so the swapped files are not in your head
  yet: run `veld agent restart` next, as the last thing in your turn (below).
- **Editing a swapped file edits the profile**, not the team's copy. `outfit
  status --json` lists the swapped paths.

## Restarting yourself (`veld agent restart`)

When your instructions changed under you — a new outfit profile, an edited
`CLAUDE.md`, a skill installed — run `veld agent restart` (the same as `veld ide
pane restart`). **Make it the last thing you do this turn**: say in your reply
what you will pick up afterwards, and stop. Once your turn ends, the Veld window
restarts your pane with its `resume` command, so the conversation carries on, and
your first message says you were restarted; do not restart again. Work you start
after the command can be cut off by the restart. `--fresh` starts a new
conversation instead; `--prompt` sets that first message.

Only a pane from the project's `ide.panes` can be restarted, and only one that
declares `resume` can keep its conversation. Exit status: `0` the restart is on
its way; `3` not in a Veld terminal; `4` no Veld window is showing this worktree
(tell the human instead); `5` not such a pane, or one that cannot resume (use
`--fresh` only if losing the conversation is fine).

## Linking a pull request back to you (`veld agent link`)

When you open a pull request, or change the description of one, run `veld agent
link` and add the URL it prints as a link at the end of the description, unless it
is already there. **Read the
current description first** (`gh pr view --json body -q .body`; `gh pr edit --body`
replaces all of it) and keep every link to another Veld session — a URL ending
`/session/<32 hex characters>`, on `veld.localhost`, a loopback address or another
Veld instance's own dashboard host — beside
yours. Never replace one: a pull request worked on from several sessions links to
each of them, and the human picks.

The human runs many sessions at once and tells which pull request came from which
by these links: clicked on their machine, one brings the Veld window to that
worktree and terminal — or, in one of the project's agent panes, to that
conversation wherever it runs by then, offering to resume it if it has ended, and
to restore the worktree if it is in the Trash. When
no Veld window is open, the link starts Veld Desktop (`veld://session/<id>`), or
opens the IDE in the browser where the app is not installed. It opens nothing on
any other machine: another Veld says the session is not there, and a browser
without Veld cannot connect at all. The link is an opaque id and names no path,
user or conversation. Its port is the one Veld's dashboard used when it was
made, so switching between privileged and unprivileged setup breaks older links.

When the human has turned session links off (`terminal.sessionLinks`, *Settings →
Activity*) it prints a sentence saying so instead of a URL, and exits `0`. Nothing is
wrong: add no link and carry on. `--json` prints
`{"enabled":…,"id":…,"url":…,"conversation":…}`, where `conversation` says
whether the link follows a project agent pane's conversation rather than just the
terminal. Exit `3`: not inside a Veld terminal.

## Why you may already know this

Veld tells Claude Code, Codex CLI and Pi about this command when they start in a
Veld terminal — a few lines appended to the system prompt (Claude's
`--append-system-prompt`, Codex's `-c developer_instructions`, a Pi extension), or,
for Claude on Veld's mod (`terminal.claudeIntegration`), the same lines attached to
the first prompt of each conversation.
The user can turn that off (`terminal.agentContext`, *Settings → Activity*); the
command works either way. For Claude Code in an agent pane from `ide.panes`, in a
worktree where outfit is in play, the first prompt of a new conversation also
carries a short note about its profiles; Codex CLI, Pi and a `claude` typed into a
plain terminal do not get that note.

**If those lines name a full path to `veld`, run that path, not the bare word.**
It means this terminal belongs to a development build of Veld, and the `veld` on
your `PATH` is a different install talking to a different daemon — one that may
not have this command at all. The examples on this page say `veld` for the usual,
installed case.
