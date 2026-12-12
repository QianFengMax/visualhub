//! A GitLab project's settings, and the members, invitations and CI/CD
//! variables that projects and groups both have.

use super::{project_api, role, ROLES};
use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, RepoTab, Req, Route};
use crate::json::{enc, Json as _};
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::ui::palette;
use crate::widgets::{self, rgb};
use gpui::{div, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::{json, Value};

/// Who may push or merge to a protected branch.
const BRANCH_ACCESS: [(&str, &str); 3] = [
    ("40", "Maintainers"),
    ("30", "开发者与维护者"),
    ("0", "无人"),
];

/// A role picker's value as a number for the body.
fn level(v: &crate::form::FormValues, key: &str) -> i64 {
    v.s(key).parse().unwrap_or(30)
}

impl Hub {
    /// A project's or group's direct members, and adding more: by login,
    /// or by email as an invitation.
    pub fn gl_members(&mut self, base: &str, manage: bool, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("{base}/members");
        let invite = {
            let base = base.to_string();
            FormSpec::new("添加成员")
                .submit("添加成员")
                .field(Field::text("who", "用户名或邮箱").required())
                .field(Field::choice("access_level", "Role", &ROLES).value("30"))
                .field(Field::text("expires_at", "访问到期").hint("YYYY-MM-DD，可选。"))
                .build_with(move |v| {
                    let (base, who, level, expires) = (
                        base.clone(),
                        v.s("who").trim().to_string(),
                        level(v, "access_level"),
                        v.s("expires_at").trim().to_string(),
                    );
                    let inval = format!("{base}/");
                    Ok(Req::custom(move |client| {
                        let mut body = json!({ "access_level": level });
                        if !expires.is_empty() {
                            body["expires_at"] = json!(expires);
                        }
                        if who.contains('@') {
                            body["email"] = json!(who);
                            return client.json(
                                "POST",
                                &format!("{base}/invitations"),
                                Some(&body),
                            );
                        }
                        let found = client.json(
                            "GET",
                            &format!(
                                "/api/v4/users?username={}",
                                enc(who.trim_start_matches('@'))
                            ),
                            None,
                        )?;
                        let id =
                            found.list("").first().map(|u| u.i("id")).ok_or_else(|| {
                                anyhow::anyhow!("没有名为 {who} 的 GitLab 用户。")
                            })?;
                        body["user_id"] = json!(id);
                        client.json("POST", &format!("{base}/members"), Some(&body))
                    })
                    .ok("已添加成员")
                    .inval(inval)
                    .act())
                })
                .act()
        };
        let b = base.to_string();
        let spec = ListSpec::new(path, move |m| {
            let id = m.i("id");
            let login = m.s("username");
            let member = format!("{b}/members/{id}");
            let mut row = Row::new(login.clone())
                .avatar(crate::forge::absolute(&m.s("avatar_url")))
                .meta(format!(
                    "{}  ·  {}{}",
                    role(m.i("access_level")),
                    m.s("name"),
                    if m.has("expires_at") {
                        format!("  ·  until {}", m.s("expires_at"))
                    } else {
                        String::new()
                    }
                ))
                .open(Act::Go(Route::User {
                    login: login.clone(),
                }));
            if manage {
                row = row
                    .action(
                        "更改角色…",
                        FormSpec::new(format!("{login} 的角色"))
                            .field(
                                Field::choice("access_level", "Role", &ROLES)
                                    .value(m.i("access_level").to_string()),
                            )
                            .rest("PUT", member.clone())
                            .map(|_, v| json!({ "access_level": level(v, "access_level") }))
                            .ok("角色已更改")
                            .inval(format!("{b}/members"))
                            .act(),
                    )
                    .danger(
                        "Remove",
                        Req::rest("DELETE", member)
                            .ok("已移除成员")
                            .inval(format!("{b}/members"))
                            .act()
                            .confirm(
                                format!("移除 {login}？"),
                                "其将失去此成员身份带来的访问权限。",
                                "Remove",
                            ),
                    );
            }
            row
        })
        .empty("无直接成员。");
        let list = self.list(&spec, cx);
        let mut col = widgets::col().gap_3();
        if manage {
            col = col.child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("gl-add-member", "添加成员", invite)),
            );
        }
        col.child(list).into_any_element()
    }

    pub fn gl_invitations(&mut self, base: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("{base}/invitations");
        let p2 = path.clone();
        let spec = ListSpec::new(path, move |i| {
            let email = i.s("invite_email");
            Row::new(email.clone())
                .icon("mail", widgets::gray())
                .meta(format!(
                    "{}  ·  invited {} by {}",
                    role(i.i("access_level")),
                    time::ago(&i.s("created_at")),
                    i.s("created_by_name")
                ))
                .danger(
                    "Revoke",
                    Req::rest("DELETE", format!("{p2}/{}", enc(&email)))
                        .ok("邀请已撤销")
                        .inval(p2.clone())
                        .act(),
                )
        })
        .empty("暂无待处理的邀请。");
        self.list(&spec, cx)
    }

    /// CI/CD variables for a project or group: masked ones show no value.
    pub fn gl_variables(&mut self, base: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("{base}/variables");
        let fields = |v: &Value| {
            vec![
                Field::multiline("value", "Value")
                    .value(if v.b("masked") {
                        String::new()
                    } else {
                        v.s("value")
                    })
                    .required(),
                Field::bool(
                    "受保护",
                    "受保护：仅受保护分支和标签可用",
                    v.b("protected"),
                ),
                Field::bool("masked", "已掩码：任务日志中隐藏", v.b("masked")),
                Field::text("environment_scope", "Environments").value(
                    if v.s("environment_scope").is_empty() {
                        "*".to_string()
                    } else {
                        v.s("environment_scope")
                    },
                ),
            ]
        };
        let add = FormSpec::new("添加变量")
            .submit("添加变量")
            .field(
                Field::text("key", "Key")
                    .required()
                    .hint("字母、数字和下划线。"),
            )
            .fields(fields(&Value::Null))
            .rest("POST", path.clone())
            .ok("已添加变量")
            .inval(path.clone())
            .act();
        let p2 = path.clone();
        let spec = ListSpec::new(path.clone(), move |v| {
            let key = v.s("key");
            let at = format!(
                "{p2}/{}?filter[environment_scope]={}",
                enc(&key),
                enc(&v.s("environment_scope"))
            );
            let mut flags = Vec::new();
            if v.b("protected") {
                flags.push("protected");
            }
            if v.b("masked") {
                flags.push("masked");
            }
            Row::new(key.clone())
                .icon("code", widgets::gray())
                .meta(format!(
                    "{}  ·  {}{}",
                    v.s("environment_scope"),
                    if v.b("masked") {
                        "••••••".to_string()
                    } else {
                        crate::json::clip(&v.s("value"), 60)
                    },
                    if flags.is_empty() {
                        String::new()
                    } else {
                        format!("  ·  {}", flags.join(", "))
                    }
                ))
                .action(
                    "Edit…",
                    FormSpec::new(format!("编辑 {key}"))
                        .fields(fields(v))
                        .rest("PUT", at.clone())
                        .ok("变量已保存")
                        .inval(p2.clone())
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", at)
                        .ok("变量已删除")
                        .inval(p2.clone())
                        .act()
                        .confirm(format!("删除 {key}？"), "任务将不再获得它。", "Delete"),
                )
        })
        .empty("无 CI/CD 变量。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::faint("任务将其作为环境变量获取。"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("gl-add-var", "添加变量", add)),
            )
            .child(list)
            .into_any_element()
    }

    /// A project's Settings tab.
    pub fn gl_repo_settings(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let view_key = format!("settings.view:{repo}");
        let view = self.choice(&view_key, "general");
        let names = [
            ("general", "General"),
            ("members", "Members"),
            ("invitations", "Invitations"),
            ("branches", "受保护分支"),
            ("hooks", "Webhooks"),
            ("keys", "部署密钥"),
            ("variables", "CI/CD 变量"),
        ];
        let chips = widgets::chips(
            names
                .iter()
                .map(|(v, l)| (l.to_string(), view == *v, Act::choose(&view_key, *v)))
                .collect(),
        );
        let api = project_api(repo);
        let body = match view.as_str() {
            "members" => self.gl_members(&api, true, cx),
            "invitations" => self.gl_invitations(&api, cx),
            "branches" => self.gl_protected_branches(&api, cx),
            "hooks" => self.gl_hooks(&api, cx),
            "keys" => self.gl_deploy_keys(&api, cx),
            "variables" => self.gl_variables(&api, cx),
            _ => self.gl_general(repo, cx),
        };
        widgets::col()
            .gap_3()
            .child(chips)
            .child(body)
            .into_any_element()
    }

    fn gl_general(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let api = project_api(repo);
        let info = crate::ready!(self.fetch(&api, cx));
        let on = |key: &str| info.s(&format!("{key}_access_level")) != "disabled";
        let route_back = repo.to_string();
        let edit = FormSpec::new("项目设置")
            .width(640.0)
            .field(
                Field::text("name", "项目名称")
                    .value(info.s("name"))
                    .required(),
            )
            .field(
                Field::text("description", "Description")
                    .value(info.s("description"))
                    .keep_empty(),
            )
            .field(
                Field::list("topics", "Topics")
                    .value(
                        info.list("topics")
                            .iter()
                            .filter_map(|t| t.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .keep_empty(),
            )
            .field(Field::text("default_branch", "默认分支").value(info.s("default_branch")))
            .field(
                Field::choice(
                    "可见性",
                    "Visibility",
                    &[
                        ("private", "Private"),
                        ("internal", "Internal"),
                        ("public", "Public"),
                    ],
                )
                .value(info.s("visibility")),
            )
            .field(Field::bool("issues", "Issues", on("议题")))
            .field(Field::bool(
                "merge_requests",
                "合并请求",
                on("merge_requests"),
            ))
            .field(Field::bool("builds", "CI/CD", on("builds")))
            .field(Field::bool("Wiki", "Wiki", on("Wiki")))
            .field(
                Field::choice(
                    "merge_method",
                    "合并方式",
                    &[
                        ("merge", "合并提交"),
                        ("rebase_merge", "带半线性历史的合并提交"),
                        ("ff", "快进合并"),
                    ],
                )
                .value(info.s("merge_method")),
            )
            .field(
                Field::choice(
                    "squash_option",
                    "合并时压缩提交",
                    &[
                        ("never", "不允许"),
                        ("default_off", "Allow"),
                        ("default_on", "Encourage"),
                        ("always", "Require"),
                    ],
                )
                .value(info.s("squash_option")),
            )
            .field(Field::bool(
                "remove_source_branch_after_merge",
                "默认删除源分支",
                info.b("remove_source_branch_after_merge"),
            ))
            .field(Field::bool(
                "only_allow_merge_if_pipeline_succeeds",
                "流水线必须成功",
                info.b("only_allow_merge_if_pipeline_succeeds"),
            ))
            .field(Field::bool(
                "only_allow_merge_if_all_discussions_are_resolved",
                "所有讨论必须解决",
                info.b("only_allow_merge_if_all_discussions_are_resolved"),
            ))
            .rest("PUT", api.clone())
            .map(|mut body, v| {
                for key in ["issues", "merge_requests", "builds", "wiki"] {
                    if let Some(map) = body.as_object_mut() {
                        map.remove(key);
                        map.insert(
                            format!("{key}_access_level"),
                            json!(if v.b(key) { "enabled" } else { "disabled" }),
                        );
                    }
                }
                body
            })
            .ok("设置已保存")
            .inval(api.clone())
            .inval(format!("/repos/{repo}"))
            .act();
        let path_form = FormSpec::new("更改项目路径")
            .danger()
            .note("其地址将改变；旧地址链接会重定向，但克隆需更新远程地址。")
            .field(Field::text("path", "Path").value(info.s("path")).required())
            .rest("PUT", api.clone())
            .ok("路径已更改")
            .then(move |hub, value, cx| {
                hub.go(Route::Repo { repo: value.s("path_with_namespace"), tab: RepoTab::Settings }, cx);
            })
            .act();
        let transfer = FormSpec::new("转移项目")
            .submit("转移项目")
            .danger()
            .note("将此项目移至你可创建项目的其他组或用户。")
            .field(
                Field::text("namespace", "新命名空间")
                    .required()
                    .hint("组的路径，或你的用户名。"),
            )
            .rest("PUT", format!("{api}/transfer"))
            .ok("项目已转移")
            .then(|hub, value, cx| {
                hub.go(
                    Route::Repo {
                        repo: value.s("path_with_namespace"),
                        tab: RepoTab::Code,
                    },
                    cx,
                )
            })
            .act();
        let archived = info.b("archived");
        let archive = Req::rest(
            "POST",
            format!("{api}/{}", if archived { "unarchive" } else { "archive" }),
        )
        .ok(if archived {
            "项目已取消归档"
        } else {
            "项目已归档"
        })
        .inval(api.clone())
        .inval(format!("/repos/{repo}"))
        .act()
        .confirm(
            if archived {
                "取消归档此项目？"
            } else {
                "归档此项目？"
            },
            "归档项目为只读。",
            if archived { "Unarchive" } else { "Archive" },
        );
        let delete = FormSpec::new(format!("删除 {repo}"))
            .submit("删除项目")
            .danger()
            .note("这将删除该项目及其仓库、议题、合并请求、流水线和软件包。")
            .field(Field::text("confirm", format!("输入“{repo}”以确认").as_str()).required())
            .build_with({
                let (repo, api) = (route_back.clone(), api.clone());
                move |v| {
                    if v.s("confirm").trim() != repo {
                        return Err("路径不匹配。".into());
                    }
                    Ok(Req::rest("DELETE", api.clone()).ok("项目已计划删除").inval("/user/repos").then(|hub, _, cx| hub.go(Route::Repos, cx)).act())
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
                        "{}  ·  {} 可见性  ·  合并方式 {}",
                        info.s("path_with_namespace"),
                        info.s("visibility"),
                        info.s("merge_method").replace('_', " ")
                    )))
                    .child(div().child(widgets::primary(
                        "gl-edit-settings",
                        "编辑设置",
                        edit,
                    ))),
            )
            .child(widgets::h2("危险区域"))
            .child(
                widgets::card()
                    .border_color(rgb(widgets::red()))
                    .child(row(
                        "更改路径",
                        "更改项目地址。",
                        widgets::danger("gl-path", "更改路径", path_form).into_any_element(),
                    ))
                    .child(row(
                        "转移项目",
                        "将其移至其他组或用户。",
                        widgets::danger("gl-transfer", "Transfer", transfer).into_any_element(),
                    ))
                    .child(row(
                        if archived {
                            "取消归档项目"
                        } else {
                            "归档项目"
                        },
                        "归档项目为只读。",
                        widgets::danger(
                            "gl-archive",
                            if archived { "Unarchive" } else { "Archive" },
                            archive,
                        )
                        .into_any_element(),
                    ))
                    .child(row(
                        "删除项目",
                        "一旦删除，无法恢复。",
                        widgets::danger("gl-delete", "删除项目", delete).into_any_element(),
                    )),
            )
            .into_any_element()
    }

    fn gl_protected_branches(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("{api}/protected_branches");
        let add = FormSpec::new("保护分支")
            .submit("Protect")
            .field(
                Field::text("name", "Branch")
                    .required()
                    .hint("名称，或如 release/* 的通配符。"),
            )
            .field(Field::choice(
                "push_access_level",
                "允许推送",
                &BRANCH_ACCESS,
            ))
            .field(Field::choice(
                "merge_access_level",
                "允许合并",
                &BRANCH_ACCESS,
            ))
            .field(Field::bool("allow_force_push", "允许强制推送", false))
            .rest("POST", path.clone())
            .map(|_, v| {
                json!({
                    "name": v.s("name"),
                    "push_access_level": level(v, "push_access_level"),
                    "merge_access_level": level(v, "merge_access_level"),
                    "allow_force_push": v.b("allow_force_push"),
                })
            })
            .ok("分支已保护")
            .inval(path.clone())
            .act();
        let p2 = path.clone();
        let spec = ListSpec::new(path.clone(), move |b| {
            let name = b.s("name");
            let at = format!("{p2}/{}", enc(&name));
            let who = |key: &str| {
                b.list(key)
                    .iter()
                    .map(|l| l.s("access_level_description"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let force = b.b("allow_force_push");
            Row::new(name.clone())
                .icon("shield", widgets::yellow())
                .meta(format!(
                    "push: {}  ·  merge: {}{}",
                    who("push_access_levels"),
                    who("merge_access_levels"),
                    if force {
                        "  ·  允许强制推送"
                    } else {
                        ""
                    }
                ))
                .action(
                    if force {
                        "禁止强制推送"
                    } else {
                        "允许强制推送"
                    },
                    Req::rest("PATCH", at.clone())
                        .body(json!({ "allow_force_push": !force }))
                        .ok("保护已更新")
                        .inval(p2.clone())
                        .act(),
                )
                .danger(
                    "Unprotect",
                    Req::rest("DELETE", at)
                        .ok("分支已取消保护")
                        .inval(p2.clone())
                        .act()
                        .confirm(
                            format!("取消保护 {name}？"),
                            "任何有推送权限的人都可向其推送。",
                            "Unprotect",
                        ),
                )
        })
        .empty("无受保护分支。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("gl-protect", "保护分支", add)),
            )
            .child(list)
            .into_any_element()
    }

    fn gl_hooks(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        const EVENTS: [(&str, &str); 8] = [
            ("push_events", "Pushes"),
            ("tag_push_events", "Tags"),
            ("merge_requests_events", "合并请求"),
            ("issues_events", "Issues"),
            ("note_events", "Comments"),
            ("pipeline_events", "Pipelines"),
            ("job_events", "Jobs"),
            ("releases_events", "Releases"),
        ];
        let path = format!("{api}/hooks");
        let fields = |h: &Value| {
            let mut fields = vec![
                Field::text("url", "URL").value(h.s("url")).required(),
                Field::secret("token", "密钥令牌"),
            ];
            for (key, label) in EVENTS {
                fields.push(Field::bool(
                    key,
                    label,
                    if h.is_null() {
                        key == "push_events"
                    } else {
                        h.b(key)
                    },
                ));
            }
            fields.push(Field::bool(
                "enable_ssl_verification",
                "验证 SSL",
                h.is_null() || h.b("enable_ssl_verification"),
            ));
            fields
        };
        let add = FormSpec::new("添加 Webhook")
            .submit("添加 Webhook")
            .fields(fields(&Value::Null))
            .rest("POST", path.clone())
            .ok("Webhook 已添加")
            .inval(path.clone())
            .act();
        let p2 = path.clone();
        let spec = ListSpec::new(path.clone(), move |h| {
            let at = format!("{p2}/{}", h.i("id"));
            let on: Vec<&str> = EVENTS
                .iter()
                .filter(|(k, _)| h.b(k))
                .map(|(_, l)| *l)
                .collect();
            Row::new(h.s("url"))
                .icon("webhook", widgets::green())
                .meta(on.join(", "))
                .action(
                    "Edit…",
                    FormSpec::new("编辑 Webhook")
                        .fields(fields(h))
                        .rest("PUT", at.clone())
                        .ok("Webhook 已保存")
                        .inval(p2.clone())
                        .act(),
                )
                .action(
                    "测试推送",
                    Req::rest("POST", format!("{at}/test/push_events"))
                        .ok("测试已发送")
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", at)
                        .ok("Webhook 已删除")
                        .inval(p2.clone())
                        .act()
                        .confirm(
                            "删除 Webhook？",
                            "发往此 URL 的投递将停止。",
                            "Delete",
                        ),
                )
        })
        .empty("暂无 Webhook。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("gl-add-hook", "添加 Webhook", add)),
            )
            .child(list)
            .into_any_element()
    }

    fn gl_deploy_keys(&mut self, api: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("{api}/deploy_keys");
        let add = FormSpec::new("添加部署密钥")
            .submit("添加密钥")
            .field(Field::text("title", "Title").required())
            .field(Field::multiline("key", "公钥").required())
            .field(Field::bool("can_push", "允许推送", false))
            .rest("POST", path.clone())
            .ok("部署密钥已添加")
            .inval(path.clone())
            .act();
        let p2 = path.clone();
        let spec = ListSpec::new(path.clone(), move |k| {
            Row::new(k.s("title"))
                .icon("key", widgets::gray())
                .meta(format!(
                    "{}  ·  added {}  ·  {}",
                    if k.b("can_push") {
                        "read/write"
                    } else {
                        "read-only"
                    },
                    time::ago(&k.s("created_at")),
                    crate::json::clip(&k.s("key"), 40)
                ))
                .danger(
                    "Remove",
                    Req::rest("DELETE", format!("{p2}/{}", k.i("id")))
                        .ok("已移除部署密钥")
                        .inval(p2.clone())
                        .act()
                        .confirm(
                            "移除此部署密钥？",
                            "使用它的任何对象将失去访问权限。",
                            "Remove",
                        ),
                )
        })
        .empty("暂无部署密钥。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("gl-add-key", "添加部署密钥", add)),
            )
            .child(list)
            .into_any_element()
    }

    /// Your personal access tokens, for Settings on GitLab.
    pub fn gl_tokens(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.me.i("id");
        let path = format!("/api/v4/personal_access_tokens?user_id={id}&state=active");
        let spec = ListSpec::new(path, |t| {
            Row::new(t.s("name"))
                .icon("key", widgets::gray())
                .meta(format!(
                    "{}  ·  {}  ·  last used {}",
                    t.list("scopes").iter().filter_map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                    if t.has("expires_at") { format!("到期 {}", t.s("expires_at")) } else { "永不过期".into() },
                    if t.has("last_used_at") { time::ago(&t.s("last_used_at")) } else { "never".into() }
                ))
                .danger(
                    "Revoke",
                    Req::rest("DELETE", format!("/api/v4/personal_access_tokens/{}", t.i("id")))
                        .ok("令牌已撤销")
                        .inval("/api/v4/personal_access_tokens")
                        .act()
                        .confirm("撤销此令牌？", "使用它的任何对象将失效；若本应用用它登录，本应用也会失效。", "Revoke"),
                )
        })
        .empty("无有效令牌。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(widgets::row().child(widgets::spacer()).child(widgets::btn(
                "gl-new-token",
                "在 GitLab 新建令牌",
                Act::Url(format!(
                    "{}/-/user_settings/personal_access_tokens",
                    crate::forge::web()
                )),
            )))
            .child(list)
            .into_any_element()
    }
}
