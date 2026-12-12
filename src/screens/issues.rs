//! Issues: yours across GitHub, a repository's, one issue's conversation
//! with everything its sidebar edits, and labels and milestones.

use super::common::{
    self, api_path, delete_comment, edit_comment, issue_row, post_comment, side_section,
    CommentActs,
};
use crate::form::{DropOption, Field, FormSpec};
use crate::hub::{on, Act, Hub, MenuEntry, RepoTab, Req, Route};
use crate::json::{enc, Json as _};
use crate::picker::{PickItem, Picker};
use crate::ready;
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::ui::palette;
use crate::widgets::{self, rgb};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, ElementId, FontWeight, IntoElement as _, ParentElement as _,
    Styled as _,
};
use serde_json::{json, Value};

pub fn new_issue_form(repo: &str) -> Act {
    let repo = repo.to_string();
    let target = repo.clone();
    FormSpec::new(format!("在 {repo} 中新建议题"))
        .submit("提交新议题")
        .width(640.0)
        .field(Field::text("title", "Title").required())
        .field(Field::multiline("body", "Description").hint("支持 Markdown。"))
        .field(Field::dropdown(
            "标签",
            "Labels",
            format!("/repos/{repo}/labels?per_page=100"),
            |l| {
                DropOption::new(l.s("name"), l.s("name"))
                    .color(l.s("color"))
                    .detail(l.s("description"))
            },
        ))
        .field(Field::dropdown(
            "assignees",
            "Assignees",
            format!("/repos/{repo}/assignees?per_page=100"),
            |u| DropOption::new(u.s("login"), u.s("login")).avatar(u.s("avatar_url")),
        ))
        .field(Field::dropdown_one(
            "里程碑",
            "Milestone",
            format!("/repos/{repo}/milestones?state=open&per_page=100"),
            "无里程碑",
            |m| {
                let due = if m.has("due_on") {
                    format!("截止 {}", time::date(&m.s("due_on")))
                } else {
                    "无截止日期".to_string()
                };
                DropOption::new(m.i("number"), m.s("title")).detail(due)
            },
        ))
        .rest("POST", format!("/repos/{repo}/issues"))
        .ok("议题已创建")
        .inval(format!("/repos/{repo}/issues"))
        .then(move |hub, value, cx| {
            hub.go(
                Route::Issue {
                    repo: target.clone(),
                    number: value.i("number") as u64,
                },
                cx,
            );
        })
        .act()
}

/// How many issues and pull requests a repository has open and closed.
const ISSUE_COUNTS: &str = "query($o: String!, $n: String!) { repository(owner: $o, name: $n) { openIssues: issues(states: OPEN) { totalCount } closedIssues: issues(states: CLOSED) { totalCount } openPulls: pullRequests(states: OPEN) { totalCount } closedPulls: pullRequests(states: [CLOSED, MERGED]) { totalCount } } }";

/// A search query over issues and pull requests as a paged list.
pub fn search_spec(query: &str, show_repo: bool) -> ListSpec {
    ListSpec::new(
        format!("/search/issues?q={}&sort=updated", enc(query)),
        move |item| issue_row(item, show_repo),
    )
    .items("items")
    .empty("没有匹配的结果。")
}

impl Hub {
    /// A repository's open and closed counts (`openIssues`, `closedPulls`,
    /// ...), once known. Kept with its issues, so creating or closing one
    /// counts again.
    pub fn issue_counts(&mut self, repo: &str, cx: &mut Context<Self>) -> Option<Value> {
        let (owner, name) = repo.split_once('/')?;
        let vars = json!({ "o": owner, "n": name });
        self.fetch_gql(&format!("/repos/{repo}/issues"), ISSUE_COUNTS, vars, cx)
            .ready()
            .map(|v| v.at("repository").clone())
    }

    /// Issues you created, are assigned, or are mentioned in.
    pub fn my_issues(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.my_items("issue", cx)
    }

    /// The shared page behind Issues and Pull requests.
    pub fn my_items(&mut self, kind: &str, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("my.{kind}");
        let filter = self.choice(&key, "created");
        let state_key = format!("{key}.state");
        let state = self.choice(&state_key, "open");
        let mut filters = vec![
            ("created", "Created", "author:@me"),
            ("assigned", "Assigned", "assignee:@me"),
            ("mentioned", "Mentioned", "mentions:@me"),
        ];
        if kind == "pr" {
            filters.push(("review", "评审请求", "review-requested:@me"));
            filters.push(("reviewed", "你已评审", "reviewed-by:@me"));
        }
        let qualifier = filters
            .iter()
            .find(|f| f.0 == filter)
            .map(|f| f.2)
            .unwrap_or("author:@me");
        let query = format!("is:{kind} is:{state} {qualifier} archived:false");
        let spec = search_spec(&query, true);
        let list = self.list(&spec, cx);
        let title = if kind == "pr" {
            crate::forge::prs_title()
        } else {
            "Issues"
        };
        let mut states = vec![
            (
                "Open".to_string(),
                state == "open",
                Act::choose(&state_key, "open"),
            ),
            (
                "Closed".to_string(),
                state == "closed",
                Act::choose(&state_key, "closed"),
            ),
        ];
        if kind == "pr" && !crate::forge::is_github() {
            states.insert(
                1,
                (
                    "Merged".to_string(),
                    state == "merged",
                    Act::choose(&state_key, "merged"),
                ),
            );
        }
        widgets::page()
            .child(widgets::title(title))
            .child(
                widgets::row()
                    .justify_between()
                    .child(widgets::chips(
                        filters
                            .iter()
                            .map(|(v, l, _)| (l.to_string(), filter == *v, Act::choose(&key, *v)))
                            .collect(),
                    ))
                    .child(widgets::chips(states)),
            )
            .child(widgets::faint(query))
            .child(list)
            .into_any_element()
    }

