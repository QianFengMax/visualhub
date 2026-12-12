//! A Bitbucket Data Center repository's settings: its details, who has
//! access, webhooks and deploy keys. They're asked for as GitHub's paths,
//! which the client answers from the instance (`src/datacenter/`); what
//! the instance keeps elsewhere (branch permissions, merge checks) opens
//! on its site.

use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, Req, Route};
use crate::json::{enc, Json as _};
use crate::resource::{ListSpec, Row};
use crate::ui::palette;
use crate::widgets::{self, rgb};
use gpui::{div, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::{json, Value};

const PERMISSIONS: [(&str, &str); 3] = [("pull", "Read"), ("push", "Write"), ("admin", "Admin")];

impl Hub {
    pub fn dc_repo_settings(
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
            ("hooks", "Webhooks"),
            ("keys", "部署密钥"),
        ];
        let chips = widgets::chips(
            names
                .iter()
                .map(|(v, l)| (l.to_string(), view == *v, Act::choose(&view_key, *v)))
                .collect(),
        );
        let body = match view.as_str() {
            "access" => self.dc_access(repo, cx),
            "hooks" => self.dc_hooks(repo, cx),
            "keys" => self.dc_deploy_keys(repo, cx),
            _ => self.dc_general(repo, info),
        };
        let site = format!(
            "{}/settings",
            crate::forge::datacenter_repo_web(repo, &crate::forge::web())
        );
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(chips)
                    .child(widgets::spacer())
                    .child(widgets::btn(
                        "dc-settings-site",
                        "分支权限等更多设置在站点上",
                        Act::Url(site),
                    )),
            )
            .child(body)
            .into_any_element()
    }

    fn dc_general(&mut self, repo: &str, info: &Value) -> AnyElement {
        let p = palette();
        let api = format!("/repos/{repo}");
        let edit = FormSpec::new("仓库详情")
            .width(640.0)
            .field(
                Field::text("description", "Description")
                    .value(info.s("description"))
                    .keep_empty(),
            )
            .field(Field::bool("private", "Private", info.b("private")))
            .field(Field::text("default_branch", "默认分支").value(info.s("default_branch")))
            .rest("PATCH", api.clone())
            .ok("设置已保存")
            .inval(api.clone())
            .act();
        let rename = FormSpec::new("重命名仓库")
            .danger()
            .note("地址会随名称改变；克隆需更新其远程地址。")
            .field(Field::text("name", "Name").value(info.s("name")).required())
            .rest("PATCH", api.clone())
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
            .note("这将删除该仓库及其拉取请求。")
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
                        "dc-edit-settings",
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
                        widgets::danger("dc-rename", "Rename…", rename).into_any_element(),
                    ))
                    .child(row(
                        "删除此仓库",
                        "此操作不可撤销。",
                        widgets::danger("dc-delete", "Delete…", delete).into_any_element(),
                    )),
            )
            .into_any_element()
    }

    /// People with access granted to them on the repository itself.
    fn dc_access(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("/repos/{repo}/collaborators");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |u| {
            let login = u.s("login");
            let name = if u.s("name").is_empty() {
                login.clone()
            } else {
                u.s("name")
            };
            let path = format!("{b}/{}", enc(&login));
            Row::new(name.clone())
                .avatar(u.s("avatar_url"))
                .meta(format!("{login}  ·  {} 权限", u.s("role_name")))
                .action(
                    "更改权限…",
                    FormSpec::new(format!("{name} 的访问权限"))
                        .field(Field::choice("permission", "Permission", &PERMISSIONS))
                        .rest("PUT", path.clone())
                        .ok("权限已更改")
                        .inval(b.clone())
                        .act(),
                )
                .danger(
                    "Remove",
                    Req::rest("DELETE", path)
                        .ok("已移除访问权限")
                        .inval(b.clone())
                        .act()
                        .confirm(
                            format!("移除 {name}？"),
                            "他们仍保留其项目和群组所赋予的访问权限。",
                            "Remove",
                        ),
                )
        })
        .empty("尚无人直接获得此仓库的访问权限。");
        let add = FormSpec::new("授予某人访问权限")
            .submit("授予访问权限")
            .field(Field::text("login", "Username").required())
            .field(Field::choice("permission", "Permission", &PERMISSIONS).value("push"))
            .build_with(move |v| {
                Ok(
                    Req::rest("PUT", format!("{base}/{}", enc(v.s("login").trim())))
                        .body(json!({ "permission": v.s("permission") }))
                        .ok("已授予访问权限")
                        .inval(base.clone())
                        .act(),
                )
            })
            .act();
        let people = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::h3("People"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("dc-add-access", "授予访问权限", add)),
            )
            .child(people)
            .into_any_element()
    }

    fn dc_hooks(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("/repos/{repo}/hooks");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |h| {
            let id = h.i("id");
            let events: Vec<String> = h.list("events").iter().map(|e| e.s("")).collect();
            Row::new(h.s("config.url"))
                .icon("webhook", widgets::gray())
                .meta(format!(
                    "{}  ·  {}",
                    if h.b("active") { "active" } else { "inactive" },
                    events.join(", ")
                ))
                .action(
                    "Test",
                    Req::rest("POST", format!("{b}/{id}/tests"))
                        .ok("测试已发送")
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("{b}/{id}"))
                        .ok("Webhook 已删除")
                        .inval(b.clone())
                        .act()
                        .confirm(
                            "删除此 Webhook？",
                            "它将不再接收该仓库的事件。",
                            "Delete",
                        ),
                )
        })
        .empty("暂无 Webhook。");
        let add = FormSpec::new("添加 Webhook")
            .field(Field::text("URL", "URL").required())
            .field(Field::text("secret", "Secret").keep_empty())
            .rest("POST", base.clone())
            .map(|_, v| json!({ "config": { "url": v.s("url"), "secret": v.s("secret") }, "active": true }))
            .ok("Webhook 已添加")
            .inval(base.clone())
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::dim("推送，以及拉取请求的打开、变更、合并、拒绝和评论。"))
                    .child(widgets::spacer())
                    .child(widgets::go_btn("dc-add-hook", "添加 Webhook", add)),
            )
            .child(list)
            .into_any_element()
    }

    fn dc_deploy_keys(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let base = format!("/repos/{repo}/keys");
        let b = base.clone();
        let spec = ListSpec::new(base.clone(), move |k| {
            Row::new(k.s("title"))
                .icon("key", widgets::gray())
                .meta(format!(
                    "{}  ·  {}",
                    if k.b("read_only") {
                        "读取"
                    } else {
                        "读写"
                    },
                    crate::json::clip(&k.s("key"), 48)
                ))
                .danger(
                    "Delete",
                    Req::rest("DELETE", format!("{b}/{}", k.i("id")))
                        .ok("密钥已删除")
                        .inval(b.clone())
                        .act()
                        .confirm(
                            "删除此密钥？",
                            "正在使用它的对象将失去访问权限。",
                            "Delete",
                        ),
                )
        })
        .empty("暂无部署密钥。");
        let add = FormSpec::new("添加部署密钥")
            .field(Field::text("title", "Title").required())
            .field(
                Field::multiline("key", "Key")
                    .required()
                    .hint("以 ssh-ed25519、ssh-rsa 或 ecdsa-sha2-… 开头"),
            )
            .field(Field::bool("write", "允许推送", false))
            .rest("POST", base.clone())
            .map(|_, v| json!({ "title": v.s("title"), "key": v.s("key"), "read_only": !v.b("write") }))
            .ok("密钥已添加")
            .inval(base.clone())
            .act();
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("dc-add-key", "添加部署密钥", add)),
            )
            .child(list)
            .into_any_element()
    }
}
