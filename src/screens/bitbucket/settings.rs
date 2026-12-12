//! A Bitbucket repository's settings: details and visibility, who has
//! access, branch restrictions, webhooks, deploy keys, and Pipelines with
//! its variables.

use super::repo_api;
use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, Req, Route};
use crate::json::{enc, Json as _};
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::ui::palette;
use crate::widgets::{self, rgb};
use gpui::{div, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::{json, Value};

const PERMISSIONS: [(&str, &str); 3] = [("read", "Read"), ("write", "Write"), ("admin", "Admin")];

/// The kinds of branch restriction, as Bitbucket names them.
const RESTRICTIONS: [(&str, &str); 8] = [
    ("push", "仅部分人员可推送"),
    ("force", "禁止强制推送"),
    ("delete", "禁止删除"),
    ("restrict_merges", "仅部分人员可合并"),
    ("require_approvals_to_merge", "合并所需批准数"),
    (
        "require_passing_builds_to_merge",
        "合并所需构建通过数",
    ),
    (
        "require_no_changes_requested",
        "无人请求更改方可合并",
    ),
    ("require_tasks_to_be_completed", "任务完成方可合并"),
];

fn restriction_name(kind: &str) -> String {
    RESTRICTIONS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| kind.replace('_', " "))
}

/// The events a new webhook hears unless told otherwise.
const HOOK_EVENTS: &str = "repo:push, pullrequest:created, pullrequest:updated, pullrequest:fulfilled, pullrequest:rejected, pullrequest:comment_created";

impl Hub {
    pub fn bb_repo_settings(
        &mut self,
        repo: &str,
        info: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view_key = format!("settings.view:{repo}");
        let view = self.choice(&view_key, "general");
        let names = [
            ("general", "General"),
            ("access", "Access"),
            ("branches", "分支限制"),
            ("hooks", "Webhooks"),
            ("keys", "部署密钥"),
            ("pipelines", "Pipelines"),
        ];
        let chips = widgets::chips(
            names
                .iter()
                .map(|(v, l)| (l.to_string(), view == *v, Act::choose(&view_key, *v)))
                .collect(),
        );
        let api = repo_api(repo);
        let body = match view.as_str() {
            "access" => self.bb_access(&api, cx),
            "branches" => self.bb_restrictions(&api, cx),
            "hooks" => self.bb_hooks(&api, cx),
            "keys" => self.bb_deploy_keys(&api, cx),
            "pipelines" => self.bb_pipeline_settings(&api, cx),
            _ => self.bb_general(repo, info),
        };
        widgets::col()
            .gap_3()
            .child(chips)
            .child(body)
            .into_any_element()
    }

