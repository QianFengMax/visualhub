//! Pull requests: the conversation with its merge box, reviews, commits,
//! the changed files with inline review comments, checks, and creating
//! one from a comparison.

use super::common::{post_comment, side_section, CommentActs};
use crate::diff::ReviewTarget;
use crate::form::{Field, FormSpec};
use crate::hub::{on, Act, Hub, Load, MenuEntry, PullTab, RepoTab, Req, Route};
use crate::json::{first_line, Json as _};
use crate::picker::{PickItem, Picker};
use crate::ready;
use crate::resource::{Fetched, ListSpec, Row};
use crate::time;
use crate::ui::{icon, palette, Button, IconButton};
use crate::widgets::{self, rgb, TabItem};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};

pub fn new_pull_form(repo: &str, base: &str, head: &str) -> Act {
    let target = repo.to_string();
    FormSpec::new(format!("在 {repo} 中打开 {}", crate::forge::pr()))
        .submit(format!("创建 {}", crate::forge::pr()))
        .width(640.0)
        .field(
            Field::text("base", "基础分支")
                .value(base)
                .required()
                .hint("要合并到的分支。"),
        )
        .field(
            Field::text(
                "head",
                if crate::forge::is_gitlab() {
                    "源分支"
                } else {
                    "对比分支"
                },
            )
            .value(head)
            .required()
            .hint("分支；复刻则为 owner:branch。"),
        )
        .field(Field::text("title", "Title").required())
        .field(Field::multiline("body", "Description"))
        .field(Field::bool("draft", "创建为草稿", false))
        .field(Field::bool(
            "maintainer_can_modify",
            "允许维护者编辑",
            true,
        ))
        .rest("POST", format!("/repos/{repo}/pulls"))
        .ok(format!("{} 已打开", crate::forge::pr_title()))
        .inval(format!("/repos/{repo}/pulls"))
        .then(move |hub, value, cx| {
            hub.go(
                Route::Pull {
                    repo: target.clone(),
                    number: value.i("number") as u64,
                    tab: PullTab::Conversation,
                },
                cx,
            )
        })
        .act()
}

fn compare_form(repo: &str, default_branch: &str) -> Act {
    let repo = repo.to_string();
    FormSpec::new("对比更改")
        .submit("比较")
        .field(Field::text("base", "Base").value(default_branch).required())
        .field(Field::text("head", "比较").required())
        .build_with(move |values| {
            Ok(Act::Go(Route::Compare {
                repo: repo.clone(),
                base: values.s("base"),
                head: values.s("head"),
            }))
        })
        .act()
}

/// A review: comment, approve, or request changes.
pub fn review_form(repo: &str, number: u64) -> Act {
    FormSpec::new("完成评审")
        .submit("提交评审")
        .width(600.0)
        .field(Field::multiline("body", "Summary"))
        .field(Field::choice(
            "event",
            "Verdict",
            &[
                ("COMMENT", "Comment"),
                ("APPROVE", "Approve"),
                ("REQUEST_CHANGES", "请求更改"),
            ],
        ))
        .rest("POST", format!("/repos/{repo}/pulls/{number}/reviews"))
        .ok("评审已提交")
        .inval(format!("/repos/{repo}/issues/{number}"))
        .inval(format!("/repos/{repo}/pulls/{number}"))
        .act()
}

/// A check run or commit status as a row.
fn check_row(repo: &str, check: &Value) -> Row {
    let status = check.s("status");
    let conclusion = check.s("conclusion");
    let (icon_name, color) = status_icon(&status, &conclusion);
    let duration = time::span(&check.s("started_at"), &check.s("completed_at"));
    let details = check.s("details_url");
    let mut row = Row::new(check.s("name"))
        .icon(icon_name, color)
        .meta(format!(
            "{}  ·  {}{}",
            check.s("app.name"),
            if conclusion.is_empty() {
                status.clone()
            } else {
                conclusion.clone()
            },
            if duration.is_empty() {
                String::new()
            } else {
                format!(" 用时 {duration}")
            }
        ))
        .body(check.s("output.title"))
        .open(match crate::hub::route_for_url(&details) {
            Some(route) => Act::Go(route),
            None if !details.is_empty() => Act::Url(details.clone()),
            None => Act::Url(check.s("html_url")),
        });
    if matches!(check.s("app.slug").as_str(), "github-actions" | "gitlab-ci") {
        row = row.action(
            "重新运行",
            Req::rest(
                "POST",
                format!("/repos/{repo}/actions/jobs/{}/rerun", check.i("id")),
            )
            .ok("已请求重跑任务")
            .inval(format!("/repos/{repo}/commits"))
            .act(),
        );
    }
    row
}

/// The icon and colour for a run's or check's status and conclusion.
pub fn status_icon(status: &str, conclusion: &str) -> (&'static str, u32) {
    match (status, conclusion) {
        (_, "success") => ("check-circle", widgets::green()),
        (_, "failure") | (_, "timed_out") | (_, "startup_failure") => ("x-circle", widgets::red()),
        (_, "cancelled") => ("stop", widgets::gray()),
        (_, "skipped") | (_, "neutral") => ("skip", widgets::gray()),
        (_, "action_required") => ("alert", widgets::yellow()),
        ("in_progress", _) => ("dot", widgets::yellow()),
        ("queued", _) | ("waiting", _) | ("pending", _) | ("requested", _) => {
            ("clock", widgets::yellow())
        }
        ("completed", _) => ("check-circle", widgets::gray()),
        _ => ("circle", widgets::gray()),
    }
}

/// What GraphQL is asked about a commit's checks: how they went overall,
/// and how many there are and in what state.
pub const ROLLUP: &str = "statusCheckRollup { state contexts { checkRunCount checkRunCountsByState { state count } statusContextCount statusContextCountsByState { state count } } }";

/// How a commit's checks went, and how many of them passed: github.com's
/// "✓ 5 / 5".
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Checks {
    /// `statusCheckRollup.state`, or empty for a commit without checks.
    pub state: String,
    pub passed: i64,
    pub total: i64,
    /// The repository and commit they ran on, when known, so the mark
    /// can list them.
    pub repo: String,
    pub sha: String,
}

impl Checks {
    /// From a `statusCheckRollup` asked for with [`ROLLUP`].
    pub fn from_rollup(rollup: &Value) -> Self {
        let count = |key: &str, passing: &[&str]| -> i64 {
            rollup
                .list(&format!("contexts.{key}"))
                .iter()
                .filter(|c| passing.contains(&c.s("state").as_str()))
                .map(|c| c.i("count"))
                .sum()
        };
        Checks {
            state: rollup.s("state"),
            // Skipped and neutral runs don't hold anything up, as on
            // github.com.
            passed: count("checkRunCountsByState", &["SUCCESS", "NEUTRAL", "SKIPPED"])
                + count("statusContextCountsByState", &["SUCCESS"]),
            total: rollup.i("contexts.checkRunCount") + rollup.i("contexts.statusContextCount"),
            ..Checks::default()
        }
    }

    /// The checks of commit `sha` in `repo`: a mark that lists them when
    /// clicked.
    pub fn on(mut self, repo: impl Into<String>, sha: impl Into<String>) -> Self {
        self.repo = repo.into();
        self.sha = sha.into();
        self
    }
}

/// A commit's checks as one mark, the way github.com shows it beside a
/// commit: from GraphQL's `statusCheckRollup.state`.
pub fn ci_mark(state: &str) -> Option<(&'static str, u32, &'static str)> {
    match state {
        "SUCCESS" => Some(("check", widgets::green(), "所有检查已通过")),
        "FAILURE" | "ERROR" => Some(("close", widgets::red(), "部分检查未成功")),
        "PENDING" | "EXPECTED" => Some((
            "dot",
            widgets::yellow(),
            "部分检查尚未完成",
        )),
        _ => None,
    }
}

/// [`ci_mark`] drawn, with what it means on hover, and with `counts` how
/// many checks passed (`5 / 5`). When the commit is known, a click lists
/// its checks, as github.com does.
pub fn ci_mark_el(
    id: impl Into<gpui::ElementId>,
    checks: &Checks,
    counts: bool,
) -> Option<AnyElement> {
    let (mark, color, tip) = ci_mark(&checks.state)?;
    let tip = if checks.total > 0 {
        format!("{tip}：{} / {} 通过", checks.passed, checks.total)
    } else {
        tip.to_string()
    };
    let open = (!checks.repo.is_empty() && !checks.sha.is_empty()).then(|| {
        let (repo, sha, state) = (
            checks.repo.clone(),
            checks.sha.clone(),
            checks.state.clone(),
        );
        Act::run(move |hub, _, cx| {
            hub.modal = Some(crate::hub::Modal::Checks {
                repo: repo.clone(),
                sha: sha.clone(),
                state: state.clone(),
            });
            cx.notify();
        })
    });
    Some(
        div()
            .id(id.into())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_1()
            .tooltip(crate::ui::tip(tip, None))
            .child(icon(mark, 14.0, color))
            .when(counts && checks.total > 0, |d| {
                d.child(widgets::dim(format!(
                    "{} / {}",
                    checks.passed, checks.total
                )))
            })
            .when_some(open, |d, act| {
                // The press stops here, so a row the mark sits in
                // doesn't open too.
                d.cursor_pointer()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(crate::hub::on(act))
            })
            .into_any_element(),
    )
}

