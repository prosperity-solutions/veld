//! Creating worktrees with [git-cow](https://github.com/gabrielkoerich/git-cow)
//! when it is installed (`worktree.gitCow`).
//!
//! git-cow makes a new worktree an APFS copy-on-write clone of a *template*
//! checkout, gitignored directories (node_modules, build output) included, so a
//! checkout and its install cost a fraction of the disk a plain `git worktree add`
//! does. Veld never installs it; it only uses it when it finds it.
//!
//! Four facts about git-cow 0.6.0 shape everything here, all read from its
//! source. Older releases are not supported: one that reads only `cow.template`
//! or prints no path after a clone would be misread.
//!
//! - **Any option it does not know** — `--`, `--track`, `--no-track` — makes it
//!   hand the whole call to plain `git worktree add` *without cloning*, exit 0.
//!   So [`CreateSpec::cow_args`] passes only `-b`, a path and a commit-ish, and
//!   says through `-c branch.autoSetupMerge=…` what the flags would have said.
//!   `-c` reaches git-cow's own git calls through `GIT_CONFIG_PARAMETERS`.
//! - **The template is a registered, detached worktree.** `git worktree list`
//!   shows it, so [`is_template`] is how every listing leaves it out.
//! - **It falls back to plain git itself** when cloning fails for any reason
//!   short of a refusal — a volume that cannot clone, a template it could not
//!   refresh — and says so on stderr with exit 0. Veld logs that, reports it in
//!   the create response, and never adds a retry of its own: an installed git-cow
//!   that fails is an error the user sees, not a checkout that quietly costs ten
//!   times the disk.
//! - **It fills the checkout with `reset --hard`**, after `worktree add
//!   --no-checkout`, so git never runs the repository's `post-checkout` hook.
//!   [`add`] runs it, as plain `git worktree add` would have: outfit's default
//!   profile, LFS and lefthook all hang off it.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use tracing::warn;
use veld_core::db::GitCowMode;
use veld_core::user_path::cached_user_path;

use super::desktop::git;

/// The directory component git-cow puts every template under, by default and in
/// the monorepo's pinned location alike. git-cow's own `is_template` checks the
/// same component.
const TEMPLATE_DIR: &str = ".git-cow";

/// How a new worktree is created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CreateTool {
    /// `git worktree add`, exactly as before git-cow support existed.
    Git,
    /// `git cow add`, with the git-cow binary found at `bin`.
    Cow { bin: PathBuf },
}

/// Pick the tool. Pure, so every combination is a unit test rather than a
/// machine setup.
///
/// `GIT_COW=0` is git-cow's own off switch; honouring it here too means Veld
/// does not pass git-cow-only arguments (`-c cow.base`, no `--track`) to a
/// git-cow that is about to ignore them and run plain git.
pub(super) fn select(
    mode: GitCowMode,
    git_cow_env: Option<&str>,
    found: Option<PathBuf>,
) -> CreateTool {
    match (mode, git_cow_env, found) {
        (GitCowMode::Off, _, _) | (_, Some("0"), _) | (_, _, None) => CreateTool::Git,
        (GitCowMode::Auto, _, Some(bin)) => CreateTool::Cow { bin },
    }
}

/// Find the git-cow binary: on `path` first, then at `~/.cargo/bin/git-cow`,
/// where `cargo install` puts it and which a GUI-launched process's PATH often
/// lacks.
pub(super) fn find(path: &str, home: Option<&Path>) -> Option<PathBuf> {
    // A relative entry (`.`, or the empty one a stray `::` makes) would resolve
    // against whatever directory the daemon happens to run in.
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("git-cow"))
        .chain(home.map(|h| h.join(".cargo/bin/git-cow")))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Whether a path `git worktree list` reports is a git-cow template rather than
/// a worktree anybody works in. Any `.git-cow` component marks one, the same
/// rule git-cow applies. A template configured elsewhere through `cow.base` is
/// not recognised here; see [`template_base`] for why Veld never sets one that
/// lacks the component.
pub(super) fn is_template(path: &str) -> bool {
    Path::new(path)
        .components()
        .any(|c| matches!(c, Component::Normal(n) if n == TEMPLATE_DIR))
}

/// Whether git-cow's lock file sits beside `path`. git-cow keeps one next to
/// every template, so this also marks a template a repository's `cow.base` put
/// somewhere without a `.git-cow` component. A file check, so it is the caller's
/// to make, after the pure [`parse_worktree_list`](super::desktop) pass.
pub(super) fn has_template_lock(path: &Path) -> bool {
    path.file_name().is_some_and(|n| {
        path.with_file_name(format!(".{}.lock", n.to_string_lossy()))
            .exists()
    })
}

