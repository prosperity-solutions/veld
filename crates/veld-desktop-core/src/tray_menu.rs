//! What the menu-bar icon's menu says: the running-run list and its labels.
//!
//! The fetching is the shell's; this is the part of `trayMenu()` in
//! `desktop/src/main.js` that decides what a row reads, so that the
//! disambiguation of two clones of one project is tested and not eyeballed.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// How many runs the menu lists. More than this is a wall of text in a menu.
pub const MAX_ROWS: usize = 10;

/// One run that is up or coming up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub project: String,
    /// The project's checkout, the key into the worktree marks.
    pub root: Option<String>,
    pub name: String,
    pub status: String,
}

/// A worktree's emoji and rendered name, for labelling a run by checkout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mark {
    pub label: String,
    pub emoji: String,
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Every `running` or `starting` run in a `GET /api/environments` body, in the
/// order the daemon lists them.
pub fn running_runs(body: &Value) -> Vec<RunRow> {
    let mut out = Vec::new();
    for project in body
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for run in project
            .get("runs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let status = text(run.get("status"));
            if status == "running" || status == "starting" {
                out.push(RunRow {
                    project: text(project.get("name")),
                    root: project
                        .get("project_root")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    name: text(run.get("name")),
                    status,
                });
            }
        }
    }
    out
}

/// The disabled first row.
pub fn header(count: usize) -> String {
    match count {
        0 => "No running runs".to_owned(),
        1 => "1 running run".to_owned(),
        n => format!("{n} running runs"),
    }
}

/// Whether any project name occurs more than once among the rows shown, which is
/// the only case that needs the worktree marks (and so the `/api/repos` fetch).
/// Two clones of one repo share `project.name`, since it comes from `veld.json`.
pub fn is_ambiguous(shown: &[RunRow]) -> bool {
    let mut seen = HashSet::new();
    shown.iter().any(|r| !seen.insert(r.project.as_str()))
}

/// `repos[].worktrees[].{path, display_name, alias, emoji}` out of `GET
/// /api/repos`, keyed by the worktree's path. The name is `display_name` when the
/// worktree has one and the alias otherwise, which is the rail's own rule (the
/// fallback also covers a daemon that sends no `display_name`).
pub fn marks_from_repos(body: &Value) -> HashMap<String, Mark> {
    let mut marks = HashMap::new();
    for repo in body
        .get("repos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for wt in repo
            .get("worktrees")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(path) = wt
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
            else {
                continue;
            };
            let display = text(wt.get("display_name"));
            marks.insert(
                path.to_owned(),
                Mark {
                    label: if display.is_empty() {
                        text(wt.get("alias"))
                    } else {
                        display
                    },
                    emoji: text(wt.get("emoji")),
                },
            );
        }
    }
    marks
}

/// The last two path segments, enough to tell two clones apart in a menu row.
pub fn shorten_path(path: Option<&str>) -> String {
    let Some(p) = path.filter(|p| !p.is_empty()) else {
        return "unknown path".to_owned();
    };
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let tail = parts[parts.len().saturating_sub(2)..].join("/");
    if tail.is_empty() { p.to_owned() } else { tail }
}

/// One menu row: its label and its tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub label: String,
    pub tooltip: Option<String>,
}

