//! Releases: the list, one release with its notes and assets, and the
//! form that drafts, publishes or edits one.

use super::common::{reactions_bar, shown_name};
use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, RepoTab, Req, Route};
use crate::json::{self, Json as _};
use crate::ready;
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::widgets;
use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::{json, Value};

/// Draft a release (`existing` = None) or edit one.
pub fn release_form(repo: &str, existing: Option<&Value>, tag: &str) -> Act {
    let editing = existing.is_some();
    let v = existing.cloned().unwrap_or(Value::Null);
    let target_repo = repo.to_string();
    let mut form = FormSpec::new(if editing {
        "编辑发布"
    } else {
        "起草新发布"
    })
    .submit(if editing {
        "更新发布"
    } else {
        "发布版本"
    })
    .width(680.0)
    .field(
        Field::text("tag_name", "Tag")
            .value(if editing {
                v.s("tag_name")
            } else {
                tag.to_string()
            })
            .required()
            .hint("已有标签，或发布时新建的标签。"),
    )
    .field(
        Field::text("target_commitish", "Target")
            .value(v.s("target_commitish"))
            .hint("新标签所用的分支或提交。留空则使用默认分支。"),
    )
    .field(Field::text("name", "发布标题").value(v.s("name")))
    .field(
        Field::multiline("body", "发布说明")
            .value(v.s("body"))
            .keep_empty(),
    );
    // GitLab releases have no drafts, pre-releases or "latest" to choose.
    if !crate::forge::is_gitlab() {
        form = form
            .field(Field::bool("draft", "保存为草稿", v.b("draft")))
            .field(Field::bool(
                "预发布",
                "设为预发布",
                v.b("prerelease"),
            ))
            .field(Field::choice(
                "make_latest",
                "标记为最新",
                &[("true", "Yes"), ("false", "No"), ("legacy", "按日期")],
            ));
    }
    if !editing && !crate::forge::is_gitlab() {
        form = form.field(Field::bool(
            "generate_release_notes",
            "从拉取请求生成发布说明",
            true,
        ));
    }
    let (method, path) = if editing {
        ("PATCH", format!("/repos/{repo}/releases/{}", v.i("id")))
    } else {
        ("POST", format!("/repos/{repo}/releases"))
    };
    form.rest(method, path)
        .ok(if editing {
            "发布已更新"
        } else {
            "版本已发布"
        })
        .inval(format!("/repos/{repo}/releases"))
        .then(move |hub, value, cx| {
            hub.go(
                Route::Release {
                    repo: target_repo.clone(),
                    id: value.i("id") as u64,
                },
                cx,
            )
        })
        .act()
}