/// The templates in `git worktree list --porcelain` output that a new worktree
/// may share, in a stable order: detached, under a `.git-cow` directory, not the
/// main checkout, and not named like it. git-cow's default template,
/// `.git-cow/<repo>`, fails the last test on purpose (see [`template_base`]).
pub(super) fn shareable_templates(porcelain: &str) -> Vec<PathBuf> {
    let mut main_name = None;
    let mut out = Vec::new();
    for (i, block) in porcelain.split("\n\n").enumerate() {
        let Some(path) = block.lines().find_map(|l| l.strip_prefix("worktree ")) else {
            continue;
        };
        let path = PathBuf::from(path);
        if i == 0 {
            main_name = path.file_name().map(ToOwned::to_owned);
            continue;
        }
        let detached = block.lines().any(|l| l == "detached");
        if detached
            && is_template(&path.to_string_lossy())
            && path.file_name().is_some()
            && path.file_name() != main_name.as_deref()
        {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Where the template for a new worktree lives (`cow.base`), or `None` to leave
/// it to git-cow because the repository configures `cow.base` itself.
///
/// One template per repository, whatever layout created it: a template already
/// registered — say the monorepo's `<main>/.claude/worktrees/.git-cow/template`
/// from `pnpm run wt create` — is reused, so the repository is held once rather
/// than once per tool. Only without one does Veld derive
/// `<checkout parent>/.git-cow/<name>`, `name` being the project slug. Named
/// for the repository, because a create may pass its own path and two
/// repositories' checkouts can share a parent: git-cow reuses any detached,
/// locked template it is pointed at, so a shared name would copy one
/// repository's ignored directories into the other's worktrees. Not git-cow's
/// default `.git-cow/<repo>` either: a template whose basename is the main
/// checkout's is confused with it by tools that match worktrees by basename,
/// and the slug's hash suffix keeps the two apart.
///
/// `registered` must already hold only templates on the new checkout's volume:
/// git-cow cannot clone across volumes, and falls back to plain git when asked.
pub(super) fn template_base(
    configured: bool,
    registered: &[PathBuf],
    storage: &Path,
    name: &str,
) -> Option<PathBuf> {
    if configured {
        return None;
    }
    Some(
        registered
            .first()
            .cloned()
            .unwrap_or_else(|| storage.join(TEMPLATE_DIR).join(name)),
    )
}

/// What a new worktree should be, independent of the tool that creates it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CreateSpec {
    /// `-b <branch>`: the branch to create, or `None` to check out `start`.
    pub new_branch: Option<String>,
    pub path: String,
    /// The commit-ish to start from, or to check out.
    pub start: Option<String>,
    /// Whether a created branch tracks `start`. For plain git, `true` is
    /// `--track` and `false` leaves git's default (a remote start point is
    /// tracked); for git-cow, `true` is `branch.autoSetupMerge=always` and
    /// `false` tracks nothing. See [`Self::cow_args`].
    pub track: bool,
}

impl CreateSpec {
    /// The `git worktree add` argv, as Veld has always built it.
    pub fn git_args(&self) -> Vec<String> {
        // Destructured in both builders, so a new field does not compile until
        // each tool has been told what to do with it.
        let Self {
            new_branch,
            path,
            start,
            track,
        } = self;
        let mut a: Vec<String> = vec!["worktree".into(), "add".into()];
        if *track {
            a.push("--track".into());
        }
        if let Some(b) = new_branch {
            a.extend(["-b".into(), b.clone()]);
        }
        a.extend(["--".into(), path.clone()]);
        a.extend(start.clone());
        a
    }

    /// The `git cow add` argv.
    ///
    /// No `--`, no `--track`: either would send git-cow to plain git without
    /// cloning (see the module docs). Dropping `--` is safe because `path` is
    /// absolute and the branch and start point are validated never to begin with
    /// `-`. Tracking is said with `branch.autoSetupMerge` instead, so it holds from
    /// the moment git creates the branch — unsetting it afterwards would leave a
    /// branch tracking `origin/main` behind an interrupted clone. A new branch
    /// tracks nothing, unless it checks out a remote branch (`track`), which keeps
    /// following that branch exactly as `--track` did.
    pub fn cow_args(&self, base: Option<&Path>) -> Vec<String> {
        let Self {
            new_branch,
            path,
            start,
            track,
        } = self;
        let merge = if *track { "always" } else { "false" };
        let mut a: Vec<String> = vec!["-c".into(), format!("branch.autoSetupMerge={merge}")];
        if let Some(base) = base {
            a.extend(["-c".into(), format!("cow.base={}", base.display())]);
        }
        a.extend(["cow".into(), "add".into()]);
        if let Some(b) = new_branch {
            a.extend(["-b".into(), b.clone()]);
        }
        a.push(path.clone());
        a.extend(start.clone());
        a
    }
}

/// What git-cow did for a create, in the create response.
#[derive(Debug, Serialize)]
pub(super) struct Report {
    /// The template git-cow was pointed at, or `None` when the repository's
    /// own `cow.base` chose it. Set on a fallback too, when nothing was cloned.
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    /// Why the checkout is not a copy-on-write clone, when git-cow ran plain
    /// `git worktree add` instead (the volume cannot clone, say): git-cow's own
    /// notice when it printed one. The checkout exists either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    /// Why the repository's `post-checkout` hook failed, when it did. The
    /// checkout exists either way; plain `git worktree add` would have failed
    /// the create here, but by then git has already made the checkout too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_checkout_error: Option<String>,
}

/// Create the checkout with `git cow add`.
///
/// Run from `repo_root`, the main checkout: git-cow treats its working directory
/// as the repository, and copies that checkout's gitignored directories into the
/// template at most hourly — the main checkout's node_modules are the ones worth
/// sharing. git-cow's directory goes first on `PATH` unless `PATH` already finds
/// that binary, because `git cow` only resolves a `git-cow` on it.
///
/// A failure is returned as git-cow's stderr, never retried with plain git.
pub(super) async fn add(
    bin: &Path,
    repo_root: &Path,
    checkout: &Path,
    template_name: &str,
    spec: &CreateSpec,
) -> Result<Report, String> {
    let base = template_for(repo_root, checkout, template_name).await;
    let args = spec.cow_args(base.as_deref());
    let user_path = cached_user_path().await;
    let path = match bin.parent() {
        // Found from the `~/.cargo/bin` fallback (or handed in): put it first.
        Some(dir) if find(&user_path, None).as_deref() != Some(bin) => std::env::join_paths(
            std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&user_path)),
        )
        .map_err(|e| format!("git-cow's directory cannot go on PATH: {e}"))?,
        // Found on PATH already: the user's PATH, untouched, resolves it.
        _ => user_path.into(),
    };
    let output = tokio::process::Command::new("git")
        .args(&args)
        .current_dir(repo_root)
        .env("PATH", path)
        // Same four as `git_raw_with_index` strips, for the same reason.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .await
        .map_err(|e| format!("failed to run git cow: {e}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let stderr = stderr.trim();
        // Named, because the person reading it may never have heard of git-cow.
        let why = if stderr.is_empty() {
            format!("git cow add failed with {}", output.status)
        } else {
            stderr.to_owned()
        };
        return Err(format!(
            "git-cow could not create the worktree (Settings → Git → Copy-on-write \
             worktrees, worktree.gitCow; Off uses plain git): {why}"
        ));
    }
    // A clone is told positively: git-cow prints the new worktree's path on
    // stdout after a clone, and nothing there when it handed the call to plain
    // git. The stderr notice is only the reason, so a reworded notice in a later
    // git-cow cannot make a full checkout pass for a clone (and run its
    // post-checkout hook twice).
    let stdout = String::from_utf8_lossy(&output.stdout);
    let cloned = stdout
        .lines()
        .next_back()
        .is_some_and(|l| Path::new(l.trim()) == checkout);
    let fallback = (!cloned).then(|| {
        fallback_notice(&stderr).map_or_else(
            || "git-cow reported no clone, so this is a plain git worktree".to_owned(),
            str::to_owned,
        )
    });
    let mut post_checkout_error = None;
    match &fallback {
        // Plain git made this checkout, and ran the hook itself.
        Some(notice) => warn!("create worktree {}: {notice}", checkout.display()),
        None => {
            // Before the hook, so nothing it builds sees another checkout's cache.
            let dir = checkout.to_path_buf();
            if let Err(e) = tokio::task::spawn_blocking(move || drop_next_caches(&dir)).await {
                warn!("git-cow: clearing .next in {}: {e}", checkout.display());
            }
            if let Err(e) = post_checkout(checkout).await {
                warn!(
                    "create worktree {}: post-checkout hook: {e}",
                    checkout.display()
                );
                post_checkout_error = Some(e);
            }
        }
    }
    Ok(Report {
        template: base.map(|b| b.to_string_lossy().into_owned()),
        fallback,
        post_checkout_error,
    })
}

/// Run `post-checkout` the way `git worktree add` does: from the new checkout,
/// with the null commit as the previous HEAD and the branch-checkout flag set,
/// and no `GIT_DIR` in its environment. Not `git hook run`: that exports
/// `GIT_DIR`, so git in a hook's subdirectory sees the subdirectory as the top
/// level and a `git clone` inside the hook inherits it — and it needs git 2.36.
async fn post_checkout(checkout: &Path) -> Result<(), String> {
    const NULL: &str = "0000000000000000000000000000000000000000";
    // `--git-path` honours `core.hooksPath`; a relative answer is relative to
    // the checkout, where it was asked and where git runs hooks from.
    let hook = checkout.join(
        git(
            checkout,
            &["rev-parse", "--git-path", "hooks/post-checkout"],
        )
        .await?,
    );
    // git skips a hook that is missing or not executable, and so does this.
    if !is_executable(&hook) {
        return Ok(());
    }
    let head = git(checkout, &["rev-parse", "HEAD"]).await?;
    let output = tokio::process::Command::new(&hook)
        .args([NULL, head.as_str(), "1"])
        .current_dir(checkout)
        // The global cache, not `cached_user_path_for`: plain `git worktree add`
        // runs the same hook under the PATH `git_raw_with_index` gives it, and
        // the two paths should not differ.
        .env("PATH", cached_user_path().await)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("could not run {}: {e}", hook.display()))?;
    if output.status.success() {
        return Ok(());
    }
    // git sends a hook's stdout to stderr, so a hook that explains itself on
    // stdout (lefthook does) still had its reason shown; keep both.
    let said = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr).trim(),
        String::from_utf8_lossy(&output.stdout).trim()
    );
    // The tail: a hook runner can print pages, and the end is where it says why.
    let lines: Vec<&str> = said.trim().lines().collect();
    let said = lines[lines.len().saturating_sub(20)..].join("\n");
    Err(if said.is_empty() {
        format!("{} exited with {}", hook.display(), output.status)
    } else {
        said.to_owned()
    })
}

