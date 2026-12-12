//! Search across GitHub: repositories, issues, pull requests, users,
//! code, commits and topics.

use super::common::{issue_row, repo_row, user_row};
use super::pulls::commit_row;
use crate::hub::{Act, Hub, MenuEntry, Route};
use crate::json::{enc, first_line, Json as _};
use crate::resource::{ListSpec, Row};
use crate::widgets;
use gpui::{px, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};

const KINDS: [(&str, &str); 7] = [
    ("repositories", "Repositories"),
    ("issues", "Issues"),
    ("pulls", "拉取请求"),
    ("users", "Users"),
    ("code", "Code"),
    ("commits", "Commits"),
    ("topics", "Topics"),
];

impl Hub {
    pub fn search(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.choice("search.kind", "repositories");
        let sort = self.choice(&format!("search.sort:{kind}"), "");
        self.submits.insert(
            "search.q".into(),
            Act::run(|hub, _, cx| {
                let q = hub.field_text("search.q");
                hub.choices.insert("search.applied".into(), q);
                cx.notify();
            }),
        );
        // A query typed into the jump box arrives in the field; apply it.
        let typed = self.field_text("search.q");
        let applied = match self.choices.get("search.applied") {
            Some(q) => q.clone(),
            None => {
                self.choices.insert("search.applied".into(), typed.clone());
                typed
            }
        };
        let input = self
            .input(
                "search.q",
                &format!(
                    "搜索 {} — 限定符如 language:rust user:octocat work",
                    crate::forge::name()
                ),
                cx,
            )
            .w_full()
            .h(px(34.0));
        let sorts: &[(&str, &str)] = match kind.as_str() {
            "repositories" => &[
                ("", "最佳匹配"),
                ("stars", "星标最多"),
                ("forks", "复刻最多"),
                ("updated", "最近更新"),
            ],
            "issues" | "pulls" => &[
                ("", "最佳匹配"),
                ("comments", "评论最多"),
                ("created", "Newest"),
                ("updated", "最近更新"),
                ("reactions", "反应最多"),
            ],
            "users" => &[
                ("", "最佳匹配"),
                ("followers", "关注者最多"),
                ("repositories", "仓库最多"),
                ("joined", "最近加入"),
            ],
            "commits" => &[
                ("", "最佳匹配"),
                ("author-date", "Newest"),
                ("committer-date", "最近提交"),
            ],
            _ => &[("", "最佳匹配")],
        };
        let sort_key = format!("search.sort:{kind}");
        let sort_menu = Act::menu(
            sorts
                .iter()
                .map(|(v, l)| MenuEntry::check(*l, sort == *v, Act::choose(&sort_key, *v)))
                .collect(),
        );
        let sort_label = sorts
            .iter()
            .find(|s| s.0 == sort)
            .map(|s| s.1)
            .unwrap_or("最佳匹配");

        let results = if applied.trim().is_empty() {
            widgets::empty("输入搜索内容并按 Enter。")
        } else {
            let sort_q = if sort.is_empty() {
                String::new()
            } else {
                format!("&sort={sort}&order=desc")
            };
            let q = enc(applied.trim());
            let spec = match kind.as_str() {
                "issues" => ListSpec::new(
                    format!(
                        "/search/issues?q={}{sort_q}",
                        enc(&format!("{} is:issue", applied.trim()))
                    ),
                    |i| issue_row(i, true),
                ),
                "pulls" => ListSpec::new(
                    format!(
                        "/search/issues?q={}{sort_q}",
                        enc(&format!("{} is:pr", applied.trim()))
                    ),
                    |i| issue_row(i, true),
                ),
                "users" => ListSpec::new(format!("/search/users?q={q}{sort_q}"), user_row).people(),
                "code" => ListSpec::new(format!("/search/code?q={q}"), |c| {
                    let repo = c.s("repository.full_name");
                    let path = c.s("path");
                    Row::new(path.clone())
                        .icon("file", widgets::gray())
                        .meta(repo.clone())
                        .open(Act::Go(Route::Tree {
                            repo: repo.clone(),
                            git_ref: default_ref(c),
                            path,
                            file: true,
                        }))
                }),
                "commits" => ListSpec::new(format!("/search/commits?q={q}{sort_q}"), |c| {
                    let repo = c.s("repository.full_name");
                    let mut row = commit_row(&repo, c).meta(format!(
                        "{repo}  ·  {}",
                        first_line(&c.s("commit.author.name"))
                    ));
                    if let Some(commit) = &mut row.commit {
                        commit.after = format!("提交到 {repo}");
                    }
                    row
                }),
                "topics" => ListSpec::new(format!("/search/topics?q={q}"), |t| {
                    let name = t.s("name");
                    Row::new(if t.s("display_name").is_empty() {
                        name.clone()
                    } else {
                        t.s("display_name")
                    })
                    .icon("tag", widgets::gray())
                    .meta(format!("#{name}"))
                    .body(t.s("short_description"))
                    .open(Act::run(move |hub, _, cx| {
                        hub.choices
                            .insert("search.kind".into(), "repositories".into());
                        let q = format!("topic:{name}");
                        hub.set_field("search.q", q.clone());
                        hub.choices.insert("search.applied".into(), q);
                        cx.notify();
                    }))
                }),
                _ => ListSpec::new(format!("/search/repositories?q={q}{sort_q}"), repo_row),
            }
            .items("items")
            .empty("无结果。");
            self.list(&spec, cx)
        };
        widgets::page()
            .child(widgets::title("Search"))
            .child(input)
            .child(
                widgets::row()
                    .child(widgets::chips(
                        KINDS
                            .iter()
                            .map(|(v, l)| {
                                let label = match *v {
                                    "repositories" => crate::forge::repos_title(),
                                    "pulls" => crate::forge::prs_title(),
                                    _ => l,
                                };
                                (label.to_string(), kind == *v, Act::choose("search.kind", *v))
                            })
                            .collect(),
                    ))
                    .child(widgets::spacer())
                    .child(widgets::btn("search-sort", format!("排序：{sort_label} ▾"), sort_menu)),
            )
            .child(results)
            .child(widgets::faint("Search syntax: in:title, author:, label:, language:, stars:>N, created:>2024-01-01, org:, repo:, is:open …"))
            .into_any_element()
    }
}

/// Code search hits carry the blob SHA but not the branch; the default
/// branch is the right place to look at them.
fn default_ref(c: &serde_json::Value) -> String {
    let url = c.s("html_url");
    // https://github.com/o/r/blob/<ref>/path
    url.split("/blob/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("HEAD")
        .to_string()
}