/// The rows for the runs shown (at most [`MAX_ROWS`]).
///
/// A row whose project name is shared is marked with the worktree's **emoji**,
/// always the glyph and never the colour: the label is a plain string handed to
/// the OS, and a CSS custom property means nothing there. `canonical` resolves a
/// symlinked checkout to the path the daemon keyed its marks by (worktree paths are
/// canonicalised daemon-side while a project root is whatever directory veld ran
/// in). Only the ambiguous rows are marked: for the single-checkout majority it
/// would be noise.
pub fn lines(
    runs: &[RunRow],
    marks: &HashMap<String, Mark>,
    canonical: impl Fn(&str) -> Option<String>,
) -> Vec<Line> {
    let shown = &runs[..runs.len().min(MAX_ROWS)];
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for r in shown {
        *counts.entry(r.project.as_str()).or_default() += 1;
    }
    shown
        .iter()
        .map(|r| {
            let mut label = format!("{} / {} \u{2014} {}", r.project, r.name, r.status);
            if counts.get(r.project.as_str()).copied().unwrap_or(0) > 1 {
                let mark = r.root.as_deref().and_then(|root| {
                    marks
                        .get(root)
                        .or_else(|| canonical(root).and_then(|c| marks.get(&c)))
                });
                let place = match mark {
                    Some(m) if !m.emoji.is_empty() => format!("{} {}", m.emoji, m.label),
                    Some(m) => m.label.clone(),
                    None => shorten_path(r.root.as_deref()),
                };
                label = format!("{} ({place}) / {} \u{2014} {}", r.project, r.name, r.status);
            }
            Line {
                label,
                tooltip: r.root.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env_body() -> Value {
        json!({"projects": [
            {"name": "web", "project_root": "/Users/me/code/web", "runs": [
                {"name": "dev", "status": "running"},
                {"name": "old", "status": "stopped"},
                {"name": "api", "status": "starting"},
            ]},
            {"name": "docs", "project_root": null, "runs": [{"name": "site", "status": "running"}]},
        ]})
    }

    #[test]
    fn only_running_and_starting_runs_are_listed() {
        let runs = running_runs(&env_body());
        let names: Vec<_> = runs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["dev", "api", "site"]);
        assert_eq!(runs[2].root, None);
        assert!(running_runs(&json!({})).is_empty());
        assert!(running_runs(&json!({"projects": [{"runs": 5}]})).is_empty());
    }

    #[test]
    fn the_header_pluralises() {
        assert_eq!(header(0), "No running runs");
        assert_eq!(header(1), "1 running run");
        assert_eq!(header(3), "3 running runs");
    }

    #[test]
    fn rows_use_an_em_dash_and_carry_the_root_as_a_tooltip() {
        let runs = running_runs(&env_body());
        // `web` is listed twice, so its rows are disambiguated; `docs` is not.
        let l = lines(&runs, &HashMap::new(), |_| None);
        assert_eq!(l[0].label, "web (code/web) / dev \u{2014} running");
        assert_eq!(l[0].tooltip.as_deref(), Some("/Users/me/code/web"));
        assert_eq!(l[2].label, "docs / site \u{2014} running");
        assert_eq!(l[2].tooltip, None);
        assert!(!is_ambiguous(&runs[2..]));
    }

    #[test]
    fn two_clones_of_one_project_are_told_apart_by_their_worktree() {
        let runs = vec![
            RunRow {
                project: "web".into(),
                root: Some("/a/web".into()),
                name: "dev".into(),
                status: "running".into(),
            },
            RunRow {
                project: "web".into(),
                root: Some("/b/link/web".into()),
                name: "dev".into(),
                status: "running".into(),
            },
            RunRow {
                project: "web".into(),
                root: None,
                name: "dev".into(),
                status: "starting".into(),
            },
        ];
        assert!(is_ambiguous(&runs));
        let repos = json!({"repos": [{"worktrees": [
            {"path": "/a/web", "display_name": "Main", "alias": "main", "emoji": "\u{1f33f}"},
            {"path": "/real/web", "display_name": "", "alias": "feature", "emoji": ""},
        ]}]});
        let marks = marks_from_repos(&repos);
        let l = lines(&runs, &marks, |p| {
            (p == "/b/link/web").then(|| "/real/web".into())
        });
        assert_eq!(l[0].label, "web (\u{1f33f} Main) / dev \u{2014} running");
        // A symlinked root resolves; an empty emoji leaves no stray space.
        assert_eq!(l[1].label, "web (feature) / dev \u{2014} running");
        assert_eq!(l[2].label, "web (unknown path) / dev \u{2014} starting");
    }

    #[test]
    fn a_missing_mark_falls_back_to_the_last_two_path_segments() {
        assert_eq!(shorten_path(Some("/Users/me/code/web")), "code/web");
        assert_eq!(shorten_path(Some("/web")), "web");
        assert_eq!(shorten_path(Some("/")), "/");
        assert_eq!(shorten_path(None), "unknown path");
        assert_eq!(shorten_path(Some("")), "unknown path");
    }

    #[test]
    fn at_most_ten_rows_are_shown() {
        let runs: Vec<RunRow> = (0..14)
            .map(|i| RunRow {
                project: format!("p{i}"),
                root: None,
                name: "r".into(),
                status: "running".into(),
            })
            .collect();
        assert_eq!(lines(&runs, &HashMap::new(), |_| None).len(), MAX_ROWS);
    }

    #[test]
    fn marks_prefer_the_display_name_over_the_alias() {
        let m = marks_from_repos(&json!({"repos": [{"worktrees": [
            {"path": "/x", "display_name": "Shown", "alias": "a", "emoji": "e"},
            {"path": "", "alias": "skipped"},
            {"alias": "no path"},
        ]}]}));
        assert_eq!(m.len(), 1);
        assert_eq!(m["/x"].label, "Shown");
    }
}
