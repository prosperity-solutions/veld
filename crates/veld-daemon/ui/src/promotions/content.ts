/**
 * The content. Two collections, one shape.
 *
 * **`IDENTITY`** is the front door — what Veld *is*, in three claims, shown to
 * anyone with no projects yet. It is not seen-tracked and never will be: it is
 * derived from "this user has zero projects", so it un-shows itself the moment
 * they import one and comes back if they later remove their last. A dismissable
 * first-run screen is how you strand somebody on a blank page, which is the
 * complaint this whole surface exists to answer.
 *
 * **`PROMOTIONS`** is the seen-tracked channel, and every entry in it is **a
 * change that landed on a day**. `since` is that day, it is shown on the card, and
 * it gates: a user who arrived after it never sees the entry, so a fresh install
 * never gets a modal about last spring.
 *
 * There was briefly a second kind — evergreen orientation, no date gate — and it
 * is gone. Without the gate nothing ever stops such a card reaching people, which
 * makes it the only shape that can rot into a tip-of-the-day nobody reads. What Veld
 * *is* belongs in `IDENTITY` above, which is derived from state and un-shows itself.
 *
 * Adding an entry is a *decision with a cost*, not a step in a checklist:
 * these interrupt people. Promote a change that alters how someone works — a new
 * pane kind, a new way to move between worktrees, a default that flipped. Do not
 * promote a fix, a flag, a perf win, or a feature only the person who shipped it
 * will ever look for. See `docs/promotions.md`; `/ship` asks the question at the
 * point where the answer is actually known.
 *
 * **Write the outcome, not the mechanism.** The headline is what the reader can
 * now do, or stop doing — to them, in their words. The body says what changes
 * about their day, and only then where to look. Never open with "Veld now…", a
 * feature name, or a description of the UI: the reader does not want a feature,
 * they want their afternoon back.
 *
 *     ✗  Each worktree shows a glyph for what its terminals have to say.
 *     ✓  Walk away from a running agent. The worktree that needs you says so.
 *
 * The check that catches it: if the sentence would still read as true to
 * somebody who will never use the feature, it is describing the product instead
 * of their day. Rewrite it starting from "you".
 *
 * Two rules with teeth, both of them about ids:
 *
 * - **An id is never renamed and never reused.** It is the string the daemon
 *   persists state against. Renaming re-promotes the entry to every existing
 *   user; reusing a retired one silently suppresses the new promotion for
 *   everyone who saw the old one.
 * - **Retiring is deleting.** An id that disappears from this file is inert for
 *   every user who has state for it. Delete entries once they have stopped being
 *   news — otherwise their copy sits in the single-file bundle forever.
 *
 * **Append new entries to the end of `PROMOTIONS`.** Everything ships on the day
 * it ships, so a release adding two cards has two cards sharing a `since` — and
 * the history view breaks that tie by reverse array order, which makes the last
 * element the newest thing. An entry inserted into the middle therefore reads as
 * older than the card below it (measured: second of three, under an older card).
 */

import type { Promotion, Section } from "./model";

export const IDENTITY: Section[] = [
  {
    id: "identity-agent-native",
    eyebrow: "Agent-native",
    headline: "No code editor. Deliberately.",
    body: "Your agent writes the code. Veld runs everything around it — terminals, dev servers, git worktrees, and the browser you check them in.",
    glyph: "terminal",
  },
  {
    id: "identity-parallel",
    eyebrow: "Parallel by default",
    headline: "Five branches, none of them waiting.",
    body: "Every git worktree keeps its own panes — terminals and live browser views, side by side — so changing task never means tearing one down.",
    glyph: "panes",
  },
  {
    id: "identity-devtools",
    eyebrow: "Dev tools, promoted",
    headline: "Test it small, then test it real.",
    body: "Put a phone-sized viewport next to your terminal, then share the running app to an actual device with one link.",
    glyph: "device",
  },
];

