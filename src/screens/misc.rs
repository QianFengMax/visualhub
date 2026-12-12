//! Codespaces and packages.

use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, RepoTab, Req, Route};
use crate::json::{enc, Json as _};
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::widgets;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::json;

const PACKAGE_TYPES: [(&str, &str); 6] = [
    ("container", "Containers"),
    ("Npm", "Npm"),
    ("maven", "Maven"),
    ("rubygems", "RubyGems"),
    ("nuget", "NuGet"),
    ("docker", "Docker（旧版）"),
];

impl Hub {
    pub fn codespaces(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let create = FormSpec::new("创建代码空间")
            .submit("创建代码空间")
            .field(Field::text("repo", "仓库（owner/name）").required())
            .field(Field::text("ref", "Branch").hint("留空表示默认分支。"))
            .field(
                Field::text("machine", "机器类型")
                    .hint("例如 basicLinux32gb、standardLinux32gb；留空表示默认。"),
            )
            .field(
                Field::text("location", "Region")
                    .hint("EastUs、WestUs2、WestEurope、SoutheastAsia；留空表示最近。"),
            )
            .build_with(|v| {
                let mut body = json!({});
                for key in ["ref", "machine", "location"] {
                    if !v.s(key).trim().is_empty() {
                        body[key] = json!(v.s(key).trim());
                    }
                }
                Ok(
                    Req::rest("POST", format!("/repos/{}/codespaces", v.s("repo").trim()))
                        .body(body)
                        .ok("代码空间创建中")
                        .inval("/user/codespaces")
                        .then(|_, value, cx| cx.open_url(&value.s("web_url")))
                        .act(),
                )
            })
            .act();
        let spec = ListSpec::new("/user/codespaces", |c| {
            let name = c.s("name");
            let base = format!("/user/codespaces/{name}");
            let state = c.s("state");
            let running = state == "Available";
            let mut row = Row::new(if c.s("display_name").is_empty() {
                name.clone()
            } else {
                c.s("display_name")
            })
            .icon(
                "codespace",
                if running {
                    widgets::green()
                } else {
                    widgets::gray()
                },
            )
            .meta(format!(
                "{}  ·  {}  ·  {}  ·  {}  ·  last used {}",
                c.s("repository.full_name"),
                c.s("git_status.ref"),
                state,
                c.s("machine.display_name"),
                time::ago(&c.s("last_used_at"))
            ))
            .open(Act::Url(c.s("web_url")))
            .action("在浏览器中打开", Act::Url(c.s("web_url")))
            .action(
                "在 VS Code 中打开",
                Act::Url(format!(
                    "vscode://github.codespaces/connect?name={}",
                    enc(&name)
                )),
            );
            row = if running {
                row.action(
                    "Stop",
                    Req::rest("POST", format!("{base}/stop"))
                        .ok("正在停止代码空间")
                        .inval("/user/codespaces")
                        .act(),
                )
            } else {
                row.action(
                    "Start",
                    Req::rest("POST", format!("{base}/start"))
                        .ok("正在启动代码空间")
                        .inval("/user/codespaces")
                        .act(),
                )
            };
            row.action(
                "Rename…",
                FormSpec::new("重命名代码空间")
                    .field(
                        Field::text("display_name", "Name")
                            .value(c.s("display_name"))
                            .required(),
                    )
                    .rest("PATCH", base.clone())
                    .ok("Renamed")
                    .inval("/user/codespaces")
                    .act(),
            )
            .action(
                "更改机器类型…",
                FormSpec::new("更改机器类型")
                    .field(
                        Field::text("machine", "机器类型")
                            .value(c.s("machine.name"))
                            .required(),
                    )
                    .rest("PATCH", base.clone())
                    .ok("机器类型将在下次启动时更改")
                    .inval("/user/codespaces")
                    .act(),
            )
            .action(
                "将更改导出到分支",
                Req::rest("POST", format!("{base}/exports"))
                    .ok("导出已开始")
                    .act(),
            )
            .action(
                "Repository",
                Act::Go(Route::Repo {
                    repo: c.s("repository.full_name"),
                    tab: RepoTab::Code,
                }),
            )
            .danger(
                "Delete",
                Req::rest("DELETE", base)
                    .ok("代码空间已删除")
                    .inval("/user/codespaces")
                    .act()
                    .confirm(
                        "删除此代码空间？",
                        "其中未推送的更改将丢失。",
                        "Delete",
                    ),
            )
        })
        .items("codespaces")
        .empty("你还没有任何代码空间。");
        let list = self.list(&spec, cx);
        let secrets = ListSpec::new("/user/codespaces/secrets", |s| {
            let name = s.s("name");
            Row::new(name.clone())
                .icon("lock", widgets::gray())
                .meta(format!(
                    "{} 个仓库  ·  更新于 {}",
                    s.s("visibility"),
                    time::ago(&s.s("updated_at"))
                ))
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("/user/codespaces/secrets/{name}"))
                        .ok("密钥已删除")
                        .inval("/user/codespaces/secrets")
                        .act(),
                )
        })
        .items("secrets")
        .empty("没有代码空间密钥。");
        let secrets = self.list(&secrets, cx);
        widgets::page()
            .child(
                widgets::row()
                    .child(widgets::title("Codespaces"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("new-codespace", "新建代码空间", create)),
            )
            .child(list)
            .child(widgets::h2("代码空间密钥"))
            .child(secrets)
            .into_any_element()
    }

    pub fn packages(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.package_list("/user/packages", cx);
        widgets::page()
            .child(widgets::title("Packages"))
            .child(list)
            .into_any_element()
    }

    /// Packages under `base` (`/user/packages` or `/orgs/{org}/packages`),
    /// by type, with their versions.
    pub fn package_list(&mut self, base: &str, cx: &mut Context<Self>) -> AnyElement {
        let type_key = format!("packages.type:{base}");
        let kind = self.choice(&type_key, "container");
        let open_key = format!("packages.open:{base}");
        let open = self.choice(&open_key, "");
        let b = base.to_string();
        let k = kind.clone();
        let ok = open_key.clone();
        let spec = ListSpec::new(format!("{base}?package_type={kind}"), move |p| {
            let name = p.s("name");
            let path = format!("{b}/{k}/{}", enc(&name));
            let mut row = Row::new(name.clone())
                .icon("package", widgets::gray())
                .meta(format!(
                    "{}  ·  {} versions  ·  updated {}{}",
                    p.s("visibility"),
                    p.i("version_count"),
                    time::ago(&p.s("updated_at")),
                    if p.has("repository") {
                        format!("  ·  {}", p.s("repository.full_name"))
                    } else {
                        String::new()
                    }
                ))
                .open(Act::choose(ok.clone(), name.clone()))
                .action("显示版本", Act::choose(ok.clone(), name.clone()))
                .action("在 GitHub 打开", Act::Url(p.s("html_url")));
            if p.has("repository") {
                row = row.action(
                    "Repository",
                    Act::Go(Route::Repo {
                        repo: p.s("repository.full_name"),
                        tab: RepoTab::Code,
                    }),
                );
            }
            row.danger(
                "删除包",
                Req::rest("DELETE", path).ok("软件包已删除").inval(b.clone()).act().confirm(
                    format!("删除 {name}？"),
                    "它的所有版本都会被删除。你可以在 30 天内于 GitHub 上恢复它。",
                    "Delete",
                ),
            )
        })
        .empty("没有此类型的包。");
        let list = self.list(&spec, cx);
        let mut col = widgets::col()
            .gap_3()
            .child(widgets::chips(
                PACKAGE_TYPES
                    .iter()
                    .map(|(v, l)| (l.to_string(), kind == *v, Act::choose(&type_key, *v)))
                    .collect(),
            ))
            .child(list);
        if !open.is_empty() {
            let path = format!("{base}/{kind}/{}/versions", enc(&open));
            let p2 = path.clone();
            let versions = ListSpec::new(path.clone(), move |v| {
                let tags: Vec<String> = v
                    .list("metadata.container.tags")
                    .iter()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect();
                Row::new(v.s("name"))
                    .icon("tag", widgets::gray())
                    .meta(format!(
                        "{}  ·  {}",
                        if tags.is_empty() {
                            "untagged".to_string()
                        } else {
                            tags.join(", ")
                        },
                        time::ago(&v.s("updated_at"))
                    ))
                    .open(Act::Url(v.s("html_url")))
                    .danger(
                        "删除版本",
                        Req::rest("DELETE", format!("{p2}/{}", v.i("id")))
                            .ok("版本已删除")
                            .inval(p2.clone())
                            .act()
                            .confirm(
                                "删除此版本？",
                                "可以在 30 天内于 GitHub 上恢复。",
                                "Delete",
                            ),
                    )
            })
            .empty("没有版本。");
            let versions = self.list(&versions, cx);
            col = col
                .child(
                    widgets::row()
                        .child(widgets::h2(format!("{open} 的版本")))
                        .child(widgets::spacer())
                        .child(widgets::btn(
                            "close-versions",
                            "Close",
                            Act::choose(&open_key, ""),
                        )),
                )
                .child(versions);
        }
        col.into_any_element()
    }
}
