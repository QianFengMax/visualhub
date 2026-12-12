//! GitLab's to-do list, where GitHub has notifications: what needs you,
//! with what put it there, until it's done.

use crate::hub::{Act, Hub, MenuEntry, PullTab, Req, Route};
use crate::json::Json as _;
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::widgets;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _};
use serde_json::Value;

/// Why it's on the list, as GitLab says it.
fn why(action: &str) -> &'static str {
    match action {
        "assigned" => "指派了你",
        "mentioned" => "提及了你",
        "directly_addressed" => "回应了你",
        "build_failed" => "流水线失败",
        "marked" => "添加了待办",
        "approval_required" => "将你设为批准人",
        "unmergeable" => "无法合并",
        "review_requested" => "请求你评审",
        "review_submitted" => "评审了你的合并请求",
        "merge_train_removed" => "已从合并队列移除",
        "member_access_requested" => "请求访问权限",
        "added_approver" => "让你成为批准人",
        "ssh_key_expired" => "SSH 密钥已过期",
        "ssh_key_expiring_soon" => "SSH 密钥即将过期",
        _ => "",
    }
}

/// Where a to-do's target is in the app, or on the site.
fn open(t: &Value) -> Act {
    let repo = t.s("project.path_with_namespace");
    let target = t.at("target");
    let number = target.i("iid") as u64;
    match t.s("target_type").as_str() {
        "Issue" | "WorkItem" if !repo.is_empty() => Act::Go(Route::Issue { repo, number }),
        "MergeRequest" if !repo.is_empty() => Act::Go(Route::Pull {
            repo,
            number,
            tab: PullTab::Conversation,
        }),
        "Commit" if !repo.is_empty() => Act::Go(Route::Commit {
            repo,
            sha: target.s("id"),
        }),
        _ => Act::Url(t.s("target_url")),
    }
}

impl Hub {
    pub fn gl_todos(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.choice("todos.state", "pending");
        let kind = self.choice("todos.type", "");
        let mut path = format!("/api/v4/todos?state={state}");
        if !kind.is_empty() {
            path.push_str(&format!("&type={kind}"));
        }
        let pending = state == "pending";
        let spec = ListSpec::new(path, move |t| {
            let target = t.at("target");
            let open_now = target.s("state") == "opened";
            let (icon, color) = match t.s("target_type").as_str() {
                "MergeRequest" => (
                    if target.s("state") == "merged" {
                        "pr-merged"
                    } else {
                        "PR"
                    },
                    if open_now {
                        widgets::green()
                    } else {
                        widgets::purple()
                    },
                ),
                "Issue" | "WorkItem" => (
                    "议题",
                    if open_now {
                        widgets::green()
                    } else {
                        widgets::purple()
                    },
                ),
                "Commit" => ("commit", widgets::gray()),
                _ => ("bell", widgets::gray()),
            };
            let title = if target.s("title").is_empty() {
                t.s("body")
            } else {
                target.s("title")
            };
            let reference = target.s("references.short");
            let id = t.i("id");
            let mut row = Row::new(title)
                .icon(icon, color)
                .meta(format!(
                    "{}{}  ·  {} {}  ·  {}",
                    t.s("project.path_with_namespace"),
                    if reference.is_empty() {
                        String::new()
                    } else {
                        format!(" {reference}")
                    },
                    t.s("author.name"),
                    why(&t.s("action_name")),
                    time::ago(&t.s("created_at"))
                ))
                .body(if target.s("title").is_empty() {
                    String::new()
                } else {
                    t.s("body")
                })
                .open(open(t));
            if pending {
                row = row
                    .action(
                        "完成",
                        Req::rest("POST", format!("/api/v4/todos/{id}/mark_as_done"))
                            .ok("已标为完成")
                            .inval("/api/v4/todos")
                            .act(),
                    )
                    .inline();
            }
            row
        })
        .empty(if pending {
            "你已全部完成！"
        } else {
            "尚无已完成项。"
        });
        let list = self.list(&spec, cx);
        let kinds = [
            ("", "Everything"),
            ("Issue", "Issues"),
            ("MergeRequest", "合并请求"),
            ("Commit", "Commits"),
            ("Epic", "Epics"),
        ];
        let kind_menu = Act::menu(
            kinds
                .iter()
                .map(|(v, l)| MenuEntry::check(*l, kind == *v, Act::choose("todos.type", *v)))
                .collect(),
        );
        widgets::page()
            .child(
                widgets::row()
                    .child(widgets::title("待办列表"))
                    .child(widgets::spacer())
                    .child(widgets::btn(
                        "todo-settings",
                        "通知设置",
                        Act::Url(format!("{}/-/profile/notifications", crate::forge::web())),
                    ))
                    .child(widgets::primary(
                        "todos-done",
                        "全部标记为完成",
                        Req::rest("POST", "/api/v4/todos/mark_as_done")
                            .ok("全部完成")
                            .inval("/api/v4/todos")
                            .act(),
                    )),
            )
            .child(
                widgets::row()
                    .child(widgets::chips(vec![
                        (
                            "待办".into(),
                            pending,
                            Act::choose("todos.state", "pending"),
                        ),
                        ("完成".into(), !pending, Act::choose("todos.state", "done")),
                    ]))
                    .child(widgets::spacer())
                    .child(widgets::btn(
                        "todo-type",
                        format!(
                            "{} ▾",
                            kinds
                                .iter()
                                .find(|k| k.0 == kind)
                                .map(|k| k.1)
                                .unwrap_or("Everything")
                        ),
                        kind_menu,
                    )),
            )
            .child(list)
            .into_any_element()
    }
}