/// How a commit's check runs went: the mark, its colour, a title and a
/// count of each kind, as github.com heads them.
fn check_summary(runs: &[Value]) -> (&'static str, u32, String, String) {
    let ok = runs
        .iter()
        .filter(|r| {
            matches!(
                r.s("conclusion").as_str(),
                "success" | "skipped" | "neutral"
            )
        })
        .count();
    let bad = runs
        .iter()
        .filter(|r| {
            matches!(
                r.s("conclusion").as_str(),
                "failure" | "timed_out" | "cancelled" | "action_required"
            )
        })
        .count();
    let pending = runs.len() - ok - bad;
    if runs.is_empty() {
        (
            "dot",
            widgets::gray(),
            "未报告检查".to_string(),
            "此提交没有状态检查。".to_string(),
        )
    } else if bad > 0 {
        (
            "close",
            widgets::red(),
            "部分检查未成功".to_string(),
            format!("{bad} 失败，{pending} 待完成，{ok} 通过检查"),
        )
    } else if pending > 0 {
        (
            "clock",
            widgets::yellow(),
            "部分检查尚未完成".to_string(),
            format!("{pending} 待完成，{ok} 通过检查"),
        )
    } else {
        (
            "check",
            widgets::green(),
            "所有检查已通过".to_string(),
            format!("{ok} 项检查通过{}", if ok == 1 { "" } else { "s" }),
        )
    }
}

/// A commit status (the older API some CI posts to) as a check run, so
/// it lists with them.
fn status_as_run(s: &Value) -> Value {
    let (status, conclusion) = match s.s("state").as_str() {
        "success" => ("completed", "成功"),
        "failure" | "error" => ("completed", "失败"),
        _ => ("pending", ""),
    };
    json!({
        "name": s.s("context"),
        "status": status,
        "conclusion": conclusion,
        "details_url": s.s("target_url"),
        "app": { "name": s.s("description") },
    })
}

impl Hub {
    pub fn my_pulls(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.my_items("pr", cx)
    }