export const PROMOTIONS: Promotion[] = [
  {
    id: "worktree-inbox",
    since: "2026-08-12",
    eyebrow: "New",
    headline: "Stop watching panes that don't need you",
    body: "Walk away from a running agent or a long build. When one needs you, fails, or finishes, its worktree says so — and points at the tab it happened in.",
    glyph: "terminal",
  },
  {
    // A trust primer as much as a feature announcement: the first time a card
    // labelled with a project's name appears in this dialog, the reader should
    // already know that somebody other than Veld can push one through. It is
    // still news — it landed on a day, and the people who need telling are the
    // ones who were already here. A fresh install after this date meets project
    // cards as an ordinary part of the channel, with the attribution on every one.
    id: "project-news",
    since: "2026-08-12",
    eyebrow: "From your team",
    headline: "Hear it from your team, not a failure",
    body: "When somebody changes how your project runs, their note reaches you once — marked with the project's name, and kept in What's new if you close it.",
    glyph: "inbox",
  },
  {
    id: "browser-find-in-page",
    since: "2026-08-13",
    eyebrow: "New",
    headline: "Search available for embedded browsers",
    body: "Find text on the page you're viewing without leaving Veld — see the match count and step through hits with Enter or the arrows.",
    glyph: "panes",
  },
  {
    // The button is visible in the top bar; what it *covers* is not. Nobody
    // guesses that it holds through a closed lid, and — the reason this card
    // exists at all — nobody would connect a dead overnight run on a MacBook to
    // `veld self setup privileged`. That is the half a reader cannot find alone.
    id: "keep-awake",
    since: "2026-08-13",
    eyebrow: "New",
    headline: "Close the lid, agent keeps running",
    body: "Hold this machine awake from the cup beside search — 30 minutes, a few hours, or no limit. On a Mac on battery a shut lid also needs veld self setup privileged.",
    glyph: "device",
  },
  {
    id: "focus-mode",
    since: "2026-08-13",
    eyebrow: "New",
    headline: "Go quiet for a while, miss nothing",
    body: "One click in the top bar and the bell, the toasts, and the OS banners stop. The worktree rail still shows what happened while you were quiet.",
    glyph: "inbox",
  },
  {
    // Two things nobody would find on their own, which is what earns the card. A
    // notification that crosses projects only shows itself when it happens — and
    // until now it arrived titled "Veld" and did nothing when clicked. The project
    // column ships **off**, so without a mention it is a surface that exists for
    // nobody. The selector's own changes are discoverable on the first click and
    // are not why this is here. `inbox`, like the two other cards about being told
    // something.
    id: "multi-project-parallelism",
    since: "2026-08-13",
    eyebrow: "New",
    headline: "Handle multiple projects better in parallel",
    body: "An agent waiting in a project you are not looking at says so, and clicking through takes you there. Turn on the project column for ⌘1…⌘9.",
    glyph: "inbox",
  },
  {
    // A **default that flipped**, which is the category this channel exists for:
    // it happens *to* the reader, with no action of theirs. A share started
    // from the dashboard says nothing about the hold, unlike `veld network share`,
    // which prints an `Awake:` line.
    //
    // A second card about keep-awake two days after `keep-awake` is real budget
    // spent, and it is spent knowingly: default-on *and* silent is the one
    // combination that cannot be defended. It also reaches two cohorts the
    // earlier card never did — anyone who installed on or after its `since` (the
    // date gate auto-reads it) and anyone who dismissed rather than read it.
    //
    // Framed from what the reader can now stop doing. Not "Veld now arms
    // keep-awake while sharing", which is the mechanism, and not a scene about
    // a demo dying mid-call, which is a beat of drama in place of a capability.
    id: "keep-awake-while-sharing",
    since: "2026-08-14",
    eyebrow: "New",
    headline: "Share a link and walk away",
    body: "This machine stays awake while you're sharing, and lets go when the share ends. Two hours on mains, half an hour on battery — both in Settings → Keep awake.",
    glyph: "device",
  },
  {
    // **A new way to move around**, which is the category with the clearest
    // claim on this channel — and one nobody discovers by looking, because a
    // keyboard shortcut has no affordance on screen to notice. The whole set
    // earns one card, not one per chord: what changes about the reader's day is
    // that Veld is drivable from the keyboard at all, and the individual chords
    // are what the overview is for.
    //
    // The id is free despite an earlier attempt using it: that card was reverted
    // inside its own PR (#315) and never reached a release, so no daemon has
    // ever persisted state against it. Its copy — "Navigate faster thanks to
    // more shortcuts" — is also the failure this file warns about: "more
    // shortcuts" is a fact about the product, and reads as true to somebody who
    // will never press one.
    //
    // ⌘/ rather than "the ⋯ menu → Shortcuts": pointing at a shortcut with a
    // shortcut is the one place that reads as a demonstration rather than a
    // direction, and it is the chord most worth keeping.
    id: "keyboard-shortcuts",
    since: "2026-08-18",
    eyebrow: "New",
    headline: "Drive Veld without reaching for the mouse",
    body: "⌃Tab steps tabs, ⌥Tab steps worktrees, and Shift reverses both — from inside a terminal or a browser pane too. Press ⌘/ for the full list.",
    glyph: "panes",
  },
  {
    // **A new capability with daily reach, and no way to find it.** The test in
    // this file's header is "would they otherwise find it" — and here the answer
    // is emphatically no in a way that is worse than usual: both gestures
    // *silently did nothing* before. Somebody who tried ⌘V with a screenshot
    // once, or dropped a file on a pane once, learned that Veld does not do that
    // and will never try again. A card is the only thing that reaches them.
    //
    // **Scope is the whole ⌘ family, not just the image.** The line-editing chords
    // on their own are a fix — a chord that should always have worked — and a fix
    // is not promotable. Bundled with the paste and the drop they stop being a fix
    // and become the thing the card is actually about: a pane now behaves like the
    // terminal you came from, so the habits you already have transfer.
    //
    // The headline is the maintainer's, chosen over "Your terminal's ⌘ keys are
    // back" with the objection on the table and overruled deliberately: it names
    // nothing, so by this file's own check ("would it read as true to somebody who
    // will never use the feature") it describes the product rather than the
    // reader's day, and the body carries the whole informational load. Recorded
    // because the next person to write a card here will read these as examples —
    // this one is a judgment call, not the pattern to copy.
    id: "terminal-file-input",
    since: "2026-08-18",
    eyebrow: "New",
    headline: "Terminal convenience is back",
    body: "⌘←/⌘→/⌘⌫ edit the line the way they do everywhere else, and ⌘V or a dropped file hands an agent the picture or the path itself.",
    glyph: "terminal",
  },
  {
    // **A new capability, and the reader has no way to discover it.** Before this,
    // reading a file an agent wrote meant leaving for Chrome — so the habit people
    // have is "switch apps", and nothing in the IDE would ever tell them to stop.
    // That is the "would they otherwise find it" test answered no.
    //
    // **The headline names the capability, at the maintainer's direction, with this
    // file's own outcome-first rule on the table and overruled deliberately.** By
    // that rule it should read as something the reader can stop doing ("Stop
    // leaving Veld to read a file", which is what this card said first). The
    // objection to the version that shipped is the documented one: it would read as
    // true to somebody who will never use the feature, so it describes the product
    // rather than the reader's day, and the body carries the whole informational
    // load. Recorded because the next person to write a card here will read these
    // as examples — this is a judgment call, like `terminal-file-input` above, not
    // the pattern to copy.
    id: "local-files-in-panes",
    since: "2026-08-20",
    eyebrow: "New",
    headline: "Open local HTML files in a browser pane",
    body:
      "The deck or report your agent just wrote opens beside the terminal: run open deck.html, or pick it from the recent list. It reloads when the file changes.",
    glyph: "panes",
  },
  {
    // A judgment call, and the reasoning rather than just the verdict, because
    // "no" is the expected answer here and this is a narrow audience: only
    // somebody building a mobile layout against the safe area wants it. Promoted
    // anyway on the two tests the doc sets — it is a capability that did not exist
    // (the variables read `0px` at every preset before this), and it lives inside
    // a menu, so the person who wants it would conclude Veld cannot do it rather
    // than find it. `browser-find-in-page` is the precedent for a browser-pane
    // capability earning a card.
    //
    // **"Safe area" throughout, never "notch" or "bezel"**, even though the notch
    // is what the gutters are *for* and the docs use the word freely to explain
    // the landscape asymmetry. Here it would mislead: those words describe drawn
    // device chrome, which this deliberately does not add (see
    // `browserViews.js` — a native view paints over any DOM inside its own rect,
    // so a drawn notch would need the view's rect to shrink, changing the very
    // viewport under test). A card promising a notch and delivering four CSS
    // variables spends the reader's one-time attention on a misunderstanding.
    // "Safe area" is also the name of the thing they will search for.
    //
    // The headline is otherwise the flattest true sentence that still starts from
    // the reader. "Stop guessing where the safe area is" was the first draft and
    // is the mini-narrative the doc names: a struggle and a relief, where the
    // capability alone reads faster.
    id: "browser-safe-area-insets",
    since: "2026-09-02",
    eyebrow: "New",
    headline: "Test a safe-area layout without a phone",
    body:
      "A header or bottom bar pinned to the safe area can be checked without a handset — emulate a phone and the page reads the same insets a real one reports.",
    glyph: "device",
  },
  {
    // **A fix, and promoted anyway** — which the header above says not to do, so
    // it owes an argument. What changed is not that a bug stopped happening; it
    // is that a default people plan around moved. "Keep detached shells for 30
    // minutes" measured the *socket*, and a socket drops when the lid closes, so
    // the honest advice until now was "do not walk away from a build" — and the
    // workaround people reached for was winding that setting up to a week, which
    // then really does leave shells running long after they quit. That is a
    // habit, and a habit somebody has to be told to drop is what this channel is
    // for.
    //
    // The headline names the lid because that is the case people have lost work
    // to. "Your terminals now outlive a dropped connection" was the first draft
    // and opens on the product with the mechanism in it, which is the failure the
    // header describes twice.
    id: "shells-outlive-a-dropped-socket",
    since: "2026-09-03",
    eyebrow: "Changed",
    headline: "Sleep the laptop without losing a shell",
    body:
      "A closed lid, an update, a connection that dropped — the terminal is still there when you get back. Shells last while Veld is open, not 30 minutes past a drop.",
    glyph: "terminal",
  },
  {
    // **Promoted because of where it lives, not what it does.** The create
    // dialog's other new sources (an existing local branch, a remote branch)
    // are visible the moment you open it — a "Start from" select at the top —
    // so nobody needs telling. The spin-off is the half that sits in a *row's*
    // ⋯ menu, which is a place people open to rename and to bin and otherwise
    // never read, and it is the half that changes what you do: a dirty tree
    // stops being a reason to stash before trying a second approach.
    //
    // The headline starts from the reader's work rather than from the feature.
    // "Spin off a worktree, changes included" was the first draft and opens on
    // the mechanism; "Stop stashing before you try something else" was the
    // second and is the struggle-then-relief shape the doc names.
    //
    // The **body** opened on the menu item, which is the same failure one level
    // down — the doc's order is what changes about your day first, where to look
    // second. It now states the outcome and names the menu item last.
    //
    // `panes` is the closest fit in a deliberately closed four-glyph set — none
    // of them means "checkout", and adding a fifth is a new icon choice rather
    // than a copy decision.
    id: "worktree-spin-off",
    since: "2026-09-07",
    eyebrow: "New",
    headline: "Take your uncommitted work to a new branch",
    body:
      "A second checkout starts exactly where one you are working in is — staged, unstaged and untracked files and all. Spin off…, in a worktree's ⋯ menu.",
    glyph: "panes",
  },
  {
    // A default that flipped, which is the shape this channel is for: nobody
    // goes looking for it, and everybody sees their tabs change. The headline
    // is the question the rail now answers rather than the sequence it parses,
    // and the body spends its last clause on the opt-out because somebody whose
    // `label` was the landmark needs to know it is still available.
    id: "pane-tabs-name-the-task",
    since: "2026-09-09",
    eyebrow: "Changed",
    headline: "Know which agent pane is on which task",
    body:
      "A pane your project declares now takes the title its tool sets, so four Claude tabs read as four tasks. Pin one back with fixed_label in veld.json.",
    glyph: "panes",
  },
  {
    // **Promoted because the way you start work changed.** Not a new field: the
    // create dialog can now be asked for by the task rather than by the name —
    // and the habit that replaces (name a checkout, open it, find the agent
    // pane, type the task) is one nobody drops without being told the shorter
    // route exists.
    //
    // Note the dialog's *literal* first question is now which mode to use
    // (`worktree.newMode`, default `ask`), so the card deliberately does not
    // claim what the first field is — an earlier draft of this comment did, and
    // stopped being true one commit later.
    //
    // The headline says what the reader now does; "Start a worktree with a
    // prompt, not a name" was the first draft and describes the dialog instead
    // — the reader does not experience a field being optional, they experience
    // not having to think of a name.
    //
    // **And it has to be true for a project that declares no agent panes.** The
    // prompt half of that dialog only renders where there are agents to offer,
    // and a card shipped to everyone that opens on "pick an agent, describe the
    // job" promotes a control some readers do not have. The optional name is the
    // half that is universal, so it leads; the prompt is named as the thing you
    // get *where* your project declares agents. Gating the card on config was
    // the alternative and there is no mechanism for it — the channel ships one
    // static list to every user, which is a good reason for its cards to be
    // about veld rather than about your veld.json.
    //
    // `terminal` rather than `panes`: what arrives is an agent already running
    // in one, and `panes` is the spin-off card's glyph two rows up.
    id: "new-worktree-prompt",
    since: "2026-09-09",
    eyebrow: "Changed",
    headline: "Create a worktree without naming it",
    body:
      "Nothing in that dialog is required any more, the name included. Where your project declares agent panes, describe the job and one starts on it.",
    glyph: "terminal",
  },
  {
    // A default that flipped, and the shape this channel is for on both counts:
    // it happens *to* the reader with no action of theirs, and the control that
    // undoes it is one nobody would go looking for — a settings row about a
    // dialog you only see when it is already in front of you.
    //
    // The headline is what stops happening, not what the app now computes. "Veld
    // Desktop offers updates less often" was the first draft and opens on the
    // product; the ripening rule and the version count are mechanism and belong
    // in the setting's own help text, which is where the body points.
    //
    // `inbox`, like the other cards about being told something — this one is
    // about being told it less.
    id: "update-frequency-tiers",
    since: "2026-09-11",
    eyebrow: "Changed",
    headline: "Get asked about updates once a day at most",
    body:
      "Update prompts now wait for a release to settle, and come at most once a day. Want them sooner, or rarer? Settings, under How eagerly to offer updates.",
    glyph: "inbox",
  },
  {
    // "A new way to move between worktrees" — the doc's own first example of
    // what this channel is for, and the sequel to `worktree-inbox`: that card
    // gave people permission to walk away, and this one is how they come back.
    // Nobody goes looking for it, because until now the answer to "who needs me"
    // was a glyph you had to have the right project selected to see.
    //
    // The headline is the move, not the control: "A Next unread button in the bar"
    // was the first draft and opens on the mechanism, which is the failure this
    // doc spends a page on. No chord in it either — `keyboard-shortcuts` already
    // established that Veld has them, and a key in a headline is a thing to
    // learn rather than something to go and do.
    //
    // `inbox`, like the rest of the being-told family: this is the same news the
    // rail carries, with somewhere to put it.
    id: "next-button",
    since: "2026-09-16",
    eyebrow: "New",
    headline: "Go straight to the agent waiting on you",
    body:
      "Agents running in three projects, and one of them is stuck on a question. The Next button, at the end of the top bar, takes you to it — then to the one after.",
    glyph: "inbox",
  },
  {
    // The third of the being-told family, and the one that reaches past the
    // window: `next-button` answers "where", this answers "is there anything" with
    // Veld behind another app. Nobody finds it by looking — a Dock badge is only
    // noticed once it is there, and without this card the first sighting is an
    // unexplained red number.
    //
    // Flat on purpose: the capability, then the control. The body names the app
    // and the platform because cards have no audience filter: a browser-tab
    // reader and a Linux desktop user get this card too, and have no Dock.
    id: "dock-badge",
    since: "2026-09-28",
    eyebrow: "New",
    headline: "See from the Dock when something needs you",
    body:
      "On a Mac, Veld Desktop's Dock icon counts what waits for you: an agent with a question, a job that finished or failed. Prefer a dot? Settings, Dock icon badge.",
    glyph: "inbox",
  },
  {
    // Small with outsized daily reach, and a choice nobody would go looking for:
    // the marker style is a settings row, and the reason to change it — a
    // collapsed rail where the alias is gone and the marker is the row's only
    // name — is only obvious once you have tried it.
    //
    // The headline is what you can now do with the rail collapsed; "Pixel markers"
    // was the first draft and names the mechanism. The in-place half of this
    // announcement is the `pixel-markers` highlight on the picker itself
    // (`highlights/content.ts`), so the body only has to say where to look.
    //
    // `panes`, the layout glyph: the change is to how the rail looks, and the set
    // has no marker glyph — growing it for one card is what `GLYPH_NAMES` says
    // not to do.
    id: "pixel-markers",
    since: "2026-09-28",
    eyebrow: "New",
    headline: "Spot worktrees in a collapsed sidebar",
    body:
      "Choose Pixels as the marker and each worktree gets a small pattern in its colour. Switch it when you create one, or with Change marker… in its menu.",
    glyph: "panes",
  },
  {
    // A new pane kind, which is the category this channel exists for — and two of
    // its three ways in are invisible until somebody tells you: clicking a path in
    // a terminal changed what it does, and an agent can now open a file *for* you.
    // The copy-a-reference half is what makes it more than a viewer, so it is the
    // half the body ends on.
    //
    // From "you": what you stop doing is leaving Veld to read what an agent wrote.
    // Not "Veld now has a file pane", which is true for somebody who never opens one.
    id: "file-pane",
    since: "2026-10-06",
    eyebrow: "New",
    headline: "Read your agent's plan next to its terminal",
    body: "Click a path in a terminal, or let the agent open it for you. Markdown, CSVs and code show beside it — select lines to copy a reference back.",
    glyph: "panes",
  },
  {
    // The maintainer asked for it, as "Native outfit integration". Shown to
    // everybody, so the body opens by naming who it is for: somebody who does not
    // use outfit reads one line and is done.
    id: "outfit-profiles",
    since: "2026-10-22",
    eyebrow: "Native outfit support",
    headline: "Give each worktree its own outfit profile",
    body: "Using outfit? Pick a profile when you create a worktree, or switch from the shirt by the project selector. Running agents read it once restarted.",
    glyph: "terminal",
  },
  {
    // A default that flipped: a worktree an agent hands off used to sit until you
    // opened it, and now its agent is already working. Somebody who relied on
    // reading the prompt first needs to hear where the switch went, which is the
    // half the body ends on.
    id: "handoffs-start-at-once",
    since: "2026-11-04",
    eyebrow: "Changed",
    headline: "Find handed-off tasks already underway",
    body: "When an agent hands you a task as a new worktree, its agent starts at once. Open the worktree to find it working — or read prompts first: Settings, Git.",
    glyph: "terminal",
  },
  {
    // The maintainer asked for this one: a cleanup that ships switched on deletes
    // files nobody asked it to, so everybody hears about it once, with the switch.
    // It deletes only what git ignores, but a worktree restored afterwards needs a
    // reinstall — the body says what goes, so nobody is surprised by that.
    //
    // From "you": what you get back is disk. Not "trash cleanup", the mechanism.
    // `inbox`, the default: nothing in the closed set is a disk.
    id: "trash-cleanup",
    since: "2026-11-04",
    eyebrow: "On by default",
    headline: "Get your disk back from binned worktrees",
    body: "A day after you trash a worktree, its large gitignored files — dependencies, build output, local data — are deleted. Set the wait or sizes in Settings, General.",
    glyph: "inbox",
  },
  {
    // A workflow that changed shape: Create used to hold the dialog open, with a
    // spinner on the button, for the whole fetch and post-checkout hook. Now it
    // closes on the click and you stay where you were, so somebody who used to
    // wait there needs to hear where the new worktree went — the row it drops
    // into, and the toast when it is ready.
    //
    // `panes`: the closest in the closed set to a row in the rail.
    id: "create-without-waiting",
    since: "2026-12-10",
    eyebrow: "Changed",
    headline: "Keep working while a worktree is made",
    body: "Create no longer waits for the checkout. The dialog drops into its new row and its agent starts on your prompt once it's ready. Carry on where you are.",
    glyph: "panes",
  },
];
