//! Your account: profile, emails, keys, social accounts, blocked users,
//! interaction limits, installed apps, the session, the browser
//! extension, and updates.

use super::common::user_row;
use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, Load, Req};
use crate::json::Json as _;
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::ui::palette;
use crate::widgets::{self, rgb};
use gpui::prelude::FluentBuilder as _;
use gpui::{div, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use serde_json::json;

const SECTIONS: [(&str, &str); 12] = [
    ("profile", "公开资料"),
    ("emails", "Emails"),
    ("ssh", "SSH 密钥"),
    ("signing", "SSH 签名密钥"),
    ("gpg", "GPG 密钥"),
    ("social", "社交账号"),
    ("blocked", "已屏蔽用户"),
    ("limits", "交互限制"),
    ("apps", "Applications"),
    ("session", "Session"),
    ("browser", "浏览器扩展"),
    ("updates", "Updates"),
];

/// Bitbucket's account sections: the rest is the Atlassian account's.
const BITBUCKET_SECTIONS: [(&str, &str); 7] = [
    ("profile", "Profile"),
    ("emails", "Emails"),
    ("ssh", "SSH 密钥"),
    ("gpg", "GPG 密钥"),
    ("session", "Session"),
    ("browser", "浏览器扩展"),
    ("updates", "Updates"),
];

/// Where an Atlassian account's profile is edited.
const ATLASSIAN_PROFILE: &str = "https://id.atlassian.com/manage-profile/profile-and-visibility";

/// GitLab's account sections: no social accounts, blocks, interaction
/// limits or apps to list, and its own access tokens.
const GITLAB_SECTIONS: [(&str, &str); 9] = [
    ("profile", "Profile"),
    ("emails", "Emails"),
    ("ssh", "SSH 密钥"),
    ("signing", "SSH 签名密钥"),
    ("gpg", "GPG 密钥"),
    ("tokens", "访问令牌"),
    ("session", "Session"),
    ("browser", "浏览器扩展"),
    ("updates", "Updates"),
];

/// A Bitbucket Data Center account's sections: its administrator keeps
/// the rest.
const DATACENTER_SECTIONS: [(&str, &str); 7] = [
    ("profile", "Profile"),
    ("emails", "Email"),
    ("ssh", "SSH 密钥"),
    ("gpg", "GPG 密钥"),
    ("session", "Session"),
    ("browser", "浏览器扩展"),
    ("updates", "Updates"),
];

impl Hub {
    pub fn settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let section = self.choice("settings.section", "个人资料");
        let gitlab = crate::forge::is_gitlab();
        // Bitbucket Cloud: its account is an Atlassian one.
        let bitbucket = crate::forge::is_bitbucket_cloud();
        let datacenter = crate::forge::is_datacenter();
        let web = crate::forge::web();
        let body = match section.as_str() {
            "tokens" if gitlab => self.gl_tokens(cx),
            "emails" if datacenter => {
                let spec = ListSpec::new("/user/emails", |e| {
                    Row::new(e.s("email"))
                        .icon("mail", widgets::gray())
                        .tag("Primary", widgets::green())
                        .inline()
                })
                .empty("没有电子邮件地址。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(widgets::dim(
                        "你的电子邮件地址由 Bitbucket 管理员修改。",
                    ))
                    .child(list)
                    .into_any_element()
            }
            // Bitbucket shows the Atlassian account's emails, changed there.
            "emails" if bitbucket => {
                let spec = ListSpec::new("/user/emails", |e| {
                    let mut row = Row::new(e.s("email")).icon("mail", widgets::gray()).meta(
                        if e.b("verified") {
                            "已验证"
                        } else {
                            "未验证"
                        },
                    );
                    if e.b("primary") {
                        row = row.tag("Primary", widgets::green());
                    }
                    row.inline()
                })
                .empty("没有电子邮件地址。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::dim(
                                "你的电子邮件属于你的 Atlassian 账户。",
                            ))
                            .child(widgets::spacer())
                            .child(widgets::btn(
                                "atlassian-emails",
                                "在 Atlassian 修改",
                                Act::Url(ATLASSIAN_PROFILE.into()),
                            )),
                    )
                    .child(list)
                    .into_any_element()
            }
            "browser" => self.browser_extension(cx),
            "updates" => {
                let at_launch = crate::update::check_at_launch();
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::card()
                            .p_4()
                            .gap_2()
                            .child(widgets::h3(format!("VisualHub {}", crate::update::current_version())))
                            .child(widgets::dim(if crate::update::self_installable() {
                                "有更新版本时，VisualHub 可以下载并重启到该版本。"
                            } else {
                                "此副本按其安装方式更新；VisualHub 会链接到每个新版本。"
                            }))
                            .child(
                                widgets::row()
                                    .child(widgets::primary("check-updates", "检查更新", Act::run(|hub, _, cx| hub.check_for_update(cx))))
                                    .child(widgets::btn("all-releases", "所有发布", Act::Url(crate::update::RELEASES_PAGE.into()))),
                            ),
                    )
                    .child(widgets::card().child(widgets::setting_row(
                        "启动时检查更新",
                        "每天最多一次。它只向 GitHub 询问最新发布，不发送其他内容。",
                        widgets::switch(
                            "check-at-launch",
                            at_launch,
                            Act::run(move |_, _, cx| {
                                crate::update::set_check_at_launch(!at_launch);
                                cx.notify();
                            }),
                        ),
                        true,
                    )))
                    .into_any_element()
            }
            "emails" => {
                let add = FormSpec::new("添加电子邮件地址")
                    .field(Field::text("email", "Email").required())
                    .rest("POST", "/user/emails")
                    .map(|_, v| json!({ "emails": [v.s("email")] }))
                    .ok("电子邮件已添加 — 请查收收件箱以验证")
                    .inval("/user/emails")
                    .act();
                let spec = ListSpec::new("/user/emails", |e| {
                    let email = e.s("email");
                    let mut row =
                        Row::new(email.clone())
                            .icon("mail", widgets::gray())
                            .meta(format!(
                                "{}  ·  {}",
                                if e.b("verified") {
                                    "已验证"
                                } else {
                                    "未验证"
                                },
                                e.s("visibility")
                            ));
                    if e.b("primary") {
                        row = row.tag("Primary", widgets::green());
                    } else {
                        row = row.danger(
                            "Remove",
                            Req::rest("DELETE", "/user/emails")
                                .body(json!({ "emails": [email] }))
                                .ok("电子邮件已移除")
                                .inval("/user/emails")
                                .act(),
                        );
                    }
                    row.inline()
                })
                .empty("没有电子邮件地址。");
                let list = self.list(&spec, cx);
                let visibility = FormSpec::new("主电子邮件可见性")
                    .field(Field::choice(
                        "可见性",
                        "Visibility",
                        &[("public", "Public"), ("private", "Private")],
                    ))
                    .rest("PATCH", "/user/email/visibility")
                    .ok("可见性已更改")
                    .inval("/user/emails")
                    .act();
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::btn(
                                "email-vis",
                                "主电子邮件可见性",
                                visibility,
                            ))
                            .child(widgets::go_btn("add-email", "添加电子邮件", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "ssh" => self.key_list("/user/keys", "SSH 密钥", "认证密钥", cx),
            "signing" => self.key_list(
                "/user/ssh_signing_keys",
                "SSH 签名密钥",
                "签名密钥",
                cx,
            ),
            "gpg" => {
                let add = FormSpec::new("添加 GPG 密钥")
                    .field(Field::text("name", "Title"))
                    .field(
                        Field::multiline("armored_public_key", "Key")
                            .required()
                            .hint("以 -----BEGIN PGP PUBLIC KEY BLOCK----- 开头"),
                    )
                    .rest("POST", "/user/gpg_keys")
                    .ok("GPG 密钥已添加")
                    .inval("/user/gpg_keys")
                    .act();
                let spec = ListSpec::new("/user/gpg_keys", |k| {
                    let emails: Vec<String> =
                        k.list("emails").iter().map(|e| e.s("email")).collect();
                    Row::new(if k.s("name").is_empty() {
                        k.s("key_id")
                    } else {
                        k.s("name")
                    })
                    .icon("key", widgets::gray())
                    .meta(format!(
                        "Key ID {}  ·  {}  ·  added {}",
                        k.s("key_id"),
                        emails.join(", "),
                        time::ago(&k.s("created_at"))
                    ))
                    .danger(
                        "Delete",
                        Req::rest("DELETE", format!("/user/gpg_keys/{}", k.i("id")))
                            .ok("GPG 密钥已删除")
                            .inval("/user/gpg_keys")
                            .act()
                            .confirm(
                                "删除 GPG 密钥？",
                                "用它签名的提交将显示为未验证。",
                                "Delete",
                            ),
                    )
                })
                .empty("没有 GPG 密钥。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-gpg", "新建 GPG 密钥", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "social" => {
                let add = FormSpec::new("添加社交账号")
                    .field(Field::list("account_urls", "资料 URL").required())
                    .rest("POST", "/user/social_accounts")
                    .ok("Added")
                    .inval("/user/social_accounts")
                    .act();
                let spec = ListSpec::new("/user/social_accounts", |a| {
                    let url = a.s("url");
                    Row::new(url.clone())
                        .icon("link", widgets::gray())
                        .meta(a.s("provider"))
                        .open(Act::Url(url.clone()))
                        .danger(
                            "Remove",
                            Req::rest("DELETE", "/user/social_accounts")
                                .body(json!({ "account_urls": [url] }))
                                .ok("Removed")
                                .inval("/user/social_accounts")
                                .act(),
                        )
                })
                .empty("没有社交账号。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-social", "添加账号", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "blocked" => {
                let block = FormSpec::new("屏蔽用户")
                    .field(Field::text("login", "Login").required())
                    .build_with(|v| {
                        Ok(
                            Req::rest("PUT", format!("/user/blocks/{}", v.s("login").trim()))
                                .ok("用户已屏蔽")
                                .inval("/user/blocks")
                                .act(),
                        )
                    })
                    .act();
                let spec = ListSpec::new("/user/blocks", |u| {
                    user_row(u).action(
                        "Unblock",
                        Req::rest("DELETE", format!("/user/blocks/{}", u.s("login")))
                            .ok("Unblocked")
                            .inval("/user/blocks")
                            .act(),
                    )
                })
                .empty("你还没有屏蔽任何人。")
                .people();
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::danger("block-user", "屏蔽用户", block)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "limits" => {
                let current = self.fetch("/user/interaction-limits", cx);
                let set = FormSpec::new("临时交互限制")
                    .note("限制谁能在你的所有公开仓库上评论、创建议题和发起拉取请求。")
                    .field(Field::choice("limit", "仅允许", &[("existing_users", "现有用户"), ("contributors_only", "以前的贡献者"), ("collaborators_only", "Collaborators")]))
                    .field(Field::choice("expiry", "For", &[("one_day", "24 小时"), ("three_days", "3 天"), ("one_week", "1 周"), ("one_month", "1 个月"), ("six_months", "6 个月")]))
                    .rest("PUT", "/user/interaction-limits")
                    .ok("限制已应用")
                    .inval("/user/interaction-limits")
                    .act();
                let status = match current.ready() {
                    Some(v) if v.has("limit") => format!(
                        "{} 至 {}",
                        v.s("limit").replace('_', " "),
                        time::date(&v.s("expires_at"))
                    ),
                    Some(_) => "当前没有生效的限制。".into(),
                    None => "…".into(),
                };
                widgets::card()
                    .p_4()
                    .gap_2()
                    .child(widgets::h3("交互限制"))
                    .child(widgets::dim(status))
                    .child(
                        widgets::row()
                            .child(widgets::primary("set-limits", "设置限制", set))
                            .child(widgets::btn(
                                "clear-limits",
                                "移除限制",
                                Req::rest("DELETE", "/user/interaction-limits")
                                    .ok("限制已移除")
                                    .inval("/user/interaction-limits")
                                    .act(),
                            )),
                    )
                    .into_any_element()
            }
            "apps" => {
                // `/user/installations` only answers GitHub App user tokens,
                // never the classic or CLI tokens VisualHub signs in with.
                widgets::card()
                    .p_4()
                    .gap_3()
                    .child(widgets::h3("Applications"))
                    .child(widgets::dim("GitHub 只向应用自身列出你安装或授权的应用，因此这些将在 github.com 上打开。"))
                    .child(
                        widgets::row()
                            .gap_2()
                            .child(widgets::btn("installed-apps", "已安装的 GitHub 应用", Act::Url(format!("{}/settings/installations", crate::api::WEB))))
                            .child(widgets::btn("authorized-apps", "已授权的 GitHub 应用", Act::Url(format!("{}/settings/apps/authorizations", crate::api::WEB))))
                            .child(widgets::btn("oauth-apps", "已授权的 OAuth 应用", Act::Url(format!("{}/settings/applications", crate::api::WEB)))),
                    )
                    .into_any_element()
            }
            "session" => {
                let rate = if !crate::forge::is_github() {
                    crate::hub::Load::Loading
                } else {
                    self.fetch("/rate_limit", cx)
                };
                let mut card = widgets::card()
                    .p_4()
                    .gap_2()
                    .child(widgets::h3("已登录"));
                card = card
                    .child(widgets::dim(format!(
                        "As {} on {}",
                        self.login(),
                        crate::forge::host()
                    )))
                    .child(widgets::dim(format!(
                        "令牌范围：{}",
                        if self.scopes.is_empty() {
                            "（细粒度令牌或未报告）".to_string()
                        } else {
                            self.scopes.clone()
                        }
                    )))
                    .children(crate::scopes::settings_note(self));
                if let Load::Ready(r) = rate {
                    for (name, key) in [
                        ("REST API", "resources.core"),
                        ("Search", "resources.search"),
                        ("GraphQL", "resources.graphql"),
                    ] {
                        let used = r.i(&format!("{key}.used"));
                        let limit = r.i(&format!("{key}.limit")).max(1);
                        card = card.child(
                            widgets::row()
                                .child(div().w(gpui::px(90.0)).child(name))
                                .child(
                                    crate::ui::ProgressBar::new(used as f32 / limit as f32)
                                        .flex_1()
                                        .h(gpui::px(6.0)),
                                )
                                .child(widgets::dim(format!("已用 {used}/{limit}"))),
                        );
                    }
                }
                card.child(
                    widgets::row()
                        .child(widgets::btn(
                            "令牌",
                            format!("在 {} 上管理令牌", crate::forge::name()),
                            Act::Url(if datacenter {
                                format!("{web}/plugins/servlet/access-tokens/manage")
                            } else if bitbucket {
                                "https://id.atlassian.com/manage-profile/security/api-tokens".into()
                            } else if gitlab {
                                format!("{web}/-/user_settings/personal_access_tokens")
                            } else {
                                format!("{web}/settings/tokens")
                            }),
                        ))
                        .child(widgets::danger(
                            "sign-out",
                            "退出登录",
                            Act::run(|hub, _, cx| hub.sign_out(cx)),
                        )),
                )
                .into_any_element()
            }
            _ => {
                let me = self.me.clone();
                let edit = FormSpec::new("编辑个人资料")
                    .width(600.0)
                    .field(Field::text("name", "Name").value(me.s("name")).keep_empty())
                    .field(
                        Field::multiline("bio", "Bio")
                            .value(me.s("bio"))
                            .keep_empty(),
                    )
                    .field(
                        Field::text("email", "公开电子邮件")
                            .value(me.s("email"))
                            .keep_empty(),
                    )
                    .field(Field::text("blog", "URL").value(me.s("blog")).keep_empty())
                    .field(
                        Field::text("twitter_username", "X (Twitter) 用户名")
                            .value(me.s("twitter_username"))
                            .keep_empty(),
                    )
                    .field(
                        Field::text("company", "Company")
                            .value(me.s("company"))
                            .keep_empty(),
                    )
                    .field(
                        Field::text("location", "Location")
                            .value(me.s("location"))
                            .keep_empty(),
                    )
                    .field(Field::bool(
                        "可雇佣",
                        "可接受雇佣",
                        me.b("hireable"),
                    ))
                    .rest("PATCH", "/user")
                    .ok("资料已更新")
                    .then(|hub, value, cx| {
                        hub.me = std::rc::Rc::new(value.clone());
                        cx.notify();
                    })
                    .act();
                let avatar = self.avatar_of(&me, 120.0, cx);
                let mut info = widgets::col().gap_1().flex_1();
                for (label, key) in [
                    ("Name", "名称"),
                    ("Bio", "bio"),
                    ("公开电子邮件", "邮箱"),
                    ("URL", "blog"),
                    ("Company", "公司"),
                    ("Location", "位置"),
                ] {
                    info = info.child(
                        widgets::row()
                            .child(
                                div()
                                    .w(gpui::px(110.0))
                                    .text_color(rgb(palette().text_dim))
                                    .child(label),
                            )
                            .child(div().flex_1().child(me.s(key))),
                    );
                }
                widgets::card()
                    .p_4()
                    .child(
                        widgets::row().items_start().gap_4().child(info).child(
                            widgets::col()
                                .items_center()
                                .child(avatar)
                                .child(widgets::btn(
                                    "change-avatar",
                                    "更换图片",
                                    Act::Url(if datacenter {
                                        format!("{web}/account")
                                    } else if bitbucket {
                                        ATLASSIAN_PROFILE.into()
                                    } else if gitlab {
                                        format!("{web}/-/user_settings/profile")
                                    } else {
                                        format!("{web}/settings/profile")
                                    }),
                                )),
                        ),
                    )
                    // GitLab's API doesn't let you edit your own profile.
                    .child(div().pt_3().child(if datacenter {
                        widgets::primary(
                            "edit-profile",
                            "在 Bitbucket 上编辑资料",
                            Act::Url(format!("{web}/account")),
                        )
                    } else if bitbucket {
                        widgets::primary(
                            "edit-profile",
                            "在 Atlassian 上编辑资料",
                            Act::Url(ATLASSIAN_PROFILE.into()),
                        )
                    } else if gitlab {
                        widgets::primary(
                            "edit-profile",
                            "在 GitLab 上编辑资料",
                            Act::Url(format!("{web}/-/user_settings/profile")),
                        )
                    } else {
                        widgets::primary("edit-profile", "编辑个人资料", edit)
                    }))
                    .into_any_element()
            }
        };
        let mut nav = widgets::col().gap_1().w(gpui::px(200.0)).flex_none();
        let sections: &[(&str, &str)] = if datacenter {
            &DATACENTER_SECTIONS
        } else if bitbucket {
            &BITBUCKET_SECTIONS
        } else if gitlab {
            &GITLAB_SECTIONS
        } else {
            &SECTIONS
        };
        for (i, (key, label)) in sections.iter().enumerate() {
            let selected = section == *key;
            nav = nav.child(
                widgets::list_row(("settings-nav", i), Act::choose("settings.section", *key))
                    .px_3()
                    .py_1()
                    .border_b_0()
                    .rounded_md()
                    .when(selected, |d| d.bg(rgb(palette().selection_bg)))
                    .child(label.to_string()),
            );
        }
        widgets::page()
            .child(widgets::title("Settings"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_6()
                    .items_start()
                    .child(nav)
                    .child(div().flex_1().min_w_0().child(body)),
            )
            .into_any_element()
    }

    fn key_list(
        &mut self,
        base: &str,
        noun: &str,
        kind: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let add = FormSpec::new(format!("添加新的 {noun}"))
            .field(Field::text("title", "Title").required())
            .field(
                Field::multiline("key", "Key")
                    .required()
                    .hint("以 ssh-ed25519、ssh-rsa、ecdsa-sha2-… 或 sk-… 开头"),
            )
            .rest("POST", base.to_string())
            .ok(format!("{noun} 已添加"))
            .inval(base.to_string())
            .act();
        let b = base.to_string();
        let kind = kind.to_string();
        let spec = ListSpec::new(base.to_string(), move |k| {
            Row::new(k.s("title"))
                .icon("key", widgets::gray())
                .meta(format!(
                    "{kind}  ·  added {}  ·  {}",
                    time::ago(&k.s("created_at")),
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
        .empty(format!("没有 {noun}。"));
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("add-key", format!("新建 {noun}"), add)),
            )
            .child(list)
            .into_any_element()
    }
}