    /// A repository's Pull requests tab.
    pub fn repo_pulls(
        &mut self,
        repo: &str,
        default_branch: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = self.issue_list(repo, "pr", cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::btn(
                        "比较",
                        "对比分支",
                        compare_form(repo, default_branch),
                    ))
                    .child(widgets::go_btn(
                        "new-pr",
                        format!("新建 {}", crate::forge::pr()),
                        new_pull_form(repo, default_branch, ""),
                    )),
            )
            .child(list)
            .into_any_element()
    }

    pub fn pull(
        &mut self,
        repo: &str,
        number: u64,
        tab: PullTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = format!("/repos/{repo}/pulls/{number}");
        let pr = ready!(self.fetch(&path, cx));
        let header = self.issue_header(repo, &pr, true, cx);
        let go = |tab: PullTab| {
            Act::Go(Route::Pull {
                repo: repo.to_string(),
                number,
                tab,
            })
        };
        let tabs = widgets::tabs(
            "PR",
            vec![
                TabItem::new(
                    "Conversation",
                    "comment",
                    tab == PullTab::Conversation,
                    go(PullTab::Conversation),
                )
                .count(Some(pr.i("comments") + pr.i("review_comments"))),
                TabItem::new(
                    "Commits",
                    "commit",
                    tab == PullTab::Commits,
                    go(PullTab::Commits),
                )
                .count(Some(pr.i("commits"))),
                TabItem::new(
                    "Checks",
                    "check-circle",
                    tab == PullTab::Checks,
                    go(PullTab::Checks),
                ),
                TabItem::new(
                    "更改的文件",
                    "文件",
                    tab == PullTab::Files,
                    go(PullTab::Files),
                )
                .count(Some(pr.i("changed_files"))),
            ],
        );
        let body = match tab {
            PullTab::Conversation => self.pull_conversation(repo, number, &pr, cx),
            PullTab::Commits => self.pull_commits(repo, number, cx),
            PullTab::Files => self.pull_files(repo, number, &pr, cx),
            PullTab::Checks => self.pull_checks(repo, &pr.s("head.sha"), cx),
        };
        // Files fills the window, its file tree and diff scrolling apart.
        let fill = tab == PullTab::Files;
        widgets::page()
            .when(fill, |d| d.flex_1().min_h_0())
            .child(header)
            .child(
                widgets::row().child(div().flex_1().child(tabs)).child(
                    div().text_size(px(12.0)).child(
                        widgets::row()
                            .child(
                                div()
                                    .text_color(rgb(widgets::green()))
                                    .child(format!("+{}", pr.i("additions"))),
                            )
                            .child(
                                div()
                                    .text_color(rgb(widgets::red()))
                                    .child(format!("−{}", pr.i("deletions"))),
                            ),
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(fill, |d| d.flex_1().min_h_0())
                    .child(body),
            )
            .into_any_element()
    }

    fn pull_conversation(
        &mut self,
        repo: &str,
        number: u64,
        pr: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inval = crate::forge::issue_api(repo, number, true);
        let field = format!("comment:{repo}#{number}");
        let mut col = widgets::col().gap_3();
        let body_acts = CommentActs {
            edit: Some(
                FormSpec::new("编辑描述")
                    .width(680.0)
                    .field(
                        Field::multiline("body", "Description")
                            .value(pr.s("body"))
                            .keep_empty(),
                    )
                    .rest("PATCH", format!("/repos/{repo}/pulls/{number}"))
                    .ok("Saved")
                    .inval(format!("/repos/{repo}/pulls/{number}"))
                    .act(),
            ),
            delete: None,
            extra: Vec::new(),
            reactions: (!crate::forge::is_bitbucket()).then(|| format!("{inval}/reactions")),
            invalidate: inval.clone(),
            quote_into: Some(field.clone()),
        };
        // The PR object has no reaction counts; the issue view of it does.
        let mut body_value = pr.clone();
        if let Some(issue) = self.fetch(&inval, cx).ready() {
            body_value["reactions"] = issue.at("reactions").clone();
        }
        col = col.child(self.comment_card("pr-body", &body_value, "opened", body_acts, cx));

        let me = self.login();
        let spec = ListSpec::new(format!("{inval}/timeline"), |_| Row::new(""));
        match self.fetch_list(&spec, cx) {
            Fetched::Items {
                items,
                loading,
                more,
            } => {
                // Commit events carry only the git author's name; ask who
                // the accounts are, co-authors included, in one go.
                let shas: Vec<String> = items
                    .iter()
                    .filter(|e| e.s("event") == "committed")
                    .map(|e| e.s("sha"))
                    .collect();
                let found = self.commit_batch(repo, &shas, cx);
                self.commit_info.extend(found);
                for (i, event) in items.iter().enumerate() {
                    if let Some(el) =
                        self.timeline_item(repo, &format!("tl{i}"), event, &field, &inval, &me, cx)
                    {
                        col = col.child(el);
                    }
                }
                if loading {
                    col = col.child(widgets::loading());
                } else if more {
                    let id = spec.id.clone();
                    col = col.child(widgets::btn(
                        "timeline-more",
                        "加载更多",
                        Act::run(move |hub, _, cx| {
                            let next = hub.page(&id) + 1;
                            hub.pages.insert(id.clone(), next);
                            cx.notify();
                        }),
                    ));
                }
            }
            Fetched::Failed(error) => col = col.child(widgets::error_box(&error)),
        }

        col = col.child(self.merge_box(repo, number, pr, cx));

        let open = pr.s("state") == "open";
        let state_req = |state: &str, ok: &str| {
            Req::rest("PATCH", format!("/repos/{repo}/pulls/{number}"))
                .body(json!({ "state": state }))
                .ok(ok.to_string())
                .inval(format!("/repos/{repo}/pulls/{number}"))
                .inval(inval.clone())
                .act()
        };
        let (pr_word, pr_title) = (crate::forge::pr(), crate::forge::pr_title());
        let extra = vec![
            widgets::icon_action(
                "review",
                "eye",
                palette().text_dim,
                "评审更改",
                review_form(repo, number),
            )
            .into_any_element(),
            if open {
                widgets::icon_action(
                    "close-pr",
                    "pr-closed",
                    widgets::red(),
                    format!("关闭 {pr_word}"),
                    state_req("closed", &format!("{pr_title} 已关闭")),
                )
                .into_any_element()
            } else if !pr.b("merged") {
                widgets::icon_action(
                    "reopen-pr",
                    "PR",
                    widgets::green(),
                    format!("重新打开 {pr_word}"),
                    state_req("open", &format!("{pr_title} 已重新打开")),
                )
                .into_any_element()
            } else {
                div().into_any_element()
            },
        ];
        let submit = post_comment(&field, &format!("{inval}/comments"), &inval);
        let composer = self.composer(&field, submit, extra, cx);
        let sidebar = self.pull_sidebar(repo, number, pr, cx);
        div()
            .flex()
            .flex_row()
            .gap_6()
            .items_start()
            .child(div().flex_1().min_w_0().child(col.child(composer)))
            .child(div().w(px(280.0)).flex_none().child(sidebar))
            .into_any_element()
    }

    /// Whether it can merge, and the buttons that do.
    fn merge_box(
        &mut self,
        repo: &str,
        number: u64,
        pr: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette();
        let pr_path = format!("/repos/{repo}/pulls/{number}");
        let inval_issue = crate::forge::issue_api(repo, number, true);
        let gitlab = crate::forge::is_gitlab();
        let bitbucket = crate::forge::is_bitbucket();
        let head_ref = pr.s("head.ref");
        let head_repo = pr.s("head.repo.full_name");
        let mut card = widgets::card();
        if pr.b("merged") {
            let mut row = widgets::row()
                .p_4()
                .child(icon("pr-merged", 20.0, widgets::purple()))
                .child(
                    widgets::col()
                        .gap_0()
                        .flex_1()
                        .child(widgets::h3(format!(
                            "{} 已成功合并并关闭",
                            crate::forge::pr_title()
                        )))
                        .child(widgets::dim(format!(
                            "由 {} 于 {} 合并",
                            pr.s("merged_by.login"),
                            time::ago(&pr.s("merged_at"))
                        ))),
                );
            if !head_repo.is_empty() {
                let exists =
                    self.fetch_check(&format!("/repos/{head_repo}/branches/{head_ref}"), cx);
                if exists.ready().map(|v| v.b("")).unwrap_or(false) {
                    row = row.child(widgets::btn(
                        "delete-head",
                        "删除分支",
                        Req::rest(
                            "DELETE",
                            format!("/repos/{head_repo}/git/refs/heads/{head_ref}"),
                        )
                        .ok(format!("已删除 {head_ref}"))
                        .inval(format!("/repos/{head_repo}/branches"))
                        .act(),
                    ));
                }
            }
            return card.child(row).into_any_element();
        }
        if pr.s("state") == "closed" {
            return card
                .child(
                    widgets::row()
                        .p_4()
                        .child(icon("pr-closed", 20.0, widgets::red()))
                        .child(widgets::h3("已关闭，仍有未合并的提交")),
                )
                .into_any_element();
        }

        // Checks on the head commit.
        let sha = pr.s("head.sha");
        let checks = self.fetch(
            &format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100"),
            cx,
        );
        let runs: Vec<Value> = checks
            .ready()
            .map(|v| v.list("check_runs").to_vec())
            .unwrap_or_default();
        let bad = runs
            .iter()
            .filter(|r| {
                matches!(
                    r.s("conclusion").as_str(),
                    "failure" | "timed_out" | "cancelled" | "action_required"
                )
            })
            .count();
        let (check_icon, check_color, check_title, check_sub) = check_summary(&runs);

        let state = pr.s("mergeable_state");
        // GitLab says why it can't merge in its own words.
        let blocker = pr.s("merge_blocker");
        let (merge_icon, merge_color, merge_title, merge_sub) = match state.as_str() {
            "blocked" if !blocker.is_empty() => (
                "alert",
                widgets::yellow(),
                "合并被阻止",
                blocker.as_str(),
            ),
            "dirty" if gitlab => (
                "close",
                widgets::red(),
                "此分支存在必须解决的冲突",
                "在命令行或 GitLab 的编辑器中解决。",
            ),
            "dirty" if bitbucket => (
                "close",
                widgets::red(),
                "此分支存在必须解决的冲突",
                "在命令行解决后推送。",
            ),
            "draft" if gitlab => (
                "pr-draft",
                widgets::gray(),
                "此合并请求仍是草稿",
                "草稿合并请求无法合并。",
            ),
            "clean" | "has_hooks" => (
                "check",
                widgets::green(),
                "与基础分支无冲突",
                "可以自动合并。",
            ),
            "unstable" => (
                "check",
                widgets::green(),
                "与基础分支无冲突",
                "可以自动合并，尽管部分检查失败。",
            ),
            "dirty" => (
                "close",
                widgets::red(),
                "此分支存在必须解决的冲突",
                "在命令行或 GitHub 网页编辑器中解决。",
            ),
            "blocked" => (
                "alert",
                widgets::yellow(),
                "合并被阻止",
                "分支保护要求批准评审或检查通过。",
            ),
            "behind" => (
                "alert",
                widgets::yellow(),
                "此分支落后于基础分支",
                "更新它以引入基础分支的最新更改。",
            ),
            "draft" => (
                "pr-draft",
                widgets::gray(),
                "此拉取请求仍在进行中",
                "草稿拉取请求无法合并。",
            ),
            _ => ("clock", widgets::gray(), "正在检查可否合并…", ""),
        };
        let mergeable = matches!(state.as_str(), "clean" | "has_hooks" | "unstable");
        // GitHub works mergeability out after the first ask, answering
        // "unknown" until then; ask again until it has.
        if matches!(state.as_str(), "unknown" | "") || pr.at("mergeable").is_null() {
            self.poll(std::slice::from_ref(&pr_path), 3, cx);
        }

        let method_key = format!("merge.method:{repo}");
        // GitLab merges or squashes; how it merges is the project's setting.
        let method = match self.choice(&method_key, "merge") {
            m if gitlab && m == "rebase" => "merge".to_string(),
            m => m,
        };
        let method_label = match method.as_str() {
            "rebase" if bitbucket => "Fast-forward",
            "squash" => "压缩并合并",
            "rebase" => "变基并合并",
            _ => "创建合并提交",
        };
        let title_default = match method.as_str() {
            "squash" => format!("{} ({})", pr.s("title"), crate::forge::pr_ref(number)),
            _ if bitbucket => format!("在 {} 中合并（拉取请求 #{number}）", pr.s("head.ref")),
            _ if gitlab => format!(
                "将分支 '{}' 合并到 '{}'",
                pr.s("head.ref"),
                pr.s("base.ref")
            ),
            _ => format!("合并来自 {} 的拉取请求 #{number}", pr.s("head.label")),
        };
        let repo_path = format!("/repos/{repo}");
        let merge_form = FormSpec::new(method_label)
            .submit("确认合并")
            .width(600.0)
            .field(Field::text("commit_title", "提交标题").value(title_default))
            .field(Field::multiline("commit_message", "提交信息").value(
                if method == "squash" {
                    pr.s("body")
                } else {
                    pr.s("title")
                },
            ))
            .field(Field::bool(
                "delete_branch",
                if gitlab {
                    "之后删除源分支"
                } else {
                    "之后删除头分支"
                },
                (gitlab && pr.b("force_remove_source_branch"))
                    || (bitbucket && pr.b("close_source_branch")),
            ))
            .build_with({
                let (pr_path, repo_path, method) =
                    (pr_path.clone(), repo_path.clone(), method.clone());
                let (head_repo, head_ref, sha) = (head_repo.clone(), head_ref.clone(), sha.clone());
                move |values| {
                    let mut body = json!({ "merge_method": method, "sha": sha });
                    if method != "rebase" {
                        body["commit_title"] = json!(values.s("commit_title"));
                        body["commit_message"] = json!(values.s("commit_message"));
                    }
                    let delete = values.b("delete_branch");
                    let (path, head_repo, head_ref) = (
                        format!("{pr_path}/merge"),
                        head_repo.clone(),
                        head_ref.clone(),
                    );
                    Ok(Req::custom(move |client| {
                        let merged = client.json("PUT", &path, Some(&body))?;
                        if delete && !head_repo.is_empty() {
                            client.json(
                                "DELETE",
                                &format!("/repos/{head_repo}/git/refs/heads/{head_ref}"),
                                None,
                            )?;
                        }
                        Ok(merged)
                    })
                    .ok(format!("{} 已合并", crate::forge::pr_title()))
                    // A merge moves the base branch: its commits, files
                    // and the repository page are all stale now.
                    .inval(repo_path.clone())
                    .act())
                }
            })
            .act();
        // The method sticks per repository, across restarts too.
        let pick = |m: &'static str| {
            let key = method_key.clone();
            Act::run(move |hub, _, cx| {
                hub.choices.insert(key.clone(), m.to_string());
                crate::api::save_merge_methods(&hub.choices);
                cx.notify();
            })
        };
        let mut methods = vec![
            MenuEntry::check(
                if gitlab {
                    "合并 — 按项目设定的方式（合并提交或快进）"
                } else {
                    "创建合并提交 — 所有提交都加入基础分支"
                },
                method == "merge",
                pick("merge"),
            ),
            MenuEntry::check(
                "压缩并合并 — 提交合为一个",
                method == "squash",
                pick("squash"),
            ),
        ];
        if bitbucket {
            methods.push(MenuEntry::check(
                "快进 — 可行时基础分支前移到头分支",
                method == "rebase",
                pick("rebase"),
            ));
        } else if !gitlab {
            methods.push(MenuEntry::check(
                "变基并合并 — 提交变基到基础分支",
                method == "rebase",
                pick("rebase"),
            ));
        }
        let methods = Act::menu(methods);
        let node = pr.s("node_id");
        let auto_merge_on = pr.has("auto_merge");
        let auto = if auto_merge_on {
            Req::gql(
                "mutation($id: ID!) { disablePullRequestAutoMerge(input: {pullRequestId: $id}) { clientMutationId } }",
                json!({ "id": node }),
            )
            .ok("已禁用自动合并")
            .inval(pr_path.clone())
            .act()
        } else {
            Req::gql(
                "mutation($id: ID!, $m: PullRequestMergeMethod!) { enablePullRequestAutoMerge(input: {pullRequestId: $id, mergeMethod: $m}) { clientMutationId } }",
                json!({ "id": node, "m": method.to_uppercase() }),
            )
            .ok("已启用自动合并")
            .inval(pr_path.clone())
            .act()
        };
        let draft = pr.b("draft");
        let main: AnyElement = if draft {
            widgets::go_btn(
                "就绪",
                "可供评审",
                Req::gql(
                    "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) { clientMutationId } }",
                    json!({ "id": node }),
                )
                .ok("已标记为可供评审")
                .inval(pr_path.clone())
                .inval(inval_issue.clone())
                .act(),
            )
            .h(px(32.0))
            .px_4()
            .text_size(px(13.0))
            .into_any_element()
        } else if state == "dirty" {
            // Conflicts: no merging until they're settled, here (GitLab's
            // editor is on its site).
            let resolve = if gitlab || bitbucket {
                Act::Url(
                    Route::Conflicts {
                        repo: repo.to_string(),
                        number,
                    }
                    .web_url(),
                )
            } else {
                Act::Go(Route::Conflicts {
                    repo: repo.to_string(),
                    number,
                })
            };
            widgets::btn("resolve-conflicts", "解决冲突", resolve)
                .h(px(32.0))
                .px_4()
                .text_size(px(13.0))
                .into_any_element()
        } else if matches!(state.as_str(), "unknown" | "") {
            // Still working out whether it can merge.
            widgets::row()
                .gap_2()
                .child(crate::ui::Spinner::new("merge-wait").size(14.0))
                .child(widgets::dim("正在检查能否合并…"))
                .into_any_element()
        } else {
            widgets::split_btn("merge", method_label, merge_form, methods)
        };
        let flag = match method.as_str() {
            "squash" => "--squash",
            "rebase" => "--rebase",
            _ if gitlab => "",
            _ => "--merge",
        };
        let cli = if gitlab {
            format!("glab mr merge {number} {flag} --repo {repo}").replace("  ", " ")
        } else {
            format!("gh pr merge {number} {flag} --repo {repo}")
        };
        // Fixed places: the merge button left, the branch buttons right,
        // the command-line hint on its own line, so nothing reflows.
        let footer = widgets::col()
            .gap_3()
            .p_4()
            .bg(rgb(p.deep_bg))
            .child(
                widgets::row()
                    .gap_2()
                    .child(main)
                    .child(widgets::spacer())
                    // Bitbucket can do neither through its API.
                    .when(!bitbucket, |d| {
                        d.child(widgets::btn(
                            "update-branch",
                            if gitlab {
                                "变基源分支"
                            } else {
                                "更新分支"
                            },
                            Req::rest("PUT", format!("{pr_path}/update-branch"))
                                .body(json!({ "expected_head_sha": sha }))
                                .ok("分支更新已排队")
                                .inval(pr_path.clone())
                                .act(),
                        ))
                        .child(widgets::btn(
                            "auto-merge",
                            match (gitlab, auto_merge_on) {
                                (true, true) => "取消自动合并",
                                (true, false) => "流水线成功时合并",
                                (false, true) => "禁用自动合并",
                                (false, false) => "启用自动合并",
                            },
                            auto,
                        ))
                    }),
            )
            .when(!bitbucket, |d| {
                d.child(
                    widgets::row()
                        .gap_1()
                        .child(widgets::dim(
                            "也可以用命令行合并。",
                        ))
                        .child(
                            crate::ui::Link::new("merge-cli", "复制命令")
                                .on_click(crate::hub::on(Act::Copy(cli))),
                        ),
                )
            });

        // A status: a filled circle with its mark, a title and a line.
        // `open` is what clicking does and the chevron that says so.
        let status = |id: &str,
                      mark: &str,
                      color: u32,
                      title: String,
                      sub: String,
                      open: Option<(Act, &'static str)>| {
            let chevron = open.as_ref().map(|(_, c)| *c);
            div()
                .id(gpui::ElementId::Name(id.to_string().into()))
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(rgb(p.divider))
                .child(
                    div()
                        .size(px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(color))
                        .child(icon(mark, 14.0, 0xFFFFFF)),
                )
                .child(
                    widgets::col()
                        .flex_1()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when(!sub.is_empty(), |d| d.child(widgets::dim(sub))),
                )
                .when_some(chevron, |d, c| d.child(icon(c, 14.0, p.text_dim)))
                .when_some(open, |d, (act, _)| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(p.hover)))
                        .on_click(crate::hub::on(act))
                })
        };
        // The checks open in place, as on github.com.
        let open_key = format!("merge.checks:{repo}#{number}");
        let expanded = self.is_open(&open_key);
        let toggle = Act::run(move |hub, _, cx| {
            if !hub.open.remove(&open_key) {
                hub.open.insert(open_key.clone());
            }
            cx.notify();
        });
        card = card
            .border_color(rgb(if mergeable && bad == 0 {
                widgets::green()
            } else {
                p.edge
            }))
            .child(status(
                "merge-checks",
                check_icon,
                check_color,
                check_title,
                check_sub,
                (!runs.is_empty()).then_some((
                    toggle,
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                )),
            ));
        if expanded {
            let list = self
                .check_list("merge-check", repo, runs, false)
                .max_h(px(360.0))
                .bg(rgb(p.deep_bg))
                .border_b_1()
                .border_color(rgb(p.divider));
            card = card.child(list);
        }
        card = card.child(status(
            "merge-state",
            merge_icon,
            merge_color,
            merge_title.to_string(),
            merge_sub.to_string(),
            None,
        ));
        if auto_merge_on {
            card = card.child(status(
                "merge-auto",
                "闪电",
                widgets::green(),
                "自动合并已启用".into(),
                format!(
                    "{} 将在满足条件后合并此项。",
                    pr.s("auto_merge.enabled_by.login")
                ),
                None,
            ));
        }
        let card = card.child(footer);

        let badge_color = if draft {
            widgets::gray()
        } else if state == "dirty" {
            widgets::red()
        } else if mergeable {
            widgets::green_fill()
        } else {
            widgets::gray()
        };
        let to_draft = Req::gql(
            "mutation($id: ID!) { convertPullRequestToDraft(input: {pullRequestId: $id}) { clientMutationId } }",
            json!({ "id": node }),
        )
        .ok("已转为草稿")
        .inval(pr_path.clone())
        .act();
        widgets::col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .size(px(40.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(rgb(badge_color))
                            .child(icon("pr-merged", 20.0, 0xFFFFFF)),
                    )
                    .child(card.flex_1().min_w_0()),
            )
            .when(!draft, |d| {
                d.child(
                    widgets::row()
                        .gap_1()
                        .child(widgets::spacer())
                        .child(widgets::dim("仍在进行中？"))
                        .child(
                            crate::ui::Link::new("to-draft", "转为草稿")
                                .on_click(crate::hub::on(to_draft)),
                        ),
                )
            })
            .into_any_element()
    }

    fn pull_sidebar(
        &mut self,
        repo: &str,
        number: u64,
        pr: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pr_path = format!("/repos/{repo}/pulls/{number}");
        let requested: Vec<String> = pr
            .list("requested_reviewers")
            .iter()
            .map(|u| u.s("login"))
            .collect();
        let mut reviewer_picker = Picker::new("最多请求 15 位评审人", "筛选成员…", true);
        match self
            .fetch(&format!("/repos/{repo}/assignees?per_page=100"), cx)
            .ready()
            .cloned()
        {
            Some(users) => {
                let author = pr.s("user.login");
                for user in users.list("") {
                    let login = user.s("login");
                    if login == author {
                        continue;
                    }
                    let on_now = requested.contains(&login);
                    let req = |method: &'static str| {
                        Req::rest(method, format!("{pr_path}/requested_reviewers"))
                            .body(json!({ "reviewers": [login] }))
                            .inval(pr_path.clone())
                            .act()
                    };
                    reviewer_picker = reviewer_picker.item(
                        PickItem::toggle(login.clone(), on_now, req("POST"), req("DELETE"))
                            .avatar(user.s("avatar_url")),
                    );
                }
            }
            None => reviewer_picker.loading = true,
        }
        // Latest review state per reviewer.
        let mut states: Vec<(String, String, String)> = Vec::new();
        if let Some(reviews) = self
            .fetch(&format!("{pr_path}/reviews?per_page=100"), cx)
            .ready()
            .cloned()
        {
            for r in reviews.list("") {
                let login = r.s("user.login");
                let state = r.s("state");
                if state == "COMMENTED" && states.iter().any(|s| s.0 == login) {
                    continue;
                }
                states.retain(|s| s.0 != login);
                states.push((login, state, r.s("user.avatar_url")));
            }
        }
        let mut reviewers = widgets::col().gap_1();
        for login in &requested {
            if !states.iter().any(|s| &s.0 == login) {
                states.push((login.clone(), "PENDING".into(), String::new()));
            }
        }
        if states.is_empty() {
            reviewers = reviewers.child(widgets::dim("暂无评审"));
        }
        for (login, state, avatar_url) in states {
            let avatar = self.avatar(&avatar_url, 20.0, cx);
            let (icon_name, color) = match state.as_str() {
                "APPROVED" => ("check", widgets::green()),
                "CHANGES_REQUESTED" => ("x-circle", widgets::red()),
                "PENDING" => ("dot", widgets::yellow()),
                _ => ("comment", widgets::gray()),
            };
            reviewers = reviewers.child(
                widgets::row()
                    .child(avatar)
                    .child(div().flex_1().child(login))
                    .child(icon(icon_name, 14.0, color)),
            );
        }
        let base_form = FormSpec::new("更改基础分支")
            .field(
                Field::text("base", "基础分支")
                    .value(pr.s("base.ref"))
                    .required(),
            )
            .rest("PATCH", pr_path.clone())
            .ok("基础分支已更改")
            .inval(pr_path.clone())
            .act();
        let issue_side = self.issue_sidebar(repo, pr, true, cx);
        widgets::col()
            .gap_3()
            .child(side_section(
                "评审人",
                "Reviewers",
                Some(reviewer_picker.act()),
                reviewers.into_any_element(),
            ))
            .child(issue_side)
            .child(widgets::ibtn("change-base", "branch", "更改基础分支", base_form).w_full())
            .child(
                widgets::ibtn(
                    "checkout",
                    "copy",
                    "复制检出命令",
                    Act::Copy(if crate::forge::is_bitbucket() {
                        let branch = pr.s("head.ref");
                        format!("git fetch origin {branch} && git switch {branch}")
                    } else if crate::forge::is_gitlab() {
                        format!("glab mr checkout {number} --repo {repo}")
                    } else {
                        format!("gh pr checkout {number} --repo {repo}")
                    }),
                )
                .w_full(),
            )
            .into_any_element()
    }

    fn pull_commits(&mut self, repo: &str, number: u64, cx: &mut Context<Self>) -> AnyElement {
        // Files changed, showing one commit's changes.
        let review = move |repo: &str, sha: String| {
            let key = format!("pr.commit:{repo}#{number}");
            let route = Route::Pull {
                repo: repo.to_string(),
                number,
                tab: PullTab::Files,
            };
            Act::run(move |hub, _, cx| {
                hub.choices.insert(key.clone(), sha.clone());
                hub.go(route.clone(), cx);
            })
        };
        let repo_s = repo.to_string();
        let spec = ListSpec::new(format!("/repos/{repo}/pulls/{number}/commits"), move |c| {
            commit_row(&repo_s, c).action("评审其更改", review(&repo_s, c.s("sha")))
        });
        let list = self.list(&spec, cx);
        let first = self
            .pr_commits(repo, number, cx)
            .0
            .first()
            .map(|c| c.s("sha"));
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::dim(
                        "逐个提交查看更改，而不是一次看全部。",
                    ))
                    .child(widgets::spacer())
                    .child(
                        widgets::btn(
                            "review-by-commit",
                            "逐提交评审",
                            first
                                .clone()
                                .map(|sha| review(repo, sha))
                                .unwrap_or(Act::None),
                        )
                        .disabled(first.is_none()),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    /// A pull request's commits, oldest first, as far as they've loaded;
    /// whether a page is loading; and, when there's a further page, the
    /// list whose page to turn for it. GitHub lists the oldest first, so
    /// pages load as they're wanted. GitLab and Bitbucket list the newest
    /// first, so every page loads before any shows.
    fn pr_commits(
        &mut self,
        repo: &str,
        number: u64,
        cx: &mut Context<Self>,
    ) -> (Vec<Value>, bool, Option<String>) {
        // The Commits tab's own list, so the two share their pages.
        let spec = ListSpec::new(format!("/repos/{repo}/pulls/{number}/commits"), |_| {
            Row::new("")
        });
        let github = crate::forge::is_github();
        loop {
            match self.fetch_list(&spec, cx) {
                Fetched::Items {
                    more: true,
                    loading: false,
                    ..
                } if !github => {
                    let next = self.page(&spec.id) + 1;
                    self.pages.insert(spec.id.clone(), next);
                }
                Fetched::Items { loading: true, .. } if !github => return (Vec::new(), true, None),
                Fetched::Items {
                    mut items,
                    loading,
                    more,
                } => {
                    if !github {
                        items.reverse();
                    }
                    return (items, loading, more.then(|| spec.id.clone()));
                }
                Fetched::Failed(_) => return (Vec::new(), false, None),
            }
        }
    }

    /// The Files tab's commit picker: all commits, or any one, growing as
    /// it scrolls.
    fn commit_picker(
        &mut self,
        repo: &str,
        number: u64,
        key: &str,
        n: i64,
        cx: &mut Context<Self>,
    ) -> Picker {
        let (commits, loading, more) = self.pr_commits(repo, number, cx);
        let sha = self.choice(key, "");
        let choose = |sha: String| Act::choose(key.to_string(), sha);
        let mut picker = Picker::new("显示更改来源", "筛选提交…", false).item(
            PickItem::new("所有提交", sha.is_empty(), choose(String::new()))
                .detail(format!("{n} 个提交，作为单个差异")),
        );
        for (i, c) in commits.iter().enumerate() {
            let short: String = c.s("sha").chars().take(7).collect();
            picker = picker.item(
                PickItem::new(
                    first_line(&c.s("commit.message")),
                    c.s("sha") == sha,
                    choose(c.s("sha")),
                )
                .detail(format!("{} of {n} · {short}", i + 1)),
            );
        }
        picker.loading = loading;
        picker.more = more;
        picker
    }

    fn pull_files(
        &mut self,
        repo: &str,
        number: u64,
        pr: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The whole pull request's changes, or one commit's: "" or its SHA.
        let commit_key = format!("pr.commit:{repo}#{number}");
        let sha = self.choice(&commit_key, "");
        let (mut commits, _, more) = self.pr_commits(repo, number, cx);
        let mut at = commits.iter().position(|c| c.s("sha") == sha);
        // Page on until the chosen commit has loaded, and the one after it,
        // so the next is a click away.
        if let Some(id) = more.filter(|_| !sha.is_empty()) {
            if at.is_none_or(|i| i + 1 == commits.len()) {
                let next = self.page(&id) + 1;
                self.pages.insert(id, next);
                commits = self.pr_commits(repo, number, cx).0;
                at = commits.iter().position(|c| c.s("sha") == sha);
            }
        }
        let total = pr.i("commits").max(commits.len() as i64);
        let picker = {
            let (repo, key) = (repo.to_string(), commit_key.clone());
            Picker::live(move |hub, cx| hub.commit_picker(&repo, number, &key, total, cx))
        };
        let comments = self
            .fetch(
                &format!("/repos/{repo}/pulls/{number}/comments?per_page=100"),
                cx,
            )
            .ready()
            .map(|v| v.list("").to_vec())
            .unwrap_or_default();
        // On one commit, the comments left on its own diff. Only GitHub's
        // say which commit they were left on, or can be left on one.
        let comments = if sha.is_empty() {
            comments
        } else {
            commit_comments(&comments, &sha)
        };
        let target = ReviewTarget {
            repo: repo.to_string(),
            number,
            commit: if sha.is_empty() {
                pr.s("head.sha")
            } else {
                sha.clone()
            },
            comments: sha.is_empty() || crate::forge::is_github(),
        };
        let hint = if target.comments {
            "点击一行即可留下评审评论，或按住 Shift 点击两行，评论其间的行。"
        } else {
            "此处的评论针对整个差异：选择“所有提交”即可留言。"
        };
        let header = widgets::row()
            .child(commit_bar(
                repo,
                &commit_key,
                &commits,
                at,
                !sha.is_empty(),
                total,
                picker,
            ))
            .child(div().flex_1().min_w_0().child(widgets::dim(hint)))
            .child(widgets::primary(
                "review-top",
                "评审更改",
                review_form(repo, number),
            ));
        let (files, loading) = if sha.is_empty() {
            let spec = ListSpec::new(format!("/repos/{repo}/pulls/{number}/files"), |_| {
                Row::new("")
            });
            // Every page, without asking: the tree needs the whole list.
            loop {
                match self.fetch_list(&spec, cx) {
                    Fetched::Items {
                        more: true,
                        loading: false,
                        ..
                    } => {
                        let next = self.page(&spec.id) + 1;
                        self.pages.insert(spec.id.clone(), next);
                    }
                    Fetched::Items { items, loading, .. } => break (items, loading),
                    Fetched::Failed(error) => {
                        return widgets::col()
                            .gap_3()
                            .child(header)
                            .child(widgets::error_box(&error))
                            .into_any_element()
                    }
                }
            }
        } else {
            match self.fetch(&format!("/repos/{repo}/commits/{sha}"), cx) {
                Load::Ready(c) => (c.list("files").to_vec(), false),
                Load::Loading => (Vec::new(), true),
                Load::Failed(error) => {
                    return widgets::col()
                        .gap_3()
                        .child(header)
                        .child(widgets::error_box(&error))
                        .into_any_element()
                }
            }
        };
        if files.is_empty() {
            let body = if loading {
                widgets::loading()
            } else {
                widgets::card()
                    .child(widgets::empty(if sha.is_empty() {
                        "没有更改的文件。"
                    } else {
                        "此提交未更改任何文件。"
                    }))
                    .into_any_element()
            };
            return widgets::col()
                .gap_3()
                .child(header)
                .child(body)
                .into_any_element();
        }

        // One file at a time on the right, picked from a tree on the left.
        let paths: Vec<String> = files.iter().map(|f| f.s("filename")).collect();
        let order = tree_order(&FileTree::build(&paths, |_| true));
        let key = format!("pr.file:{repo}#{number}");
        let chosen = self.choice(&key, "");
        let selected = paths
            .iter()
            .position(|f| *f == chosen)
            .or_else(|| order.first().copied())
            .unwrap_or(0);
        let comments_on = |name: &str| -> Vec<Value> {
            comments
                .iter()
                .filter(|c| c.s("path") == name && c.has("line"))
                .cloned()
                .collect()
        };

        let p = palette();
        let search_id = format!("pr-file-search:{repo}#{number}");
        let query = self.field_text(&search_id).trim().to_lowercase();
        let search = self.input(&search_id, "筛选文件…", cx).w_full();
        let tree = FileTree::build(&paths, |path| {
            query.is_empty() || path.to_lowercase().contains(&query)
        });
        let fold_prefix = format!("pr.dir:{repo}#{number}:");
        let mut entries = Vec::new();
        // While filtering every folder is open, so matches are never hidden.
        tree_entries(&tree, "", 0, &mut entries, &|dir| {
            query.is_empty() && self.is_open(&format!("{fold_prefix}{dir}"))
        });

        let mut picker = div()
            .id("pr-file-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroller("pr-file-list"))
            .py_1();
        if entries.is_empty() && !loading {
            picker = picker.child(div().p_3().child(widgets::faint("没有匹配的文件。")));
        }
        for (n, entry) in entries.into_iter().enumerate() {
            let indent = px(10.0 + entry.depth as f32 * 14.0);
            let row = div()
                .id(("pr-tree", n))
                .flex()
                .flex_row()
                .items_center()
                .gap_1p5()
                .h(px(26.0))
                .pl(indent)
                .pr_3()
                .cursor_pointer();
            picker = picker.child(match entry.kind {
                Entry::Dir { path, label, open } => {
                    let fold_key = format!("{fold_prefix}{path}");
                    row.hover(|s| s.bg(rgb(p.hover)))
                        .on_click(crate::hub::on(Act::run(move |hub, _, cx| {
                            // Folders start open; the set holds the closed ones.
                            if !hub.open.remove(&fold_key) {
                                hub.open.insert(fold_key.clone());
                            }
                            cx.notify();
                        })))
                        .child(icon(
                            if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.0,
                            p.text_dim,
                        ))
                        .child(icon("folder", 13.0, p.text_dim))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(rgb(p.text_dim))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(label),
                        )
                }
                Entry::File { index, label } => {
                    let file = &files[index];
                    let name = paths[index].clone();
                    let (mark, color) = match file.s("status").as_str() {
                        "added" => ("plus", widgets::green()),
                        "removed" => ("minus", widgets::red()),
                        "renamed" => ("arrow-right", widgets::yellow()),
                        _ => ("dot", widgets::yellow()),
                    };
                    let noted = comments_on(&name).len();
                    row.when(index == selected, |d| d.bg(rgb(p.selection_bg)))
                        .when(index != selected, |d| d.hover(|s| s.bg(rgb(p.hover))))
                        .tooltip(crate::ui::tip(name.clone(), None))
                        .on_click(crate::hub::on(Act::choose(key.clone(), name)))
                        // Lines up with a folder's chevron.
                        .child(div().w(px(12.0)).flex_none())
                        .child(icon(mark, 12.0, color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(label),
                        )
                        .when(noted > 0, |d| {
                            d.child(
                                widgets::row()
                                    .gap_0p5()
                                    .child(icon("comment", 11.0, p.text_dim))
                                    .child(widgets::faint(noted.to_string())),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(widgets::green()))
                                .child(format!("+{}", file.i("additions"))),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(widgets::red()))
                                .child(format!("−{}", file.i("deletions"))),
                        )
                }
            });
        }
        if loading {
            picker = picker.child(widgets::loading());
        }
        let position = order.iter().position(|&i| i == selected).unwrap_or(0);
        let picker = widgets::card()
            .w(px(300.0))
            .flex_none()
            .h_full()
            .child(
                widgets::row()
                    .px_3()
                    .h(px(34.0))
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if sha.is_empty() {
                                format!("{} 个文件", pr.i("changed_files"))
                            } else {
                                format!("{} 个文件", files.len())
                            }),
                    )
                    .child(widgets::spacer())
                    .child(widgets::faint(format!(
                        "{} of {}",
                        position + 1,
                        files.len()
                    ))),
            )
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(search),
            )
            .child(picker);

        let file = &files[selected];
        let name = file.s("filename");
        let step =
            |id: &'static str, icon_name: &'static str, label: &'static str, to: Option<&Value>| {
                let act = to
                    .map(|f| Act::choose(key.clone(), f.s("filename")))
                    .unwrap_or(Act::None);
                widgets::ibtn(id, icon_name, label, act).disabled(to.is_none())
            };
        let nav = widgets::row()
            .child(step(
                "file-prev",
                "chevron-left",
                "上一个文件",
                position
                    .checked_sub(1)
                    .and_then(|n| order.get(n))
                    .map(|&i| &files[i]),
            ))
            .child(widgets::spacer())
            .child(step(
                "file-next",
                "chevron-right",
                "下一个文件",
                order.get(position + 1).map(|&i| &files[i]),
            ));
        let short: String = sha.chars().take(12).collect();
        let diff = self.diff_file(
            &format!("prf{number}@{short}-{selected}"),
            file,
            Some(&target),
            &comments_on(&name),
            cx,
        );

        // A fresh handle per file, so each starts at its top.
        let diff_scroll = self.scroller(&format!("pr-diff:{short}:{name}"));
        widgets::col()
            .gap_3()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(240.0))
                    .gap_3()
                    .child(picker)
                    .child(
                        div()
                            .id("pr-diff")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .track_scroll(&diff_scroll)
                            .child(widgets::col().gap_2().pb_4().child(diff).child(nav)),
                    ),
            )
            .into_any_element()
    }

    /// Check runs one to a line, failing first, then running, then the
    /// rest, by name: mark, name, where it ran and how long, and the
    /// links. In a dialog (`in_modal`), following a link closes it.
    fn check_list(
        &mut self,
        id: &str,
        repo: &str,
        mut runs: Vec<Value>,
        in_modal: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let p = palette();
        let rank = |c: &Value| match (c.s("status").as_str(), c.s("conclusion").as_str()) {
            (_, "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure") => 0,
            ("completed", _) => 2,
            _ => 1,
        };
        runs.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.s("name").cmp(&b.s("name")))
        });
        let list_id = format!("{id}-list");
        let mut list = div()
            .id(gpui::ElementId::Name(list_id.clone().into()))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroller(&list_id));
        let leave = |act: Act| {
            if !in_modal {
                return act;
            }
            Act::run(move |hub, window, cx| {
                hub.close_modal(cx);
                hub.perform(act.clone(), window, cx);
            })
        };
        for (i, run) in runs.iter().enumerate() {
            let (mark, color) = status_icon(&run.s("status"), &run.s("conclusion"));
            let took = time::span(&run.s("started_at"), &run.s("completed_at"));
            let summary = match (run.s("conclusion").as_str(), took.is_empty()) {
                ("", _) => run.s("status").replace('_', " "),
                (c, true) => c.to_string(),
                (c, false) => format!("{c}，耗时 {took}"),
            };
            let app = run.s("app.name");
            let row = check_row(repo, run);
            let rerun = row.actions.into_iter().find(|a| a.label == "重新运行");
            let name = |part: &str| gpui::ElementId::Name(format!("{id}-{part}-{i}").into());
            list = list.child(
                div()
                    .id(name("row"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(32.0))
                    .px_4()
                    .text_size(px(12.0))
                    .hover(|s| s.bg(rgb(p.hover)))
                    .child(icon(mark, 14.0, color))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(run.s("name")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(p.text_dim))
                            .text_ellipsis()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(if app.is_empty() {
                                summary
                            } else {
                                format!("{app}  ·  {summary}")
                            }),
                    )
                    .when_some(rerun, |d, a| {
                        d.child(
                            crate::ui::Link::new(name("rerun"), "重新运行")
                                .on_click(crate::hub::on(a.act)),
                        )
                    })
                    .when(!matches!(row.open, Act::Url(ref u) if u.is_empty()), |d| {
                        d.child(
                            crate::ui::Link::new(name("details"), "Details")
                                .on_click(crate::hub::on(leave(row.open))),
                        )
                    }),
            );
        }
        list
    }

    /// What the dialog a commit's checks mark opens says: how they went
    /// (its title), and each one, as github.com shows it. `state` is the
    /// mark's, for the title until the runs are in.
    pub fn checks_dialog(
        &mut self,
        repo: &str,
        sha: &str,
        state: &str,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement) {
        let p = palette();
        let runs_path = format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100");
        let runs = self.fetch(&runs_path, cx).ready().cloned();
        // GitHub counts commit statuses among the checks too; elsewhere
        // they are the same jobs again.
        let statuses = crate::forge::is_github()
            .then(|| {
                self.fetch(&format!("/repos/{repo}/commits/{sha}/status"), cx)
                    .ready()
                    .cloned()
            })
            .flatten();
        let mut all: Vec<Value> = runs
            .as_ref()
            .map(|v| v.list("check_runs").to_vec())
            .unwrap_or_default();
        if let Some(statuses) = &statuses {
            all.extend(statuses.list("statuses").iter().map(status_as_run));
        }
        let loaded = runs.is_some() && (statuses.is_some() || !crate::forge::is_github());
        let (title, sub) = if loaded {
            let (_, _, title, sub) = check_summary(&all);
            (title, sub)
        } else {
            (
                ci_mark(state)
                    .map(|(_, _, t)| t.to_string())
                    .unwrap_or_else(|| "Checks".to_string()),
                String::new(),
            )
        };
        // Keep running checks moving while they show.
        if all.iter().any(|r| r.s("status") != "completed") {
            self.poll(
                &[
                    format!("/repos/{repo}/commits/{sha}/check-runs"),
                    format!("/repos/{repo}/commits/{sha}/status"),
                ],
                10,
                cx,
            );
        }
        let body = if !loaded {
            div()
                .p_4()
                .flex()
                .justify_center()
                .child(crate::ui::Spinner::new("checks-loading").size(16.0))
                .into_any_element()
        } else {
            self.check_list("checks-dialog", repo, all, true)
                .max_h(px(420.0))
                .border_t_1()
                .border_b_1()
                .border_color(rgb(p.divider))
                .bg(rgb(p.deep_bg))
                .into_any_element()
        };
        let short: String = sha.chars().take(7).collect();
        let head = widgets::dim(if sub.is_empty() {
            format!("于 {short}")
        } else {
            format!("{sub} 于 {short}")
        });
        (
            title,
            widgets::col()
                .gap_3()
                .child(head)
                .child(body)
                .into_any_element(),
        )
    }

    pub fn pull_checks(&mut self, repo: &str, sha: &str, cx: &mut Context<Self>) -> AnyElement {
        let repo_s = repo.to_string();
        let runs = ListSpec::new(
            format!("/repos/{repo}/commits/{sha}/check-runs"),
            move |c| check_row(&repo_s, c),
        )
        .items("check_runs")
        .empty("此提交没有检查运行。");
        let statuses = ListSpec::new(format!("/repos/{repo}/commits/{sha}/status"), |s| {
            let (icon_name, color) = match s.s("state").as_str() {
                "success" => ("check-circle", widgets::green()),
                "failure" | "error" => ("x-circle", widgets::red()),
                _ => ("dot", widgets::yellow()),
            };
            Row::new(s.s("context"))
                .icon(icon_name, color)
                .meta(s.s("description"))
                .open(Act::Url(s.s("target_url")))
        })
        .items("statuses")
        .unpaged()
        .empty("没有提交状态。");
        let runs = self.list(&runs, cx);
        let statuses = self.list(&statuses, cx);
        widgets::col()
            .gap_3()
            .child(widgets::h2("检查运行"))
            .child(runs)
            .child(widgets::h2("提交状态"))
            .child(statuses)
            .into_any_element()
    }

    pub fn compare(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = format!("/repos/{repo}/compare/{base}...{head}");
        let cmp = ready!(self.fetch(&path, cx));
        let status = cmp.s("status");
        let summary = format!(
            "{} 领先 {} 个提交，落后 {} 个（相对 {}）",
            head,
            cmp.i("ahead_by"),
            cmp.i("behind_by"),
            base
        );
        let mut col = widgets::col().gap_3();
        let mut rows: Vec<Row> = cmp
            .list("commits")
            .iter()
            .map(|c| commit_row(repo, c))
            .collect();
        self.resolve_authors(&mut rows, cx);
        self.resolve_pull_checks(&mut rows, cx);
        for (i, row) in rows.into_iter().enumerate() {
            col = col.child(self.render_row(&format!("cmp-c{i}"), row, cx));
        }
        let commits = widgets::card().child(col);
        let mut files = widgets::col().gap_3();
        for (i, f) in cmp.list("files").to_vec().iter().enumerate() {
            files = files.child(self.diff_file(&format!("cmp-f{i}"), f, None, &[], cx));
        }
        widgets::page()
            .child(
                widgets::row()
                    .child(widgets::title(format!("正在对比 {base}...{head}")))
                    .child(widgets::spacer())
                    .child(widgets::go_btn(
                        "create-pr",
                        format!("创建 {}", crate::forge::pr()),
                        new_pull_form(repo, base, head),
                    )),
            )
            .child(
                widgets::row()
                    .child(widgets::tag(status, widgets::gray()))
                    .child(widgets::dim(summary)),
            )
            .child(widgets::h2(format!(
                "{} 个提交",
                cmp.list("commits").len()
            )))
            .child(commits)
            .child(widgets::h2(format!(
                "{} 个文件已更改",
                cmp.list("files").len()
            )))
            .child(files)
            .into_any_element()
    }
}