    /// A repository's Issues tab.
    pub fn repo_issues(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let view_key = format!("issues.view:{repo}");
        let view = self.choice(&view_key, "list");
        let header = widgets::row()
            .child(widgets::chips(vec![
                (
                    "Issues".into(),
                    view == "list",
                    Act::choose(&view_key, "list"),
                ),
                (
                    "Labels".into(),
                    view == "labels",
                    Act::choose(&view_key, "labels"),
                ),
                (
                    "Milestones".into(),
                    view == "milestones",
                    Act::choose(&view_key, "milestones"),
                ),
            ]))
            .child(widgets::spacer());
        match view.as_str() {
            "labels" => {
                let body = self.labels_view(repo, cx);
                widgets::col()
                    .gap_3()
                    .child(header)
                    .child(body)
                    .into_any_element()
            }
            "milestones" => {
                let body = self.milestones_view(repo, cx);
                widgets::col()
                    .gap_3()
                    .child(header)
                    .child(body)
                    .into_any_element()
            }
            _ => {
                let list = self.issue_list(repo, "issue", cx);
                widgets::col()
                    .gap_3()
                    .child(header.child(widgets::go_btn(
                        "new-issue",
                        "新建议题",
                        new_issue_form(repo),
                    )))
                    .child(list)
                    .into_any_element()
            }
        }
    }