    fn bb_general(&mut self, repo: &str, info: &Value) -> AnyElement {
        let p = palette();
        let api = repo_api(repo);
        let edit = FormSpec::new("仓库详情")
            .width(640.0)
            .field(
                Field::text("description", "Description")
                    .value(info.s("description"))
                    .keep_empty(),
            )
            .field(
                Field::text("website", "Website")
                    .value(info.s("homepage"))
                    .keep_empty(),
            )
            .field(Field::bool("is_private", "Private", info.b("private")))
            .field(
                Field::choice(
                    "fork_policy",
                    "Forking",
                    &[
                        ("allow_forks", "允许复刻"),
                        ("no_public_forks", "仅私有复刻"),
                        ("no_forks", "禁止复刻"),
                    ],
                )
                .value(info.s("fork_policy")),
            )
            .field(Field::text("mainbranch", "主分支").value(info.s("default_branch")))
            .rest("PUT", api.clone())
            .map(|mut body, v| {
                let branch = v.s("mainbranch").trim().to_string();
                if let Some(map) = body.as_object_mut() {
                    map.remove("mainbranch");
                    if !branch.is_empty() {
                        map.insert("mainbranch".into(), json!({ "name": branch }));
                    }
                }
                body
            })
            .ok("设置已保存")
            .inval(api.clone())
            .inval(format!("/repos/{repo}"))
            .act();
        let rename = FormSpec::new("重命名仓库")
            .danger()
            .note("地址会随名称改变；克隆需更新其远程地址。")
            .field(Field::text("name", "Name").value(info.s("name")).required())
            .rest("PUT", api.clone())
            .ok("仓库已重命名")
            .then(|hub, value, cx| {
                hub.go(
                    Route::Repo {
                        repo: value.s("full_name"),
                        tab: crate::hub::RepoTab::Settings,
                    },
                    cx,
                )
            })
            .act();
        let delete = FormSpec::new(format!("删除 {repo}"))
            .submit("删除仓库")
            .danger()
            .note("这将删除该仓库及其拉取请求、流水线和下载内容。")
            .field(Field::text("confirm", format!("输入“{repo}”以确认").as_str()).required())
            .build_with({
                let (repo, api) = (repo.to_string(), api.clone());
                move |v| {
                    if v.s("confirm").trim() != repo {
                        return Err("名称不匹配。".into());
                    }
                    Ok(Req::rest("DELETE", api.clone())
                        .ok("仓库已删除")
                        .inval("/user/repos")
                        .then(|hub, _, cx| hub.go(Route::Repos, cx))
                        .act())
                }
            })
            .act();
        let row = |title: &str, text: &str, button: AnyElement| {
            widgets::row()
                .p_4()
                .border_b_1()
                .border_color(rgb(p.divider))
                .child(
                    widgets::col()
                        .gap_0()
                        .flex_1()
                        .child(widgets::h3(title.to_string()))
                        .child(widgets::dim(text.to_string())),
                )
                .child(button)
        };
        widgets::col()
            .gap_4()
            .child(
                widgets::card()
                    .p_4()
                    .gap_2()
                    .child(widgets::h2("General"))
                    .child(widgets::dim(format!(
                        "{}  ·  {}  ·  project {}",
                        info.s("full_name"),
                        info.s("visibility"),
                        info.s("project.name")
                    )))
                    .child(div().child(widgets::primary(
                        "bb-edit-settings",
                        "编辑设置",
                        edit,
                    ))),
            )
            .child(widgets::h2("危险区域"))
            .child(
                widgets::card()
                    .border_color(rgb(widgets::red()))
                    .child(row(
                        "Rename",
                        "修改仓库名称，其地址也会随之改变。",
                        widgets::danger("bb-rename", "Rename…", rename).into_any_element(),
                    ))
                    .child(row(
                        "删除此仓库",
                        "此操作不可撤销。",
                        widgets::danger("bb-delete", "Delete…", delete).into_any_element(),
                    )),
            )
            .into_any_element()
    }