/// The Files tab's choice of what to show: every commit's changes, or
/// one commit's, with buttons to step through them in order.
fn commit_bar(
    repo: &str,
    key: &str,
    commits: &[Value],
    at: Option<usize>,
    one: bool,
    n: i64,
    picker: Act,
) -> AnyElement {
    let p = palette();
    let choose = |sha: String| Act::choose(key.to_string(), sha);
    let short = |c: &Value| c.s("sha").chars().take(7).collect::<String>();
    let label = match at {
        Some(i) => format!("第 {} / {n} 个提交", i + 1),
        None if one => "一个提交".to_string(),
        None => "所有提交".to_string(),
    };
    let step =
        |id: &'static str, icon_name: &'static str, tip: &'static str, to: Option<&Value>| {
            IconButton::new(id, icon_name)
                .size(28.0)
                .icon_size(14.0)
                .color(p.text)
                .tooltip(tip, None)
                .disabled(to.is_none())
                .on_click(on(to.map(|c| choose(c.s("sha"))).unwrap_or(Act::None)))
        };
    // From all commits, "next" starts at the first.
    let (prev, next) = match at {
        Some(i) => (
            i.checked_sub(1).and_then(|i| commits.get(i)),
            commits.get(i + 1),
        ),
        None => (None, if one { None } else { commits.first() }),
    };
    let mut bar = widgets::row()
        .gap_1()
        .flex_none()
        .child(widgets::dropdown_btn(
            "pr-commit",
            Some(icon("commit", 14.0, p.text_dim).into_any_element()),
            label,
            picker,
        ))
        .child(step(
            "pr-commit-prev",
            "chevron-left",
            "上一个提交",
            prev,
        ))
        .child(step("pr-commit-next", "chevron-right", "下一个提交", next));
    if let Some(c) = at.map(|i| &commits[i]) {
        let headline = first_line(&c.s("commit.message"));
        bar = bar.child(
            Button::new("pr-commit-open", "")
                .h(px(28.0))
                .px_2()
                .gap_2()
                .max_w(px(360.0))
                .tooltip(headline.clone(), Some("打开此提交".into()))
                .child(
                    div()
                        .font_family(widgets::MONO)
                        .text_size(px(12.0))
                        .child(short(c)),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_ellipsis()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(headline),
                )
                .on_click(on(Act::Go(Route::Commit {
                    repo: repo.to_string(),
                    sha: c.s("sha"),
                }))),
        );
    }
    bar.into_any_element()
}