    /// The filterable list of a repository's issues or pull requests.
    pub fn issue_list(&mut self, repo: &str, kind: &str, cx: &mut Context<Self>) -> AnyElement {
        let state_key = format!("{kind}.state:{repo}");
        let state = self.choice(&state_key, "open");
        let sort_key = format!("{kind}.sort:{repo}");
        let sort = self.choice(&sort_key, "created-desc");
        let query_field = format!("{kind}.q:{repo}");
        let applied_key = format!("{kind}.applied:{repo}");
        let applied = self.choice(&applied_key, "");
        let label_key = format!("{kind}.label:{repo}");
        let label = self.choice(&label_key, "");

        let (sort_field, direction) = sort.split_once('-').unwrap_or(("created", "desc"));
        let spec = if applied.trim().is_empty() {
            let path = if kind == "pr" {
                format!("/repos/{repo}/pulls?state={state}&sort={sort_field}&direction={direction}")
            } else {
                let mut path = format!(
                    "/repos/{repo}/issues?state={state}&sort={sort_field}&direction={direction}"
                );
                if state == "merged" {
                    path = format!(
                        "/repos/{repo}/issues?state=closed&sort={sort_field}&direction={direction}"
                    );
                }
                if !label.is_empty() {
                    path.push_str(&format!("&labels={}", enc(&label)));
                }
                path
            };
            let is_pr = kind == "pr";
            let repo_for_rows = repo.to_string();
            ListSpec::new(path, move |item| {
                let mut row = issue_row(item, false);
                if is_pr {
                    let mut item = item.clone();
                    item["pull_request"] = json!({});
                    row = issue_row(&item, false);
                    row = row.meta(format!(
                        "{} opened {} by {}  ·  {} → {}",
                        crate::forge::pr_ref(item.i("number")),
                        time::ago(&item.s("created_at")),
                        common::shown_name(item.at("user")),
                        item.s("head.label"),
                        item.s("base.ref")
                    ));
                }
                let _ = &repo_for_rows;
                row
            })
            .filter(move |item| is_pr || !item.has("pull_request"))
            .empty(if kind == "pr" {
                if crate::forge::is_gitlab() {
                    "没有匹配的合并请求。"
                } else {
                    "没有匹配的拉取请求。"
                }
            } else {
                "没有匹配的议题。"
            })
        } else {
            let mut query = format!("repo:{repo} is:{kind} {applied}");
            if state == "merged" {
                query.push_str(" is:merged");
            } else if state != "all" {
                query.push_str(&format!(" is:{state}"));
            }
            if !label.is_empty() {
                query.push_str(&format!(" label:\"{label}\""));
            }
            search_spec(&query, false)
        };

        let apply_key = applied_key.clone();
        let field = query_field.clone();
        self.submits.insert(
            query_field.clone(),
            Act::run(move |hub, _, cx| {
                let text = hub.field_text(&field);
                hub.choices.insert(apply_key.clone(), text);
                cx.notify();
            }),
        );
        let search = self
            .input(
                &query_field,
                "筛选，例如 author:octocat bug in:title — 回车",
                cx,
            )
            .w(px(360.0));

        let labels_menu = {
            let mut entries = vec![MenuEntry::check(
                "任意标签",
                label.is_empty(),
                Act::choose(&label_key, ""),
            )];
            if let Some(labels) = self
                .fetch(&format!("/repos/{repo}/labels?per_page=100"), cx)
                .ready()
                .cloned()
            {
                for l in labels.list("") {
                    let name = l.s("name");
                    entries.push(MenuEntry::check(
                        name.clone(),
                        label == name,
                        Act::choose(&label_key, name),
                    ));
                }
            }
            Act::menu(entries)
        };
        let sorts = [
            ("created-desc", "Newest"),
            ("created-asc", "Oldest"),
            ("comments-desc", "评论最多"),
            ("updated-desc", "最近更新"),
        ];
        let sort_menu = Act::menu(
            sorts
                .iter()
                .map(|(v, l)| MenuEntry::check(*l, sort == *v, Act::choose(&sort_key, *v)))
                .collect(),
        );
        let list = self.list(&spec, cx);
        // "12 Open", "34 Closed", as github.com heads the list.
        let counts = self.issue_counts(repo, cx);
        let counted = |label: &str, key: &str| match counts
            .as_ref()
            .map(|c| c.i(&format!("{key}.totalCount")))
        {
            Some(n) => format!("{n} {label}"),
            None => label.to_string(),
        };
        let gitlab_prs = kind == "pr" && !crate::forge::is_github();
        let (open_key, closed_key) = match (kind, gitlab_prs) {
            (_, true) => ("openPulls", "closedOnlyPulls"),
            ("pr", _) => ("openPulls", "closedPulls"),
            _ => ("openIssues", "closedIssues"),
        };
        let mut chips = vec![
            (
                counted("Open", open_key),
                state == "open",
                Act::choose(&state_key, "open"),
            ),
            (
                counted("Closed", closed_key),
                state == "closed",
                Act::choose(&state_key, "closed"),
            ),
            (
                "All".to_string(),
                state == "all",
                Act::choose(&state_key, "all"),
            ),
        ];
        if gitlab_prs {
            chips.insert(
                1,
                (
                    counted("Merged", "mergedPulls"),
                    state == "merged",
                    Act::choose(&state_key, "merged"),
                ),
            );
        }
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .flex_wrap()
                    .child(widgets::chips(chips))
                    .child(search)
                    .child(widgets::btn(
                        ElementId::Name(format!("{kind}-labels").into()),
                        if label.is_empty() {
                            "标签 ▾".to_string()
                        } else {
                            format!("标签：{label} ▾")
                        },
                        labels_menu,
                    ))
                    .when(kind == "issue" || applied.is_empty(), |d| {
                        d.child(widgets::btn(
                            ElementId::Name(format!("{kind}-sort").into()),
                            format!(
                                "Sort: {} ▾",
                                sorts
                                    .iter()
                                    .find(|s| s.0 == sort)
                                    .map(|s| s.1)
                                    .unwrap_or("Newest")
                            ),
                            sort_menu,
                        ))
                    }),
            )
            .child(list)
            .into_any_element()
    }

    /// One issue's page.
    pub fn issue(&mut self, repo: &str, number: u64, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("/repos/{repo}/issues/{number}");
        let issue = ready!(self.fetch(&path, cx));
        if issue.has("pull_request") {
            // An issue number that is really a pull request (GitHub numbers
            // both alike, so `#12` can be either): show it as one, in this
            // page's place rather than as another step back.
            if self.route
                == (Route::Issue {
                    repo: repo.to_string(),
                    number,
                })
            {
                self.route = Route::Pull {
                    repo: repo.to_string(),
                    number,
                    tab: crate::hub::PullTab::Conversation,
                };
                cx.notify();
            }
            return self.pull(repo, number, crate::hub::PullTab::Conversation, cx);
        }
        let header = self.issue_header(repo, &issue, false, cx);
        let timeline = self.issue_timeline(repo, number, &issue, cx);
        let sidebar = self.issue_sidebar(repo, &issue, false, cx);
        widgets::page()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_6()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(timeline))
                    .child(div().w(px(280.0)).flex_none().child(sidebar)),
            )
            .into_any_element()
    }

    /// The title, state and byline shared by issues and pull requests.
    pub fn issue_header(
        &mut self,
        repo: &str,
        issue: &Value,
        is_pr: bool,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let number = issue.i("number");
        let (icon_name, _) = common::issue_icon(issue);
        let state = issue.s("state");
        let merged = issue.b("merged") || issue.has("merged_at");
        let (label, fill) = if merged {
            ("Merged", widgets::purple_fill())
        } else if state == "closed" {
            if !is_pr && issue.s("state_reason") == "not_planned" {
                ("已关闭（不计划）", widgets::gray_fill())
            } else if is_pr {
                ("Closed", widgets::red_fill())
            } else {
                ("Closed", widgets::purple_fill())
            }
        } else if issue.b("draft") {
            ("Draft", widgets::gray_fill())
        } else {
            ("Open", widgets::green_fill())
        };
        let kind = if is_pr { "pulls" } else { "issues" };
        let edit = FormSpec::new(if is_pr {
            format!("编辑 {}", crate::forge::pr())
        } else {
            "编辑议题".to_string()
        })
        .width(680.0)
        .field(
            Field::text("title", "Title")
                .value(issue.s("title"))
                .required(),
        )
        .field(
            Field::multiline("body", "Description")
                .value(issue.s("body"))
                .keep_empty(),
        )
        .rest("PATCH", format!("/repos/{repo}/{kind}/{number}"))
        .ok("Saved")
        .inval(crate::forge::issue_api(repo, number, is_pr))
        .inval(format!("/repos/{repo}/pulls/{number}"))
        .act();
        let byline = if is_pr {
            format!(
                "{} 想要将 {} 个提交从 {} 合并到 {}  ·  开启于 {}",
                common::shown_name(issue.at("user")),
                issue.i("commits"),
                issue.s("base.ref"),
                issue.s("head.label"),
                time::ago(&issue.s("created_at"))
            )
        } else {
            format!(
                "{} 开启了此议题 {}  ·  {} 条评论",
                common::shown_name(issue.at("user")),
                time::ago(&issue.s("created_at")),
                issue.i("comments")
            )
        };
        widgets::col()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(rgb(palette().divider))
            .child(
                widgets::row()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .text_size(px(24.0))
                            .child(issue.s("title"))
                            .child(div().text_color(rgb(palette().text_dim)).child(if is_pr {
                                crate::forge::pr_ref(number)
                            } else {
                                format!("#{number}")
                            })),
                    )
                    .child(widgets::btn("edit-issue", "Edit", edit))
                    .child(widgets::btn(
                        "copy-issue-link",
                        "复制链接",
                        Act::Copy(issue.s("html_url")),
                    )),
            )
            .child(
                widgets::row()
                    .child(widgets::pill(icon_name, label, fill))
                    .child(widgets::dim(byline)),
            )
            .into_any_element()
    }

    /// The body, then every comment and event, then the composer.
    fn issue_timeline(
        &mut self,
        repo: &str,
        number: u64,
        issue: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inval = format!("/repos/{repo}/issues/{number}");
        let me = self.login();
        let field = format!("comment:{repo}#{number}");
        let mut col = widgets::col().gap_3();
        let body_acts = CommentActs {
            edit: Some(
                FormSpec::new("编辑描述")
                    .width(680.0)
                    .field(
                        Field::multiline("body", "Description")
                            .value(issue.s("body"))
                            .keep_empty(),
                    )
                    .rest("PATCH", format!("/repos/{repo}/issues/{number}"))
                    .ok("Saved")
                    .inval(inval.clone())
                    .act(),
            ),
            delete: None,
            extra: Vec::new(),
            // Bitbucket has no reactions.
            reactions: (!crate::forge::is_bitbucket())
                .then(|| format!("/repos/{repo}/issues/{number}/reactions")),
            invalidate: inval.clone(),
            quote_into: Some(field.clone()),
        };
        col = col.child(self.comment_card("issue-body", issue, "opened", body_acts, cx));

        let spec = ListSpec::new(format!("/repos/{repo}/issues/{number}/timeline"), |_| {
            Row::new("")
        });
        match self.fetch_list(&spec, cx) {
            crate::resource::Fetched::Items {
                items,
                loading,
                more,
            } => {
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
            crate::resource::Fetched::Failed(error) => col = col.child(widgets::error_box(&error)),
        }

        let open = issue.s("state") == "open";
        let state_path = format!("/repos/{repo}/issues/{number}");
        let close = |reason: &'static str, label: &'static str| {
            let (state_path, inval, field) = (state_path.clone(), inval.clone(), field.clone());
            Act::run(move |hub, window, cx| {
                let text = hub.field_text(&field);
                let state_path = state_path.clone();
                let comment_path = format!("{state_path}/comments");
                let clear = field.clone();
                let req = Req::custom(move |client| {
                    if !text.trim().is_empty() {
                        client.json("POST", &comment_path, Some(&json!({ "body": text })))?;
                    }
                    let body = if reason == "reopened" {
                        json!({ "state": "open", "state_reason": "reopened" })
                    } else {
                        json!({ "state": "closed", "state_reason": reason })
                    };
                    client.json("PATCH", &state_path, Some(&body))
                })
                .ok(label)
                .inval(inval.clone())
                .then(move |hub, _, cx| {
                    hub.set_field(&clear, "");
                    cx.notify();
                });
                hub.perform(req.act(), window, cx);
            })
        };
        let extra = if open {
            vec![
                widgets::icon_action(
                    "close-issue",
                    "issue-closed",
                    widgets::purple(),
                    "以已完成关闭",
                    close("completed", "议题已关闭"),
                )
                .into_any_element(),
                widgets::icon_action(
                    "close-np",
                    "issue-skip",
                    widgets::gray(),
                    "以不计划关闭",
                    close("not_planned", "议题已关闭"),
                )
                .into_any_element(),
            ]
        } else {
            vec![widgets::icon_action(
                "reopen-issue",
                "issue",
                widgets::green(),
                "重新开启议题",
                close("reopened", "议题已重新开启"),
            )
            .into_any_element()]
        };
        let submit = post_comment(
            &field,
            &format!("/repos/{repo}/issues/{number}/comments"),
            &inval,
        );
        if issue.b("locked") {
            col = col.child(widgets::dim("🔒 此对话已锁定。"));
        }
        col.child(self.composer(&field, submit, extra, cx))
            .into_any_element()
    }

    /// One entry of an issue or pull request timeline.
    #[allow(clippy::too_many_arguments)]
    pub fn timeline_item(
        &mut self,
        repo: &str,
        id: &str,
        event: &Value,
        field: &str,
        inval: &str,
        _me: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let kind = event.s("event");
        let actor = if event.has("actor") {
            event.at("actor").clone()
        } else {
            event.at("user").clone()
        };
        let when = event.s("created_at");
        Some(match kind.as_str() {
            "commented" => {
                let url = event.s("url");
                let mine = event.s("user.login") == self.login();
                let acts = CommentActs {
                    edit: mine.then(|| edit_comment(&url, &event.s("body"), inval)),
                    delete: Some(delete_comment(&url, inval)),
                    extra: Vec::new(),
                    reactions: (!crate::forge::is_bitbucket())
                        .then(|| format!("{}/reactions", api_path(&url))),
                    invalidate: inval.to_string(),
                    quote_into: Some(field.to_string()),
                };
                self.comment_card(id, event, "commented", acts, cx)
            }
            "reviewed" => {
                let state = event.s("state");
                let (icon_name, color, verb) = match state.as_str() {
                    "approved" => ("check-circle", widgets::green(), "approved these changes"),
                    "changes_requested" => ("x-circle", widgets::red(), "请求了更改"),
                    "dismissed" => ("skip", widgets::gray(), "评审被驳回"),
                    _ => ("eye", widgets::gray(), "reviewed"),
                };
                let when = event.s("submitted_at");
                let head = self.timeline_event(icon_name, color, &actor, verb, &when, None, cx);
                if event.s("body").trim().is_empty() {
                    head
                } else {
                    let body = self.markdown(id, &event.s("body"), cx);
                    widgets::col()
                        .child(head)
                        .child(div().ml(px(44.0)).child(widgets::card().p_3().child(body)))
                        .into_any_element()
                }
            }
            "committed" => {
                let sha = event.s("sha");
                let message = crate::json::first_line(&event.s("message"));
                let author = json!({ "login": event.s("author.name") });
                let info = self.commit_info.get(&sha).cloned().unwrap_or_default();
                let people = Some(info.authors).filter(|a| !a.is_empty());
                // Its checks' mark, then its SHA, as github.com ends the line.
                let sha_btn = widgets::row()
                    .gap_2()
                    .children(crate::screens::pulls::ci_mark_el(
                        ElementId::Name(format!("{id}-checks").into()),
                        &info.checks,
                        false,
                    ))
                    .child(
                        widgets::btn(
                            ElementId::Name(format!("{id}-sha").into()),
                            sha.chars().take(7).collect::<String>(),
                            Act::Go(Route::Commit {
                                repo: repo.to_string(),
                                sha: sha.clone(),
                            }),
                        )
                        .h(px(20.0))
                        .font_family(widgets::MONO),
                    )
                    .into_any_element();
                if let Some(people) = people {
                    // Every author's face and name, as on the commit.
                    let who = widgets::row()
                        .gap_2()
                        .child(self.author_avatars(&people, cx))
                        .child(
                            crate::screens::repo::author_names(id, &people)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .into_any_element();
                    return Some(self.timeline_event_by(
                        "commit",
                        widgets::gray(),
                        who,
                        format!("提交了  {message}"),
                        &event.s("author.date"),
                        Some(sha_btn),
                    ));
                }
                self.timeline_event(
                    "commit",
                    widgets::gray(),
                    &author,
                    format!("提交了  {message}"),
                    &event.s("author.date"),
                    Some(sha_btn),
                    cx,
                )
            }
            "labeled" | "unlabeled" => {
                let chip = widgets::label_chip(&event.s("label.name"), &event.s("label.color"));
                let verb = if kind == "labeled" {
                    "添加了标签"
                } else {
                    "移除了标签"
                };
                self.timeline_event(
                    "标签",
                    widgets::gray(),
                    &actor,
                    verb,
                    &when,
                    Some(chip.into_any_element()),
                    cx,
                )
            }
            "assigned" | "unassigned" => {
                let who = event.s("assignee.login");
                let text = if kind == "assigned" {
                    format!("指派给 {who}")
                } else {
                    format!("取消指派 {who}")
                };
                self.timeline_event("person", widgets::gray(), &actor, text, &when, None, cx)
            }
            "closed" => {
                let reason = event.s("state_reason");
                let text = if reason == "not_planned" {
                    "以不计划关闭了此议题".to_string()
                } else {
                    "关闭了此议题".to_string()
                };
                self.timeline_event(
                    "issue-closed",
                    widgets::purple(),
                    &actor,
                    text,
                    &when,
                    None,
                    cx,
                )
            }
            "reopened" => self.timeline_event(
                "议题",
                widgets::green(),
                &actor,
                "重新开启了此议题",
                &when,
                None,
                cx,
            ),
            "merged" => self.timeline_event(
                "pr-merged",
                widgets::purple(),
                &actor,
                format!(
                    "合并了提交 {}",
                    event.s("commit_id").chars().take(7).collect::<String>()
                ),
                &when,
                None,
                cx,
            ),
            "renamed" => self.timeline_event(
                "铅笔",
                widgets::gray(),
                &actor,
                format!(
                    "将标题从 {} 改为 {}",
                    event.s("rename.from"),
                    event.s("rename.to")
                ),
                &when,
                None,
                cx,
            ),
            "milestoned" | "demilestoned" => self.timeline_event(
                "里程碑",
                widgets::gray(),
                &actor,
                format!(
                    "{}了里程碑 {}",
                    if kind == "milestoned" {
                        "将此添加到"
                    } else {
                        "将此移出"
                    },
                    event.s("milestone.title")
                ),
                &when,
                None,
                cx,
            ),
            "locked" | "unlocked" => self.timeline_event(
                if kind == "locked" { "lock" } else { "unlock" },
                widgets::gray(),
                &actor,
                if kind == "locked" {
                    "锁定了此对话"
                } else {
                    "解锁了此对话"
                },
                &when,
                None,
                cx,
            ),
            "cross-referenced" => {
                let source = event.at("source.issue").clone();
                let title = source.s("title");
                let route = common::issue_route(&source);
                let link = widgets::btn(
                    ElementId::Name(format!("{id}-ref").into()),
                    crate::json::clip(&format!("{title} #{}", source.i("number")), 60),
                    Act::Go(route),
                )
                .h(px(20.0))
                .into_any_element();
                self.timeline_event(
                    "链接",
                    widgets::gray(),
                    &actor,
                    "在此提及了",
                    &when,
                    Some(link),
                    cx,
                )
            }
            "referenced" => {
                let sha = event.s("commit_id");
                if sha.is_empty() {
                    return None;
                }
                let link = widgets::btn(
                    ElementId::Name(format!("{id}-commit").into()),
                    sha.chars().take(7).collect::<String>(),
                    Act::Go(Route::Commit {
                        repo: common::repo_of(&event.s("commit_url")),
                        sha,
                    }),
                )
                .h(px(20.0))
                .into_any_element();
                self.timeline_event(
                    "commit",
                    widgets::gray(),
                    &actor,
                    "在提交中引用了此项",
                    &when,
                    Some(link),
                    cx,
                )
            }
            "review_requested" | "review_request_removed" => {
                let who = if event.has("requested_reviewer") {
                    event.s("requested_reviewer.login")
                } else {
                    event.s("requested_team.name")
                };
                let text = if kind == "review_requested" {
                    format!("向 {who} 请求评审")
                } else {
                    format!("移除了对 {who} 的评审请求")
                };
                self.timeline_event("eye", widgets::gray(), &actor, text, &when, None, cx)
            }
            "head_ref_deleted" => self.timeline_event(
                "branch",
                widgets::gray(),
                &actor,
                "删除了头分支",
                &when,
                None,
                cx,
            ),
            "head_ref_restored" => self.timeline_event(
                "branch",
                widgets::gray(),
                &actor,
                "恢复了头分支",
                &when,
                None,
                cx,
            ),
            "head_ref_force_pushed" => self.timeline_event(
                "branch",
                widgets::gray(),
                &actor,
                "强制推送了头分支",
                &when,
                None,
                cx,
            ),
            "ready_for_review" => self.timeline_event(
                "eye",
                widgets::green(),
                &actor,
                "将此标记为可评审",
                &when,
                None,
                cx,
            ),
            "convert_to_draft" => self.timeline_event(
                "pr-draft",
                widgets::gray(),
                &actor,
                "将此转为草稿",
                &when,
                None,
                cx,
            ),
            "pinned" | "unpinned" => self.timeline_event(
                "置顶",
                widgets::gray(),
                &actor,
                format!("{kind}了此议题"),
                &when,
                None,
                cx,
            ),
            "transferred" => self.timeline_event(
                "arrow-right",
                widgets::gray(),
                &actor,
                "转移了此议题",
                &when,
                None,
                cx,
            ),
            "connected" | "disconnected" => self.timeline_event(
                "链接",
                widgets::gray(),
                &actor,
                format!("{kind}了拉取请求"),
                &when,
                None,
                cx,
            ),
            "marked_as_duplicate" => self.timeline_event(
                "复制",
                widgets::gray(),
                &actor,
                "将此标记为重复",
                &when,
                None,
                cx,
            ),
            "added_to_project_v2"
            | "project_v2_item_status_changed"
            | "added_to_project"
            | "moved_columns_in_project" => self.timeline_event(
                "项目",
                widgets::gray(),
                &actor,
                "在项目中更新了此项",
                &when,
                None,
                cx,
            ),
            "deployed" => self.timeline_event(
                "火箭",
                widgets::gray(),
                &actor,
                "部署了此项",
                &when,
                None,
                cx,
            ),
            // GitLab's system notes ("added ~bug label", "approved this
            // merge request") say what happened in their own words.
            "system_note" => {
                // Some arrive as HTML (a changed title's diff), some as Markdown.
                let text = link_labels(&crate::markdown::strip_tags(&crate::json::first_line(
                    &event.s("body"),
                )));
                let icon_name = if text.starts_with("approved") {
                    "check-circle"
                } else if text.contains("commit") {
                    "commit"
                } else if text.contains("label") {
                    "标签"
                } else if text.contains("assigned") || text.contains("review") {
                    "人员"
                } else if text.starts_with("closed") {
                    "issue-closed"
                } else if text.starts_with("merged") {
                    "pr-merged"
                } else if text.contains("milestone") {
                    "里程碑"
                } else if text.starts_with("mentioned") {
                    "链接"
                } else {
                    "dot"
                };
                self.timeline_event(icon_name, widgets::gray(), &actor, text, &when, None, cx)
            }
            _ => return None,
        })
    }

    /// Assignees, labels, milestone, and the issue's other actions.
    pub fn issue_sidebar(
        &mut self,
        repo: &str,
        issue: &Value,
        is_pr: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Bitbucket's pull requests have no assignees, labels or
        // milestones, and nothing else here applies to them.
        if crate::forge::is_bitbucket() {
            return widgets::col().into_any_element();
        }
        let number = issue.i("number");
        let path = crate::forge::issue_api(repo, number, is_pr);
        let inval_issue = path.clone();
        let inval_pull = format!("/repos/{repo}/pulls/{number}");
        let with_inval = move |req: Req| req.inval(inval_issue.clone()).inval(inval_pull.clone());

        // Assignees.
        let current: Vec<String> = issue
            .list("assignees")
            .iter()
            .map(|a| a.s("login"))
            .collect();
        let mut assignee_picker = Picker::new("最多指派 10 人", "筛选成员…", true);
        match self
            .fetch(&format!("/repos/{repo}/assignees?per_page=100"), cx)
            .ready()
            .cloned()
        {
            Some(users) => {
                for user in users.list("") {
                    let login = user.s("login");
                    let on_now = current.contains(&login);
                    let req = |method: &'static str| {
                        with_inval(
                            Req::rest(method, format!("{path}/assignees"))
                                .body(json!({ "assignees": [login] })),
                        )
                        .act()
                    };
                    assignee_picker = assignee_picker.item(
                        PickItem::toggle(login.clone(), on_now, req("POST"), req("DELETE"))
                            .avatar(user.s("avatar_url")),
                    );
                }
            }
            None => assignee_picker.loading = true,
        }
        let mut assignees = widgets::col().gap_1();
        if current.is_empty() {
            let me = self.login();
            assignees = assignees.child(
                widgets::row().child(widgets::dim("无人 —")).child(
                    crate::ui::Link::new("assign-self", "指派给自己").on_click(on(
                        with_inval(
                            Req::rest("POST", format!("{path}/assignees"))
                                .body(json!({ "assignees": [me] })),
                        )
                        .act(),
                    )),
                ),
            );
        }
        for a in issue.list("assignees").to_vec() {
            let avatar = self.avatar_of(&a, 20.0, cx);
            assignees = assignees.child(widgets::row().child(avatar).child(a.s("login")));
        }

        // Labels.
        let current_labels: Vec<String> =
            issue.list("labels").iter().map(|l| l.s("name")).collect();
        let mut label_picker = Picker::new("应用标签", "筛选标签…", true);
        match self
            .fetch(&format!("/repos/{repo}/labels?per_page=100"), cx)
            .ready()
            .cloned()
        {
            Some(labels) => {
                for l in labels.list("") {
                    let name = l.s("name");
                    let on_now = current_labels.contains(&name);
                    let add = with_inval(
                        Req::rest("POST", format!("{path}/labels"))
                            .body(json!({ "labels": [name] })),
                    )
                    .act();
                    let remove =
                        with_inval(Req::rest("DELETE", format!("{path}/labels/{}", enc(&name))))
                            .act();
                    label_picker = label_picker.item(
                        PickItem::toggle(name, on_now, add, remove)
                            .color(l.s("color"))
                            .detail(l.s("description")),
                    );
                }
            }
            None => label_picker.loading = true,
        }
        let mut labels = div().flex().flex_row().flex_wrap().gap_1();
        if current_labels.is_empty() {
            labels = labels.child(widgets::dim("暂无"));
        }
        for l in issue.list("labels") {
            labels = labels.child(widgets::label_chip(&l.s("name"), &l.s("color")));
        }

        // Milestone.
        let mut milestone_picker =
            Picker::new("设置里程碑", "筛选里程碑…", false).item(PickItem::new(
                "无里程碑",
                !issue.has("milestone"),
                with_inval(Req::rest("PATCH", path.clone()).body(json!({ "milestone": null })))
                    .act(),
            ));
        match self
            .fetch(
                &format!("/repos/{repo}/milestones?state=open&per_page=100"),
                cx,
            )
            .ready()
            .cloned()
        {
            Some(ms) => {
                for m in ms.list("") {
                    let n = m.i("number");
                    let due = if m.has("due_on") {
                        format!("截止 {}", crate::time::date(&m.s("due_on")))
                    } else {
                        "无截止日期".to_string()
                    };
                    milestone_picker = milestone_picker.item(
                        PickItem::new(
                            m.s("title"),
                            issue.i("milestone.number") == n,
                            with_inval(
                                Req::rest("PATCH", path.clone()).body(json!({ "milestone": n })),
                            )
                            .act(),
                        )
                        .detail(due),
                    );
                }
            }
            None => milestone_picker.loading = true,
        }
        let milestone: AnyElement = if issue.has("milestone") {
            let m = issue.at("milestone");
            let total = m.i("open_issues") + m.i("closed_issues");
            let done = if total > 0 {
                m.i("closed_issues") as f32 / total as f32
            } else {
                0.0
            };
            widgets::col()
                .gap_1()
                .child(m.s("title"))
                .child(crate::ui::ProgressBar::new(done).h(px(6.0)).w_full())
                .into_any_element()
        } else {
            widgets::dim("无里程碑").into_any_element()
        };

        // Everything else.
        let locked = issue.b("locked");
        let lock = if locked {
            with_inval(Req::rest("DELETE", format!("{path}/lock")).ok("对话已解锁"))
                .act()
        } else {
            FormSpec::new("锁定对话")
                .submit("Lock")
                .field(Field::choice(
                    "lock_reason",
                    "Reason",
                    &[
                        ("", "无原因"),
                        ("off-topic", "Off-topic"),
                        ("过于激烈", "过于激烈"),
                        ("resolved", "Resolved"),
                        ("spam", "Spam"),
                    ],
                ))
                .rest("PUT", format!("{path}/lock"))
                .map(|body, values| {
                    if values.s("lock_reason").is_empty() {
                        json!({})
                    } else {
                        body
                    }
                })
                .ok("对话已锁定")
                .inval(path.clone())
                .inval(format!("/repos/{repo}/pulls/{number}"))
                .act()
        };
        let node = issue.s("node_id");
        let pin = with_inval(
            Req::gql(
                "mutation($id: ID!) { pinIssue(input: {issueId: $id}) { clientMutationId } }",
                json!({ "id": node }),
            )
            .ok("议题已置顶"),
        )
        .act();
        let unpin = with_inval(
            Req::gql(
                "mutation($id: ID!) { unpinIssue(input: {issueId: $id}) { clientMutationId } }",
                json!({ "id": node }),
            )
            .ok("议题已取消置顶"),
        )
        .act();
        let transfer_node = node.clone();
        let transfer = FormSpec::new("转移议题")
            .submit("Transfer")
            .note("将此议题移至你有写入权限的另一仓库。目标仓库中不存在的标签和里程碑将被丢弃。")
            .field(Field::text("target", if crate::forge::is_gitlab() { "目标项目（group/name）" } else { "目标仓库（owner/name）" }).required())
            .build_with(move |values| {
                let target = values.s("target");
                let Some((owner, name)) = target.split_once('/') else {
                    return Err("请使用 owner/name 格式。".into());
                };
                let (owner, name, id) = (owner.trim().to_string(), name.trim().to_string(), transfer_node.clone());
                Ok(Req::custom(move |client| {
                    let repo = client.graphql(
                        "query($o: String!, $n: String!) { repository(owner: $o, name: $n) { id } }",
                        json!({ "o": owner, "n": name }),
                    )?;
                    client.graphql(
                        "mutation($i: ID!, $r: ID!) { transferIssue(input: {issueId: $i, repositoryId: $r}) { issue { number url } } }",
                        json!({ "i": id, "r": repo.s("repository.id") }),
                    )
                })
                .ok("议题已转移")
                .then(|hub, value, cx| {
                    let url = value.s("transferIssue.issue.url");
                    hub.open_link(&url, cx);
                })
                .act())
            })
            .act();
        let delete_repo = repo.to_string();
        let delete = Req::gql(
            "mutation($id: ID!) { deleteIssue(input: {issueId: $id}) { clientMutationId } }",
            json!({ "id": node }),
        )
        .ok("议题已删除")
        .inval(format!("/repos/{repo}/issues"))
        .then(move |hub, _, cx| {
            hub.go(
                Route::Repo {
                    repo: delete_repo.clone(),
                    tab: RepoTab::Issues,
                },
                cx,
            )
        })
        .act()
        .confirm(
            "删除此议题？",
            "删除议题会永久移除它及其评论。仅管理员可执行此操作。",
            "删除议题",
        );
        let subscribe_url = if crate::forge::is_gitlab() {
            issue.s("html_url")
        } else {
            format!(
                "{}{}",
                crate::forge::web(),
                format!("/repos/{repo}/issues/{number}").replace("/repos", "")
            )
        };
        let mut actions = widgets::col().gap_1().child(
            widgets::ibtn(
                "lock",
                if locked { "unlock" } else { "lock" },
                if locked {
                    "解锁对话"
                } else {
                    "锁定对话"
                },
                lock,
            )
            .w_full(),
        );
        if !is_pr {
            if !crate::forge::is_gitlab() {
                actions = actions
                    .child(widgets::ibtn("pin", "pin", "置顶议题", pin).w_full())
                    .child(widgets::ibtn("unpin", "pin", "取消置顶议题", unpin).w_full());
            }
            actions = actions
                .child(
                    widgets::ibtn(
                        "转移",
                        "arrow-right",
                        if crate::forge::is_gitlab() {
                            "移动议题"
                        } else {
                            "转移议题"
                        },
                        transfer,
                    )
                    .w_full(),
                )
                .child(
                    widgets::ibtn(
                        "branch-for-issue",
                        "branch",
                        "为此议题创建分支",
                        crate::screens::repo::new_branch_form(
                            repo,
                            &format!("{number}-{}", slug(&issue.s("title"))),
                        ),
                    )
                    .w_full(),
                )
                .child(widgets::ibtn("delete-issue", "trash", "删除议题", delete).w_full());
        }
        actions = actions.child(
            widgets::ibtn(
                "订阅",
                "bell",
                "通知设置…",
                Act::Url(subscribe_url),
            )
            .w_full(),
        );

        widgets::col()
            .gap_3()
            .child(side_section(
                "assignees",
                "Assignees",
                Some(assignee_picker.act()),
                assignees.into_any_element(),
            ))
            .child(side_section(
                "标签",
                "Labels",
                Some(label_picker.act()),
                labels.into_any_element(),
            ))
            .child(side_section(
                "里程碑",
                "Milestone",
                Some(milestone_picker.act()),
                milestone,
            ))
            .child(actions)
            .into_any_element()
    }

    /// The repository's labels, with create, edit and delete.
    fn labels_view(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("/repos/{repo}/labels");
        let create = FormSpec::new("新建标签")
            .submit("创建标签")
            .field(Field::text("name", "Name").required())
            .field(Field::text("description", "Description"))
            .field(Field::text("color", "颜色（十六进制，不含 #）").value("ededed"))
            .rest("POST", path.clone())
            .ok("标签已创建")
            .inval(path.clone())
            .act();
        let repo_s = repo.to_string();
        let spec = ListSpec::new(path.clone(), move |label| {
            let name = label.s("name");
            let lpath = format!("/repos/{repo_s}/labels/{}", enc(&name));
            let inval = format!("/repos/{repo_s}/labels");
            let mut row = Row::new(String::new())
                .meta(label.s("description"))
                .open(Act::choose(format!("issues.view:{repo_s}"), "list"))
                .action(
                    "Edit",
                    FormSpec::new(format!("编辑标签 {name}"))
                        .field(
                            Field::text("new_name", "Name")
                                .value(name.clone())
                                .required(),
                        )
                        .field(
                            Field::text("description", "Description")
                                .value(label.s("description"))
                                .keep_empty(),
                        )
                        .field(Field::text("color", "颜色（十六进制，不含 #）").value(label.s("color")))
                        .rest("PATCH", lpath.clone())
                        .ok("标签已保存")
                        .inval(inval.clone())
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", lpath)
                        .ok("标签已删除")
                        .inval(inval)
                        .act()
                        .confirm(
                            "删除标签？",
                            format!(
                                "“{name}”将从每个议题和 {} 中移除。",
                                crate::forge::pr()
                            ),
                            "Delete",
                        ),
                )
                .inline();
            row.labels = vec![(name, label.s("color"))];
            row
        })
        .empty("暂无标签。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::h2("Labels"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("new-label", "新建标签", create)),
            )
            .child(list)
            .into_any_element()
    }

    /// The repository's milestones, with progress and editing.
    fn milestones_view(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let state_key = format!("milestones.state:{repo}");
        let state = self.choice(&state_key, "open");
        let path = format!("/repos/{repo}/milestones");
        let create = FormSpec::new("新建里程碑")
            .submit("创建里程碑")
            .field(Field::text("title", "Title").required())
            .field(Field::text("due_on", "截止日期").hint("YYYY-MM-DDT00:00:00Z，可选"))
            .field(Field::multiline("description", "Description"))
            .rest("POST", path.clone())
            .ok("里程碑已创建")
            .inval(path.clone())
            .act();
        let repo_s = repo.to_string();
        let spec = ListSpec::new(format!("{path}?state={state}&sort=due_on"), move |m| {
            let n = m.i("number");
            let mpath = format!("/repos/{repo_s}/milestones/{n}");
            let inval = format!("/repos/{repo_s}/milestones");
            let open = m.i("open_issues");
            let closed = m.i("closed_issues");
            let pct = if open + closed > 0 {
                closed * 100 / (open + closed)
            } else {
                0
            };
            let due = if m.has("due_on") {
                format!("截止 {}", time::date(&m.s("due_on")))
            } else {
                "无截止日期".into()
            };
            let title = m.s("title");
            let state_toggle = if m.s("state") == "open" {
                ("Close", "closed")
            } else {
                ("Reopen", "打开")
            };
            Row::new(title.clone())
                .icon("milestone", widgets::gray())
                .meta(format!(
                    "{due}  ·  {pct}% 已完成  ·  {open} 未关闭  ·  {closed} 已关闭"
                ))
                .body(m.s("description"))
                .open(Act::run({
                    let repo = repo_s.clone();
                    move |hub, _, cx| {
                        hub.choices
                            .insert(format!("issues.view:{repo}"), "list".into());
                        hub.choices.insert(
                            format!("issue.applied:{repo}"),
                            format!("milestone:\"{title}\""),
                        );
                        cx.notify();
                    }
                }))
                .action(
                    "Edit",
                    FormSpec::new("编辑里程碑")
                        .field(Field::text("title", "Title").value(m.s("title")).required())
                        .field(Field::text("due_on", "截止日期").value(m.s("due_on")))
                        .field(
                            Field::multiline("description", "Description")
                                .value(m.s("description"))
                                .keep_empty(),
                        )
                        .rest("PATCH", mpath.clone())
                        .ok("里程碑已保存")
                        .inval(inval.clone())
                        .act(),
                )
                .action(
                    state_toggle.0,
                    Req::rest("PATCH", mpath.clone())
                        .body(json!({ "state": state_toggle.1 }))
                        .ok("里程碑已更新")
                        .inval(inval.clone())
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", mpath)
                        .ok("里程碑已删除")
                        .inval(inval)
                        .act()
                        .confirm(
                            "删除里程碑？",
                            "其中的议题将失去里程碑。",
                            "Delete",
                        ),
                )
        })
        .empty("暂无里程碑。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::chips(vec![
                        (
                            "Open".into(),
                            state == "open",
                            Act::choose(&state_key, "open"),
                        ),
                        (
                            "Closed".into(),
                            state == "closed",
                            Act::choose(&state_key, "closed"),
                        ),
                    ]))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("new-milestone", "新建里程碑", create)),
            )
            .child(list)
            .into_any_element()
    }
}

/// A title as a branch-name slug.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(40).collect()
}

/// Markdown links (`[9002946](https://…)`) as their labels, for a line
/// shown as plain text.
fn link_labels(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let target = &after[close + 2..];
            target.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_read_as_their_labels() {
        assert_eq!(
            link_labels("started session [9002946](https://gitlab.com/a/-/b/9002946) triggered by @ashrafkhamis"),
            "started session 9002946 triggered by @ashrafkhamis"
        );
        assert_eq!(link_labels("added ~[bug] label"), "added ~[bug] label");
    }
}