    /// People and groups with access, and changing it.
    fn bb_access(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let users = format!("{api}/permissions-config/users");
        let u = users.clone();
        let spec = ListSpec::new(users.clone(), move |entry| {
            let who = entry.at("user");
            let name = who.s("display_name");
            let path = format!("{u}/{}", enc(&who.s("account_id")));
            Row::new(name.clone())
                .avatar(who.s("links.avatar.href"))
                .meta(format!("{} 权限", entry.s("permission")))
                .action(
                    "更改权限…",
                    FormSpec::new(format!("{name} 的访问权限"))
                        .field(
                            Field::choice("permission", "Permission", &PERMISSIONS)
                                .value(entry.s("permission")),
                        )
                        .rest("PUT", path.clone())
                        .ok("权限已更改")
                        .inval(u.clone())
                        .act(),
                )
                .danger(
                    "Remove",
                    Req::rest("DELETE", path)
                        .ok("已移除访问权限")
                        .inval(u.clone())
                        .act()
                        .confirm(
                            format!("移除 {name}？"),
                            "他们将保留工作区和用户组赋予的访问权限。",
                            "Remove",
                        ),
                )
        })
        .empty("无人被直接授予访问权限。");
        let groups = format!("{api}/permissions-config/groups");
        let g = groups.clone();
        let group_spec = ListSpec::new(groups, move |entry| {
            let name = entry.s("group.name");
            Row::new(name.clone())
                .icon("people", widgets::gray())
                .meta(format!("{} 权限", entry.s("permission")))
                .danger(
                    "Remove",
                    Req::rest("DELETE", format!("{g}/{}", enc(&entry.s("group.slug"))))
                        .ok("用户组已移除")
                        .inval(g.clone())
                        .act(),
                )
        })
        .empty("没有用户组拥有访问权限。");
        let add = FormSpec::new("授予某人访问权限")
            .submit("授予访问权限")
            .field(
                Field::text("account", "账户 ID")
                    .required()
                    .hint("其 Atlassian 账户 ID，取自其个人资料地址。"),
            )
            .field(Field::choice("permission", "Permission", &PERMISSIONS).value("write"))
            .build_with(move |v| {
                Ok(
                    Req::rest("PUT", format!("{users}/{}", enc(v.s("account").trim())))
                        .body(json!({ "permission": v.s("permission") }))
                        .ok("已授予访问权限")
                        .inval(users.clone())
                        .act(),
                )
            })
            .act();
        let people = self.list(&spec, cx);
        let groups = self.list(&group_spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::h3("People"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("bb-add-access", "授予访问权限", add)),
            )
            .child(people)
            .child(widgets::h3("Groups"))
            .child(groups)
            .into_any_element()
    }