/// The review comments left on commit `sha`'s own diff, placed by the
/// lines they were left on rather than where those lines are now.
fn commit_comments(comments: &[Value], sha: &str) -> Vec<Value> {
    comments
        .iter()
        .filter(|c| c.s("original_commit_id") == sha && c.has("original_line"))
        .map(|c| {
            let mut c = c.clone();
            c["line"] = c["original_line"].clone();
            c["start_line"] = c["original_start_line"].clone();
            c
        })
        .collect()
}

/// A commit as a list row.
pub fn commit_row(repo: &str, c: &Value) -> Row {
    let sha = c.s("sha");
    let who = if c.has("author.login") {
        c.s("author.login")
    } else {
        c.s("commit.author.name")
    };
    let verified = c.b("commit.verification.verified");
    let mut row = Row::new(first_line(&c.s("commit.message")))
        .avatar(c.s("author.avatar_url"))
        .meta(format!(
            "{who} 提交了 {}",
            time::ago(&c.s("commit.author.date"))
        ))
        .commit(
            repo,
            sha.clone(),
            format!("提交了 {}", time::ago(&c.s("commit.author.date"))),
        )
        .right(sha.chars().take(7).collect::<String>())
        .open(Act::Go(Route::Commit {
            repo: repo.to_string(),
            sha: sha.clone(),
        }))
        .action("复制 SHA", Act::Copy(sha.clone()))
        .action(
            "浏览文件",
            Act::Go(Route::Tree {
                repo: repo.to_string(),
                git_ref: sha,
                path: String::new(),
                file: false,
            }),
        );
    if verified {
        row = row.tag("Verified", widgets::green());
    }
    row
}