/// [`template_base`] for a real repository: reads its git config and worktree
/// list, and keeps only the registered templates on `checkout`'s volume.
async fn template_for(repo_root: &Path, checkout: &Path, name: &str) -> Option<PathBuf> {
    // `cow.template` is git-cow's 0.1 name for `cow.base`, still honoured.
    let mut configured = false;
    for key in ["cow.base", "cow.template"] {
        configured |= git(repo_root, &["config", "--get", key])
            .await
            .is_ok_and(|v| !v.is_empty());
    }
    let storage = checkout.parent().unwrap_or(checkout);
    let mut registered: Vec<PathBuf> =
        match git(repo_root, &["worktree", "list", "--porcelain"]).await {
            Ok(porcelain) => shareable_templates(&porcelain)
                .into_iter()
                // git-cow refuses a detached checkout without its lock as somebody
                // else's, and that refusal would fail every create here.
                .filter(|t| has_template_lock(t) && same_volume(t, storage))
                .collect(),
            Err(_) => Vec::new(),
        };
    // The most recently warmed first: when Veld derived a template before a
    // repository script made its own, the one still in use wins, rather than
    // whichever path sorts first.
    registered.sort_by_key(|t| std::cmp::Reverse(warmed_at(t)));
    template_base(configured, &registered, storage, name)
}