    fn bb_restrictions(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("{api}/branch-restrictions");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |r| {
            let pattern = if r.s("branch_match_kind") == "branching_model" {
                format!("{} 个分支", r.s("branch_type").replace('_', " "))
            } else {
                r.s("pattern")
            };
            let value = if r.i("value") > 0 {
                format!("  ·  {}", r.i("value"))
            } else {
                String::new()
            };
            Row::new(restriction_name(&r.s("kind")))
                .icon("shield", widgets::gray())
                .meta(format!("{pattern}{value}"))
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("{b}/{}", r.i("id")))
                        .ok("限制已删除")
                        .inval(b.clone())
                        .act(),
                )
        })
        .empty("没有分支限制。");
        let add = FormSpec::new("添加分支限制")
            .submit("添加限制")
            .field(Field::choice("kind", "Restriction", &RESTRICTIONS).value("force"))
            .field(
                Field::text("pattern", "Branches")
                    .value("main")
                    .required()
                    .hint("分支名称或通配符，例如 release/*。"),
            )
            .field(
                Field::number("value", "数量")
                    .hint("对批准和构建通过：需要多少个。"),
            )
            .rest("POST", base.clone())
            .map(|_, v| {
                let mut body = json!({
                    "kind": v.s("kind"),
                    "branch_match_kind": "glob",
                    "pattern": v.s("pattern").trim(),
                });
                if let Ok(n) = v.s("value").trim().parse::<i64>() {
                    body["value"] = json!(n);
                }
                body
            })
            .ok("限制已添加")
            .inval(base)
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn(
                        "bb-add-restriction",
                        "添加限制",
                        add,
                    )),
            )
            .child(list)
            .into_any_element()
    }

    fn bb_hooks(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("{api}/hooks");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |h| {
            let path = format!("{b}/{}", enc(&h.s("uuid")));
            let active = h.b("active");
            let events: Vec<String> = h.list("events").iter().map(|e| e.s("")).collect();
            Row::new(if h.s("description").is_empty() {
                h.s("url")
            } else {
                h.s("description")
            })
            .icon(
                "Webhook",
                if active {
                    widgets::green()
                } else {
                    widgets::gray()
                },
            )
            .meta(format!("{}  ·  {}", h.s("url"), events.join(", ")))
            .action(
                if active { "Deactivate" } else { "Activate" },
                Req::rest("PUT", path.clone())
                    .body(json!({ "active": !active, "url": h.s("url"), "description": h.s("description"), "events": events }))
                    .ok("Webhook 已更新")
                    .inval(b.clone())
                    .act(),
            )
            .danger(
                "Delete",
                Req::rest("DELETE", path)
                    .ok("Webhook 已删除")
                    .inval(b.clone())
                    .act()
                    .confirm("删除此 Webhook？", "它将不再接收此仓库的事件。", "Delete"),
            )
        })
        .empty("暂无 Webhook。");
        let add = FormSpec::new("添加 Webhook")
            .submit("添加 Webhook")
            .field(Field::text("description", "Title").required())
            .field(Field::text("URL", "URL").required())
            .field(
                Field::list("events", "Events")
                    .value(HOOK_EVENTS)
                    .required(),
            )
            .field(Field::bool("active", "Active", true))
            .rest("POST", base.clone())
            .ok("Webhook 已添加")
            .inval(base)
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("bb-add-hook", "添加 Webhook", add)),
            )
            .child(list)
            .into_any_element()
    }

    fn bb_deploy_keys(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("{api}/deploy-keys");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |k| {
            Row::new(k.s("label"))
                .icon("key", widgets::gray())
                .meta(format!(
                    "read-only  ·  added {}  ·  {}",
                    time::ago(&k.s("created_on")),
                    crate::json::clip(&k.s("key"), 48)
                ))
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("{b}/{}", k.i("id")))
                        .ok("部署密钥已删除")
                        .inval(b.clone())
                        .act()
                        .confirm(
                            "删除此部署密钥？",
                            "使用它的任何对象将失去访问权限。",
                            "Delete",
                        ),
                )
        })
        .empty("暂无部署密钥。");
        let add = FormSpec::new("添加部署密钥")
            .submit("添加密钥")
            .field(Field::text("label", "Label").required())
            .field(Field::multiline("key", "Key").required())
            .rest("POST", base.clone())
            .ok("部署密钥已添加")
            .inval(base)
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("bb-add-key", "添加部署密钥", add)),
            )
            .child(list)
            .into_any_element()
    }

    /// Pipelines on or off, and the variables its steps get.
    fn bb_pipeline_settings(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let config_path = format!("{api}/pipelines_config");
        let enabled = self.fetch(&config_path, cx).ready().map(|v| v.b("enabled"));
        let toggle = Req::rest("PUT", config_path.clone())
            .body(json!({ "enabled": !enabled.unwrap_or(false) }))
            .ok(if enabled == Some(true) {
                "流水线已关闭"
            } else {
                "流水线已开启"
            })
            .inval(config_path)
            .act();
        let base = format!("{api}/pipelines_config/variables");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |v| {
            let secured = v.b("secured");
            Row::new(v.s("key"))
                .icon(if secured { "lock" } else { "code" }, widgets::gray())
                .meta(if secured {
                    "secured".to_string()
                } else {
                    crate::json::clip(&v.s("value"), 60)
                })
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("{b}/{}", enc(&v.s("uuid"))))
                        .ok("变量已删除")
                        .inval(b.clone())
                        .act(),
                )
        })
        .empty("没有仓库变量。");
        let add = FormSpec::new("添加变量")
            .submit("添加变量")
            .field(Field::text("key", "Name").required())
            .field(Field::multiline("value", "Value").required())
            .field(Field::bool(
                "安全",
                "加密：在日志和此处均隐藏",
                true,
            ))
            .rest("POST", base.clone())
            .ok("已添加变量")
            .inval(base)
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(widgets::card().child(widgets::setting_row(
                "Pipelines",
                "在推送和拉取请求时运行 bitbucket-pipelines.yml 中的步骤。",
                widgets::switch("bb-pipelines-on", enabled.unwrap_or(false), toggle),
                true,
            )))
            .child(
                widgets::row()
                    .child(widgets::h3("仓库变量"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("bb-add-variable", "添加变量", add)),
            )
            .child(list)
            .into_any_element()
    }
}