impl Hub {
    /// One commit: message, author, stats, comments, and its diff.
    pub fn commit(&mut self, repo: &str, sha: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("/repos/{repo}/commits/{sha}");
        let c = ready!(self.fetch(&path, cx));
        let p = palette();
        let message = c.s("commit.message");
        let (headline, rest) = message.split_once('\n').unwrap_or((&message, ""));
        // GraphQL resolves co-authors to accounts; until it answers (or if
        // it can't), show the REST author.
        let head = self.commit_head(repo, sha, cx);
        let checks = head
            .as_ref()
            .map(|h| Checks::from_rollup(h.at("statusCheckRollup")).on(repo, sha))
            .unwrap_or_default();
        let authors = match head {
            Some(head) => self.commit_authors("commit", head.list("authors.nodes"), cx),
            None => {
                let login = c.s("author.login");
                let name = if login.is_empty() {
                    c.s("commit.author.name")
                } else {
                    login.clone()
                };
                let author = json!([{ "name": name, "avatarUrl": c.s("author.avatar_url"), "user": if login.is_empty() { Value::Null } else { json!({ "login": login }) } }]);
                self.commit_authors("commit", author.list(""), cx)
            }
        };
        let mut files = widgets::col().gap_3();
        for (i, f) in c.list("files").to_vec().iter().enumerate() {
            files = files.child(self.diff_file(&format!("cf-{i}"), f, None, &[], cx));
        }
        let comments_path = format!("/repos/{repo}/commits/{sha}/comments");
        let field = format!("commit-comment:{repo}@{sha}");
        let mut comments = widgets::col().gap_3();
        if let Some(list) = self.fetch(&comments_path, cx).ready().cloned() {
            for (i, cm) in list.list("").iter().enumerate() {
                let url = cm.s("url");
                let acts = CommentActs {
                    edit: Some(super::common::edit_comment(
                        &url,
                        &cm.s("body"),
                        &comments_path,
                    )),
                    delete: Some(super::common::delete_comment(&url, &comments_path)),
                    extra: Vec::new(),
                    reactions: crate::forge::is_github()
                        .then(|| format!("{}/reactions", super::common::api_path(&url))),
                    invalidate: comments_path.clone(),
                    quote_into: Some(field.clone()),
                };
                comments =
                    comments.child(self.comment_card(&format!("cc{i}"), cm, "commented", acts, cx));
            }
        }
        let submit = post_comment(&field, &comments_path, &comments_path);
        let composer = self.composer(&field, submit, Vec::new(), cx);
        let parents = c
            .list("parents")
            .iter()
            .map(|p| p.s("sha").chars().take(7).collect::<String>())
            .collect::<Vec<_>>()
            .join(", ");
        widgets::page()
            .child(
                widgets::card()
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(headline.to_string()),
                            )
                            .when(!rest.trim().is_empty(), |d| {
                                d.child(
                                    widgets::mono(rest.trim().to_string())
                                        .text_color(rgb(p.text_dim)),
                                )
                            }),
                    )
                    .child(
                        widgets::row()
                            .px_4()
                            .py_2()
                            .bg(rgb(p.deep_bg))
                            .border_t_1()
                            .border_color(rgb(p.divider))
                            .child(authors)
                            .child(widgets::dim(format!(
                                "提交了 {}",
                                time::ago(&c.s("commit.author.date"))
                            )))
                            .children(ci_mark_el("commit-checks", &checks, true))
                            .when(c.b("commit.verification.verified"), |d| {
                                d.child(widgets::tag("Verified", widgets::green()))
                            })
                            .child(widgets::spacer())
                            .child(widgets::dim(format!("父提交 {parents}")))
                            .child(widgets::mono(sha.to_string()))
                            .child(widgets::btn("copy-sha", "复制", Act::Copy(sha.to_string())))
                            .child(widgets::btn(
                                "browse",
                                "浏览文件",
                                Act::Go(Route::Tree {
                                    repo: repo.to_string(),
                                    git_ref: sha.to_string(),
                                    path: String::new(),
                                    file: false,
                                }),
                            )),
                    ),
            )
            .child(widgets::dim(format!(
                "显示 {} 个更改的文件，{} 处新增，{} 处删除",
                c.list("files").len(),
                c.i("stats.additions"),
                c.i("stats.deletions")
            )))
            .child(files)
            .child(widgets::h2("评论"))
            .child(comments)
            .child(composer)
            .child(div().h(px(8.0)))
            .child(widgets::btn(
                "back-to-repo",
                "返回仓库",
                Act::Go(Route::Repo {
                    repo: repo.to_string(),
                    tab: RepoTab::Commits,
                }),
            ))
            .into_any_element()
    }
}

