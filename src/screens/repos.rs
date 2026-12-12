//! Your repositories, stars and watches, invitations, and the New
//! repository form.

use super::common::repo_row;
use crate::hub::{Act, Hub, MenuEntry, Req, Route};
use crate::json::Json as _;
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::widgets;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};

impl Hub {
    pub fn repos(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // The chosen values are keys, matched further down, so they stay in
        // English; the labels beside them are what the reader sees.
        let tab = self.choice("repos.tab", "yours");
        let kind = self.choice("repos.kind", "all");
        let sort = self.choice("repos.sort", "pushed");
        let gitlab = crate::forge::is_gitlab();
        let title = crate::forge::repos_title();
        let mut tabs = vec![(
            format!("你的 {}", title.to_lowercase()),
            tab == "yours",
            Act::choose("repos.tab", "yours"),
        )];
        // Bitbucket has no stars.
        if !crate::forge::is_bitbucket() {
            tabs.push((
                "星标".into(),
                tab == "starred",
                Act::choose("repos.tab", "starred"),
            ));
        }
        // GitLab and Bitbucket list neither what you watch nor
        // invitations to accept.
        let gitlab = gitlab || crate::forge::is_bitbucket();
        if !gitlab {
            tabs.push((
                "关注中".into(),
                tab == "watching",
                Act::choose("repos.tab", "watching"),
            ));
            tabs.push((
                "邀请".into(),
                tab == "invites",
                Act::choose("repos.tab", "invites"),
            ));
        }
        let tabs = widgets::chips(tabs);
        let body = match tab.as_str() {
            "starred" => {
                let spec = ListSpec::new(
                    format!(
                        "/user/starred?sort={}",
                        if sort == "pushed" {
                            "updated"
                        } else {
                            "created"
                        }
                    ),
                    |r| {
                        let full = r.s("full_name");
                        repo_row(r).action(
                            "取消星标",
                            Req::rest("DELETE", format!("/user/starred/{full}"))
                                .ok("已取消星标")
                                .inval("/user/starred")
                                .act(),
                        )
                    },
                )
                .empty("你还没有星标任何仓库。");
                self.list(&spec, cx)
            }
            "watching" => {
                let spec = ListSpec::new("/user/subscriptions", |r| {
                    let full = r.s("full_name");
                    repo_row(r).action(
                        "取消关注",
                        Req::rest("DELETE", format!("/repos/{full}/subscription"))
                            .ok("Unwatched")
                            .inval("/user/subscriptions")
                            .act(),
                    )
                })
                .empty("你没有关注任何仓库。");
                self.list(&spec, cx)
            }
            "invites" => {
                let spec = ListSpec::new("/user/repository_invitations", |i| {
                    let id = i.i("id");
                    Row::new(i.s("repository.full_name"))
                        .icon("mail", widgets::gray())
                        .meta(format!(
                            "{} 邀请你 {}，权限为 {}",
                            i.s("inviter.login"),
                            time::ago(&i.s("created_at")),
                            i.s("permissions")
                        ))
                        .action(
                            "Accept",
                            Req::rest("PATCH", format!("/user/repository_invitations/{id}"))
                                .ok("已接受邀请")
                                .inval("/user/repo")
                                .act(),
                        )
                        .danger(
                            "Decline",
                            Req::rest("DELETE", format!("/user/repository_invitations/{id}"))
                                .ok("已拒绝邀请")
                                .inval("/user/repository_invitations")
                                .act(),
                        )
                        .inline()
                })
                .empty("没有待处理的仓库邀请。");
                self.list(&spec, cx)
            }
            _ => {
                let path = match kind.as_str() {
                    "all" => format!("/user/repos?sort={sort}&affiliation=owner,collaborator,organization_member"),
                    "owner" => format!("/user/repos?sort={sort}&affiliation=owner"),
                    k => format!("/user/repos?sort={sort}&type={k}"),
                };
                let spec = ListSpec::new(path, repo_row).empty("暂无仓库。");
                self.list(&spec, cx)
            }
        };
        let sorts = [
            ("pushed", "最后推送"),
            ("updated", "最后更新"),
            ("created", "Newest"),
            ("full_name", "Name"),
        ];
        let kinds: &[(&str, &str)] = if gitlab {
            &[
                ("all", "All"),
                ("owner", "由你拥有"),
                ("public", "Public"),
                ("internal", "Internal"),
                ("private", "Private"),
            ]
        } else {
            &[
                ("all", "All"),
                ("owner", "由你拥有"),
                ("public", "Public"),
                ("private", "Private"),
                ("member", "Member"),
            ]
        };
        widgets::page()
            .child(
                widgets::row()
                    .child(widgets::title(title))
                    .child(widgets::spacer())
                    .child(widgets::go_btn(
                        "new-repo",
                        if gitlab {
                            "新建项目"
                        } else {
                            "新建仓库"
                        },
                        Act::Go(Route::NewRepo { owner: None }),
                    )),
            )
            .child(
                widgets::row()
                    .flex_wrap()
                    .child(tabs)
                    .child(widgets::spacer())
                    .when(tab == "yours", |d| {
                        d.child(widgets::btn(
                            "repo-kind",
                            format!(
                                "Type: {} ▾",
                                kinds
                                    .iter()
                                    .find(|k| k.0 == kind)
                                    .map(|k| k.1)
                                    .unwrap_or("All")
                            ),
                            Act::menu(
                                kinds
                                    .iter()
                                    .map(|(v, l)| {
                                        MenuEntry::check(
                                            *l,
                                            kind == *v,
                                            Act::choose("repos.kind", *v),
                                        )
                                    })
                                    .collect(),
                            ),
                        ))
                    })
                    .child(widgets::btn(
                        "repo-sort",
                        format!(
                            "Sort: {} ▾",
                            sorts
                                .iter()
                                .find(|s| s.0 == sort)
                                .map(|s| s.1)
                                .unwrap_or("最后推送")
                        ),
                        Act::menu(
                            sorts
                                .iter()
                                .map(|(v, l)| {
                                    MenuEntry::check(*l, sort == *v, Act::choose("repos.sort", *v))
                                })
                                .collect(),
                        ),
                    )),
            )
            .child(body)
            .into_any_element()
    }
}