impl Hub {
    pub fn repo_releases(
        &mut self,
        repo: &str,
        _default_branch: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let repo_s = repo.to_string();
        let latest = self
            .fetch(&format!("/repos/{repo}/releases/latest"), cx)
            .ready()
            .map(|v| v.i("id"));
        let spec = ListSpec::new(format!("/repos/{repo}/releases"), move |r| {
            let id = r.i("id");
            let mut row = Row::new(if r.s("name").is_empty() {
                r.s("tag_name")
            } else {
                r.s("name")
            })
            .icon("tag", widgets::green())
            .meta(format!(
                "{}  ·  {} {}  ·  {} assets",
                r.s("tag_name"),
                if r.b("draft") { "drafted" } else { "published" },
                time::ago(&if r.b("draft") {
                    r.s("created_at")
                } else {
                    r.s("published_at")
                }),
                r.list("assets").len()
            ))
            .body(summary_line(&r.s("body")))
            .avatar(r.s("author.avatar_url"))
            .open(Act::Go(Route::Release {
                repo: repo_s.clone(),
                id: id as u64,
            }))
            .action("Edit", release_form(&repo_s, Some(r), ""))
            .danger(
                "Delete",
                Req::rest("DELETE", format!("/repos/{repo_s}/releases/{id}"))
                    .ok("发布已删除")
                    .inval(format!("/repos/{repo_s}/releases"))
                    .act()
                    .confirm(
                        "删除此发布？",
                        "标签会保留；发布说明和已上传附件将被移除。",
                        "Delete",
                    ),
            );
            if Some(id) == latest {
                row = row.tag("Latest", widgets::green());
            }
            if r.b("prerelease") {
                row = row.tag("Pre-release", widgets::yellow());
            }
            if r.b("draft") {
                row = row.tag("Draft", widgets::gray());
            }
            row
        })
        .empty("此处暂无发布。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::h2("Releases"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn(
                        "new-release",
                        "起草新发布",
                        release_form(repo, None, ""),
                    )),
            )
            .child(list)
            .into_any_element()
    }

    pub fn release(&mut self, repo: &str, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("/repos/{repo}/releases/{id}");
        let r = ready!(self.fetch(&path, cx));
        let notes = self.markdown(&format!("release-{id}"), &r.s("body"), cx);
        let avatar = self.avatar_of(r.at("author"), 20.0, cx);
        let me = self.login();
        let repo_s = repo.to_string();
        let assets = ListSpec::new(format!("{path}/assets"), move |a| {
            Row::new(a.s("name"))
                .icon("package", widgets::gray())
                .meta(format!(
                    "{}  ·  {} downloads  ·  {}",
                    json::bytes(a.i("size")),
                    a.i("download_count"),
                    time::ago(&a.s("updated_at"))
                ))
                .open(Act::Url(a.s("browser_download_url")))
                .action("Download", Act::Url(a.s("browser_download_url")))
                .action("复制链接", Act::Copy(a.s("browser_download_url")))
                .danger(
                    "Delete",
                    Req::rest(
                        "DELETE",
                        format!("/repos/{repo_s}/releases/assets/{}", a.i("id")),
                    )
                    .ok("附件已删除")
                    .inval(format!("/repos/{repo_s}/releases/{id}"))
                    .act()
                    .confirm(
                        "删除此附件？",
                        "该文件将不再可下载。",
                        "Delete",
                    ),
                )
        })
        .unpaged()
        .empty("暂无上传的附件。");
        let assets = self.list(&assets, cx);
        let repo_back = repo.to_string();
        let tag = r.s("tag_name");
        let gitlab = crate::forge::is_gitlab();
        let archive = |format: &str| {
            let web = crate::forge::web();
            if gitlab {
                let name = crate::forge::split_repo(repo).1;
                format!("{web}/{repo}/-/archive/{tag}/{name}-{tag}.{format}")
            } else {
                format!("{web}/{repo}/archive/refs/tags/{tag}.{format}")
            }
        };
        widgets::page()
            .child(
                widgets::row()
                    .child(widgets::title(if r.s("name").is_empty() {
                        tag.clone()
                    } else {
                        r.s("name")
                    }))
                    .when(r.b("prerelease"), |d| {
                        d.child(widgets::tag("Pre-release", widgets::yellow()))
                    })
                    .when(r.b("draft"), |d| {
                        d.child(widgets::tag("Draft", widgets::gray()))
                    })
                    .child(widgets::spacer())
                    .child(widgets::btn(
                        "edit-release",
                        "Edit",
                        release_form(repo, Some(&r), ""),
                    ))
                    .when(r.b("draft"), |d| {
                        d.child(widgets::go_btn(
                            "发布",
                            "Publish",
                            Req::rest("PATCH", path.clone())
                                .body(json!({ "draft": false }))
                                .ok("版本已发布")
                                .inval(format!("/repos/{repo}/releases"))
                                .act(),
                        ))
                    })
                    .child(widgets::danger(
                        "delete-release",
                        "Delete",
                        Req::rest("DELETE", path.clone())
                            .ok("发布已删除")
                            .inval(format!("/repos/{repo}/releases"))
                            .then(move |hub, _, cx| {
                                hub.go(
                                    Route::Repo {
                                        repo: repo_back.clone(),
                                        tab: RepoTab::Releases,
                                    },
                                    cx,
                                )
                            })
                            .act()
                            .confirm(
                                "删除此发布？",
                                "标签会保留；说明和附件将被移除。",
                                "Delete",
                            ),
                    )),
            )
            .child(
                widgets::row()
                    .child(avatar)
                    .child(widgets::h3(shown_name(r.at("author"))))
                    .child(widgets::dim(format!(
                        "发布了 {}",
                        time::ago(&r.s("published_at"))
                    )))
                    .child(widgets::tag(tag.clone(), widgets::gray()))
                    .child(widgets::dim(format!("目标 {}", r.s("target_commitish")))),
            )
            .child(widgets::card().p_6().child(notes))
            .when(!gitlab, |d| {
                d.child(reactions_bar(
                    "发布",
                    r.at("reactions"),
                    &format!("{path}/reactions"),
                    &me,
                    &path,
                ))
            })
            .child(widgets::h2("Assets"))
            .child(assets)
            .child(
                widgets::row()
                    .child(widgets::btn(
                        "zip",
                        "源代码（zip）",
                        Act::Url(archive("zip")),
                    ))
                    .child(widgets::btn(
                        "tar",
                        "源代码（tar.gz）",
                        Act::Url(archive("tar.gz")),
                    ))
                    .child(widgets::btn(
                        "release-tree",
                        "在此标签处浏览文件",
                        Act::Go(Route::Tree {
                            repo: repo.to_string(),
                            git_ref: tag,
                            path: String::new(),
                            file: false,
                        }),
                    )),
            )
            .child(div().h(px(8.0)))
            .into_any_element()
    }
}

/// The first line of release notes worth showing in a list, with its
/// Markdown dressing (headings, bullets, emphasis, code) taken off.
fn summary_line(body: &str) -> String {
    let line = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("<!--"))
        .unwrap_or("");
    let line = line.trim_start_matches(['#', '>', '-', '*', '+', ' ']);
    line.replace("**", "").replace("__", "").replace('`', "")
}