/// Changed files as folders and files, for the PR file picker.
#[derive(Default)]
struct FileTree {
    dirs: std::collections::BTreeMap<String, FileTree>,
    /// (name, index into the file list)
    files: Vec<(String, usize)>,
}

impl FileTree {
    /// The tree of the paths `keep` accepts.
    fn build(paths: &[String], keep: impl Fn(&str) -> bool) -> FileTree {
        let mut root = FileTree::default();
        for (i, path) in paths.iter().enumerate() {
            if !keep(path) {
                continue;
            }
            let mut node = &mut root;
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().unwrap_or_default();
            for part in parts {
                node = node.dirs.entry(part.to_string()).or_default();
            }
            node.files.push((name.to_string(), i));
        }
        root.sort();
        root
    }

    fn sort(&mut self) {
        self.files.sort_by(|a, b| a.0.cmp(&b.0));
        self.dirs.values_mut().for_each(FileTree::sort);
    }

    /// A folder with nothing but one folder in it reads as one row:
    /// `app/packages/status-page-edge`.
    fn squash(mut label: String, mut node: &FileTree) -> (String, &FileTree) {
        while node.files.is_empty() && node.dirs.len() == 1 {
            let (name, only) = node.dirs.iter().next().unwrap();
            label = format!("{label}/{name}");
            node = only;
        }
        (label, node)
    }
}