/// When git-cow last warmed `template`, from the `.<name>.warmed` stamp beside it.
fn warmed_at(template: &Path) -> Option<std::time::SystemTime> {
    let name = template.file_name()?.to_string_lossy();
    std::fs::metadata(template.with_file_name(format!(".{name}.warmed")))
        .and_then(|m| m.modified())
        .ok()
}

fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// What git-cow printed when it gave up cloning and ran plain git instead, if it
/// did: from `git-cow:` to `, using git worktree add`. The reason in between
/// quotes git's own stderr, so it can span lines.
pub(super) fn fallback_notice(stderr: &str) -> Option<&str> {
    const TAIL: &str = ", using git worktree add";
    let start = stderr
        .match_indices("git-cow:")
        .map(|(i, _)| i)
        .find(|&i| i == 0 || stderr[..i].ends_with('\n'))?;
    let end = stderr[start..].find(TAIL)? + start + TAIL.len();
    Some(&stderr[start..end])
}

/// Delete the `.next` directories a clone brought along from the template.
///
/// Next.js keeps its dev and build caches there, keyed to the project root they
/// were built under, and whether it notices a cache built under another root is
/// unverified. Deleting one only costs a rebuild; serving another checkout's
/// output does not announce itself. Searched a few levels deep (`apps/web/.next`),
/// never inside `node_modules` or `.git`.
pub(super) fn drop_next_caches(checkout: &Path) {
    fn walk(dir: &Path, depth: u8) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            // `file_type` does not follow symlinks, so a linked directory is
            // neither deleted through nor walked into.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let path = entry.path();
            if name == ".next" {
                if let Err(e) = std::fs::remove_dir_all(&path) {
                    warn!("git-cow: could not remove {}: {e}", path.display());
                }
            } else if depth > 0 && name != "node_modules" && name != ".git" {
                walk(&path, depth - 1);
            }
        }
    }
    walk(checkout, 3);
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn bin() -> PathBuf {
        PathBuf::from("/opt/bin/git-cow")
    }

    #[test]
    fn auto_uses_git_cow_only_when_it_is_found() {
        assert_eq!(
            select(GitCowMode::Auto, None, Some(bin())),
            CreateTool::Cow { bin: bin() }
        );
        assert_eq!(select(GitCowMode::Auto, None, None), CreateTool::Git);
    }

    #[test]
    fn off_and_git_cow_0_use_plain_git_even_when_installed() {
        assert_eq!(select(GitCowMode::Off, None, Some(bin())), CreateTool::Git);
        assert_eq!(
            select(GitCowMode::Auto, Some("0"), Some(bin())),
            CreateTool::Git
        );
        // Only `0` switches it off, as in git-cow itself.
        assert_eq!(
            select(GitCowMode::Auto, Some("1"), Some(bin())),
            CreateTool::Cow { bin: bin() }
        );
    }

    #[test]
    fn find_prefers_path_then_cargo_bin() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let on_path = tmp.path().join("bin");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&on_path).unwrap();
        std::fs::create_dir_all(home.join(".cargo/bin")).unwrap();
        let exe = |p: &Path| {
            std::fs::write(p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let path = on_path.to_string_lossy().into_owned();

        assert_eq!(find(&path, Some(&home)), None);
        exe(&home.join(".cargo/bin/git-cow"));
        assert_eq!(
            find(&path, Some(&home)),
            Some(home.join(".cargo/bin/git-cow"))
        );
        exe(&on_path.join("git-cow"));
        assert_eq!(find(&path, Some(&home)), Some(on_path.join("git-cow")));
        // A relative entry is skipped, however it resolves.
        assert_eq!(find(".::bin", None), None);
    }

    #[test]
    fn a_file_that_is_not_executable_is_not_git_cow() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("git-cow"), "").unwrap();
        assert_eq!(find(&tmp.path().to_string_lossy(), None), None);
    }

    #[test]
    fn templates_are_recognised_by_their_git_cow_component() {
        assert!(is_template("/r/mono/.claude/worktrees/.git-cow/template"));
        assert!(is_template("/r/_worktrees/mono/.git-cow/mono"));
        assert!(!is_template("/r/_worktrees/mono/feature"));
        assert!(!is_template("/r/_worktrees/mono/.git-cowboy"));
    }

    #[test]
    fn only_a_detached_template_not_named_like_main_is_shared() {
        let porcelain = "worktree /r/mono\nHEAD a\nbranch refs/heads/main\n\n\
                         worktree /r/mono/.claude/worktrees/.git-cow/template\nHEAD b\ndetached\n\n\
                         worktree /r/_worktrees/mono/.git-cow/mono\nHEAD b\ndetached\n\n\
                         worktree /r/x/.git-cow/on-a-branch\nHEAD b\nbranch refs/heads/x\n\n\
                         worktree /r/a/.git-cow/template\nHEAD b\ndetached\n\n\
                         worktree /r/_worktrees/mono/feat\nHEAD c\nbranch refs/heads/feat\n";
        assert_eq!(
            shareable_templates(porcelain),
            vec![
                PathBuf::from("/r/a/.git-cow/template"),
                PathBuf::from("/r/mono/.claude/worktrees/.git-cow/template"),
            ]
        );
    }

    #[test]
    fn a_lock_file_beside_a_checkout_marks_a_template() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path().join("tpl");
        std::fs::create_dir(&t).unwrap();
        assert!(!has_template_lock(&t));
        std::fs::write(tmp.path().join(".tpl.lock"), "").unwrap();
        assert!(has_template_lock(&t));
    }

    #[test]
    fn an_existing_template_is_shared_before_one_is_derived() {
        let storage = Path::new("/r/_worktrees/mono");
        let existing = PathBuf::from("/r/mono/.claude/worktrees/.git-cow/template");
        assert_eq!(
            template_base(
                false,
                std::slice::from_ref(&existing),
                storage,
                "mono-1a2b3c4d"
            ),
            Some(existing)
        );
        let derived = template_base(false, &[], storage, "mono-1a2b3c4d").unwrap();
        assert_eq!(
            derived,
            PathBuf::from("/r/_worktrees/mono/.git-cow/mono-1a2b3c4d")
        );
        // Never the main checkout's basename.
        assert_ne!(derived.file_name().unwrap(), "mono");
        assert!(is_template(&derived.to_string_lossy()));
        // A repository that configures `cow.base` keeps it.
        assert_eq!(template_base(true, &[], storage, "mono-1a2b3c4d"), None);
    }

    fn spec(new_branch: Option<&str>, start: Option<&str>, track: bool) -> CreateSpec {
        CreateSpec {
            new_branch: new_branch.map(str::to_owned),
            path: "/w/feat".into(),
            start: start.map(str::to_owned),
            track,
        }
    }

    #[test]
    fn git_args_are_unchanged() {
        assert_eq!(
            spec(Some("feat"), Some("origin/main"), false).git_args(),
            [
                "worktree",
                "add",
                "-b",
                "feat",
                "--",
                "/w/feat",
                "origin/main"
            ]
        );
        assert_eq!(
            spec(Some("feat"), None, false).git_args(),
            ["worktree", "add", "-b", "feat", "--", "/w/feat"]
        );
        assert_eq!(
            spec(None, Some("feat"), false).git_args(),
            ["worktree", "add", "--", "/w/feat", "feat"]
        );
        assert_eq!(
            spec(Some("feat"), Some("origin/feat"), true).git_args(),
            [
                "worktree",
                "add",
                "--track",
                "-b",
                "feat",
                "--",
                "/w/feat",
                "origin/feat"
            ]
        );
    }

    #[test]
    fn cow_args_never_carry_an_option_git_cow_would_hand_to_plain_git() {
        let base = Path::new("/r/mono/.git-cow/template");
        for s in [
            spec(Some("feat"), Some("origin/main"), false),
            spec(Some("feat"), None, false),
            spec(None, Some("feat"), false),
            spec(Some("feat"), Some("origin/feat"), true),
        ] {
            let args = s.cow_args(Some(base));
            let add = args.iter().position(|a| a == "add").unwrap();
            let mut it = args[add + 1..].iter();
            while let Some(a) = it.next() {
                if a == "-b" {
                    it.next();
                } else {
                    assert!(!a.starts_with('-'), "{a} in {args:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_cow_branch_tracks_nothing_and_a_remote_checkout_still_tracks() {
        let base = Path::new("/t");
        assert_eq!(
            spec(Some("feat"), Some("origin/main"), false).cow_args(Some(base)),
            [
                "-c",
                "branch.autoSetupMerge=false",
                "-c",
                "cow.base=/t",
                "cow",
                "add",
                "-b",
                "feat",
                "/w/feat",
                "origin/main"
            ]
        );
        assert_eq!(
            spec(Some("feat"), Some("origin/feat"), true).cow_args(None),
            [
                "-c",
                "branch.autoSetupMerge=always",
                "cow",
                "add",
                "-b",
                "feat",
                "/w/feat",
                "origin/feat"
            ]
        );
    }

    #[test]
    fn fallback_notice_is_git_cows_own_line() {
        let err = "git-cow: warning: cloning failed (boom), so this worktree is not a \
                   copy-on-write clone, using git worktree add\nPreparing worktree";
        assert!(fallback_notice(err).is_some());
        assert_eq!(fallback_notice("Preparing worktree (new branch 'x')"), None);
        // git's stderr quoted inside the reason makes it several lines long.
        let multi = "git-cow: warning: cloning failed (git worktree add: Preparing worktree\n\
                     fatal: boom), so this worktree is not a copy-on-write clone, using git \
                     worktree add\nPreparing worktree";
        assert_eq!(
            fallback_notice(multi),
            Some(
                "git-cow: warning: cloning failed (git worktree add: Preparing worktree\n\
                 fatal: boom), so this worktree is not a copy-on-write clone, using git \
                 worktree add"
            )
        );
    }

    #[test]
    fn next_caches_go_and_node_modules_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for d in [
            ".next/cache",
            "apps/web/.next/cache",
            "capacitor-ios/shell/.next",
            "node_modules/pkg/.next",
            "apps/web/src",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        drop_next_caches(root);
        assert!(!root.join(".next").exists());
        assert!(!root.join("apps/web/.next").exists());
        assert!(!root.join("capacitor-ios/shell/.next").exists());
        assert!(root.join("node_modules/pkg/.next").exists());
        assert!(root.join("apps/web/src").exists());
    }

    #[test]
    fn a_linked_next_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(outside.join("keep")).unwrap();
        let root = tmp.path().join("wt");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("app/.next")).unwrap();
        drop_next_caches(&root);
        assert!(outside.join("keep").exists());
    }

    /// A real repository with one commit, and a stand-in `git-cow` that records
    /// how it was called and then does whatever `body` says.
    fn fake_cow(body: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let sh = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        sh(&["init", "-q", "-b", "main"]);
        sh(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ]);
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let rec = tmp.path().join("rec");
        let script = bin.join("git-cow");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 {{ echo \"argv=$*\"; echo \"cwd=$(pwd -P)\"; \
                 echo \"cfg=$GIT_CONFIG_PARAMETERS\"; echo \"path=$PATH\"; }} > '{}'\n{body}\n",
                rec.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (tmp, repo, script)
    }

    fn feat_spec(path: &Path) -> CreateSpec {
        CreateSpec {
            new_branch: Some("feat".into()),
            path: path.to_string_lossy().into_owned(),
            start: Some("main".into()),
            track: false,
        }
    }

    #[tokio::test]
    async fn add_runs_git_cow_from_the_main_checkout_with_a_derived_template() {
        let (tmp, repo, bin) = fake_cow("echo \"$4\"");
        let wts = tmp.path().join("wts");
        std::fs::create_dir(&wts).unwrap();
        let checkout = wts.join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert_eq!(report.fallback, None);
        let rec = std::fs::read_to_string(tmp.path().join("rec")).unwrap();
        assert!(
            rec.contains(&format!("argv=add -b feat {} main\n", checkout.display())),
            "{rec}"
        );
        let repo_real = std::fs::canonicalize(&repo).unwrap();
        assert!(
            rec.contains(&format!("cwd={}\n", repo_real.display())),
            "{rec}"
        );
        assert!(rec.contains("'branch.autoSetupMerge'='false'"), "{rec}");
        let base = wts.join(".git-cow/repo-test");
        assert!(
            rec.contains(&format!("'cow.base'='{}'", base.display())),
            "{rec}"
        );
        // git puts its own exec-path in front of whatever PATH it was given.
        let path = rec.lines().find_map(|l| l.strip_prefix("path=")).unwrap();
        let dirs: Vec<_> = std::env::split_paths(path).collect();
        assert_eq!(dirs.get(1).map(PathBuf::as_path), bin.parent(), "{rec}");
    }

    #[tokio::test]
    async fn a_registered_template_is_shared_only_with_its_lock() {
        let (tmp, repo, bin) = fake_cow("true");
        let wts = tmp.path().join("wts");
        let stray = wts.join(".git-cow/stray");
        let ok = std::process::Command::new("git")
            .args(["worktree", "add", "-q", "--detach"])
            .arg(&stray)
            .current_dir(&repo)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let checkout = wts.join("feat");
        // No lock: git-cow would refuse it as somebody's checkout.
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        let derived = wts.join(".git-cow/repo-test");
        assert_eq!(
            report.template,
            Some(derived.to_string_lossy().into_owned())
        );
        std::fs::write(wts.join(".git-cow/.stray.lock"), "").unwrap();
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        let stray_real = std::fs::canonicalize(&stray).unwrap();
        assert_eq!(
            report.template,
            Some(stray_real.to_string_lossy().into_owned())
        );
    }

    #[tokio::test]
    async fn the_most_recently_warmed_template_is_shared() {
        let (tmp, repo, bin) = fake_cow("true");
        let wts = tmp.path().join("wts");
        // `a` sorts first by path; `b` is the one still being warmed.
        for (name, stamp) in [("a", "202001010000"), ("b", "203001010000")] {
            let t = wts.join(".git-cow").join(name);
            let ok = std::process::Command::new("git")
                .args(["worktree", "add", "-q", "--detach"])
                .arg(&t)
                .current_dir(&repo)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .status()
                .unwrap()
                .success();
            assert!(ok);
            std::fs::write(wts.join(format!(".git-cow/.{name}.lock")), "").unwrap();
            let warmed = wts.join(format!(".git-cow/.{name}.warmed"));
            std::fs::write(&warmed, "").unwrap();
            let ok = std::process::Command::new("touch")
                .args(["-t", stamp])
                .arg(&warmed)
                .status()
                .unwrap()
                .success();
            assert!(ok);
        }
        let checkout = wts.join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        let b = std::fs::canonicalize(wts.join(".git-cow/b")).unwrap();
        assert_eq!(report.template, Some(b.to_string_lossy().into_owned()));
    }

    #[tokio::test]
    async fn add_leaves_a_configured_cow_base_alone() {
        let (tmp, repo, bin) = fake_cow("true");
        let ok = std::process::Command::new("git")
            .args(["config", "cow.base", "/elsewhere"])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let checkout = tmp.path().join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert_eq!(report.template, None);
        let rec = std::fs::read_to_string(tmp.path().join("rec")).unwrap();
        assert!(!rec.contains("cow.base"), "{rec}");
    }

    #[tokio::test]
    async fn a_clone_runs_post_checkout_and_loses_its_next_cache() {
        // git-cow's own sequence: an empty checkout, then `reset --hard`, which
        // runs no hook. The template's `.next` arrives with the clone.
        let (tmp, repo, bin) = fake_cow(
            "git worktree add -q --no-checkout -b \"$3\" \"$4\" \"$5\" && \
             git -C \"$4\" reset -q --hard && mkdir -p \"$4/.next/cache\" && echo \"$4\"",
        );
        let hook = repo.join(".git/hooks/post-checkout");
        let ran = tmp.path().join("hook-ran");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\necho \"$1 $3 $(pwd -P) ${{GIT_DIR:-no-git-dir}}\" > '{}'\n",
                ran.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let checkout = tmp.path().join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert_eq!(report.post_checkout_error, None);
        let checkout_real = std::fs::canonicalize(&checkout).unwrap();
        assert_eq!(
            std::fs::read_to_string(&ran).unwrap(),
            format!(
                "{} 1 {} no-git-dir\n",
                "0".repeat(40),
                checkout_real.display()
            )
        );
        assert!(!checkout.join(".next").exists());
    }

    #[tokio::test]
    async fn a_failing_hook_is_reported_with_what_it_printed() {
        let (tmp, repo, bin) = fake_cow(
            "git worktree add -q --no-checkout -b \"$3\" \"$4\" \"$5\" && \
             git -C \"$4\" reset -q --hard && echo \"$4\"",
        );
        let hook = repo.join(".git/hooks/post-checkout");
        std::fs::write(
            &hook,
            "#!/bin/sh\necho on-stdout\necho on-stderr >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let checkout = tmp.path().join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert_eq!(report.fallback, None);
        assert_eq!(
            report.post_checkout_error.as_deref(),
            Some("on-stderr\non-stdout")
        );
    }

    #[tokio::test]
    async fn a_failing_git_cow_is_an_error_carrying_its_stderr() {
        let (tmp, repo, bin) = fake_cow("echo 'fatal: feat already exists' >&2; exit 128");
        let checkout = tmp.path().join("feat");
        let e = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap_err();
        assert!(e.ends_with(": fatal: feat already exists"), "{e}");
        assert!(e.contains("worktree.gitCow"), "{e}");
    }

    #[tokio::test]
    async fn git_cows_own_fallback_is_reported() {
        let (tmp, repo, bin) =
            fake_cow("echo 'git-cow: volume cannot clone, using git worktree add' >&2");
        let checkout = tmp.path().join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert_eq!(
            report.fallback.as_deref(),
            Some("git-cow: volume cannot clone, using git worktree add")
        );
    }

    #[tokio::test]
    async fn no_path_on_stdout_is_no_clone_whatever_stderr_says() {
        // A later git-cow could reword its notice; the missing path still tells.
        let (tmp, repo, bin) = fake_cow("echo 'git-cow: something new' >&2");
        let checkout = tmp.path().join("feat");
        let report = add(&bin, &repo, &checkout, "repo-test", &feat_spec(&checkout))
            .await
            .unwrap();
        assert!(report.fallback.is_some());
        assert_eq!(
            report.post_checkout_error, None,
            "no hook ran for a non-clone"
        );
    }
}