enum Entry {
    Dir {
        path: String,
        label: String,
        open: bool,
    },
    File {
        index: usize,
        label: String,
    },
}

struct TreeEntry {
    depth: usize,
    kind: Entry,
}

/// The rows to draw, folders first; `closed` says which folders are shut.
fn tree_entries(
    node: &FileTree,
    prefix: &str,
    depth: usize,
    out: &mut Vec<TreeEntry>,
    closed: &dyn Fn(&str) -> bool,
) {
    for (name, child) in &node.dirs {
        let (label, child) = FileTree::squash(name.clone(), child);
        let path = if prefix.is_empty() {
            label.clone()
        } else {
            format!("{prefix}/{label}")
        };
        let open = !closed(&path);
        out.push(TreeEntry {
            depth,
            kind: Entry::Dir {
                path: path.clone(),
                label,
                open,
            },
        });
        if open {
            tree_entries(child, &path, depth + 1, out, closed);
        }
    }
    for (name, index) in &node.files {
        out.push(TreeEntry {
            depth,
            kind: Entry::File {
                index: *index,
                label: name.clone(),
            },
        });
    }
}

/// Every file in the order the tree shows them, for previous/next.
fn tree_order(tree: &FileTree) -> Vec<usize> {
    let mut entries = Vec::new();
    tree_entries(tree, "", 0, &mut entries, &|_| false);
    entries
        .into_iter()
        .filter_map(|e| match e.kind {
            Entry::File { index, .. } => Some(index),
            Entry::Dir { .. } => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{commit_comments, Checks};
    use crate::json::Json as _;
    use serde_json::json;

    #[test]
    fn commit_comments_sit_where_they_were_left() {
        let comments = [
            json!({ "id": 1, "original_commit_id": "aaa", "original_line": 4, "original_start_line": 2, "line": 9 }),
            json!({ "id": 2, "original_commit_id": "bbb", "original_line": 7, "line": 7 }),
            json!({ "id": 3, "original_commit_id": "aaa", "original_line": null, "line": null }),
        ];
        let on_a = commit_comments(&comments, "aaa");
        assert_eq!(on_a.len(), 1);
        assert_eq!(
            (on_a[0].i("id"), on_a[0].i("line"), on_a[0].i("start_line")),
            (1, 4, 2)
        );
        assert!(commit_comments(&comments, "ccc").is_empty());
    }

    #[test]
    fn checks_count_what_passed() {
        let rollup = json!({
            "state": "FAILURE",
            "contexts": {
                "checkRunCount": 5,
                "checkRunCountsByState": [
                    { "state": "SUCCESS", "count": 2 },
                    { "state": "SKIPPED", "count": 1 },
                    { "state": "FAILURE", "count": 2 },
                ],
                "statusContextCount": 1,
                "statusContextCountsByState": [{ "state": "SUCCESS", "count": 1 }],
            },
        });
        let checks = Checks::from_rollup(&rollup);
        assert_eq!(
            (checks.state.as_str(), checks.passed, checks.total),
            ("FAILURE", 4, 6)
        );
        assert_eq!(
            Checks::from_rollup(&serde_json::Value::Null),
            Checks::default()
        );
    }
}
