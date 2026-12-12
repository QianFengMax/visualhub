//! A repository's Security, Insights and Settings tabs.

use super::common::{repo_row, user_row};
use crate::api;
use crate::form::{Field, FormSpec};
use crate::hub::{Act, Hub, Load, Req, Route, Work};
use crate::json::{self, enc, Json as _};
use crate::resource::{ListSpec, Row};
use crate::time;
use crate::ui::{icon, palette};
use crate::widgets::{self, rgb};
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn severity_color(s: &str) -> u32 {
    match s {
        "critical" => widgets::red(),
        "high" => 0xDB6D28,
        "medium" | "moderate" | "warning" => widgets::yellow(),
        _ => widgets::gray(),
    }
}

/// Put a secret, sealed against the repository's (or environment's or
/// org's) public key first, as GitHub requires.
pub fn secret_form(
    title: &str,
    key_path: String,
    put_base: String,
    invalidate: String,
    name: &str,
) -> Act {
    FormSpec::new(title.to_string())
        .submit("保存密钥")
        .field(
            Field::text("name", "Name")
                .value(name)
                .required()
                .hint("仅限字母、数字和下划线。"),
        )
        .field(Field::secret("value", "Value").required())
        .build_with(move |values| {
            let (key_path, put_base) = (key_path.clone(), put_base.clone());
            // Organization secrets also say which repositories get them.
            let org = put_base.starts_with("/orgs/");
            let (name, value) = (values.s("name").trim().to_uppercase(), values.s("value"));
            Ok(Req::custom(move |client| {
                let key = client.get(&key_path)?;
                let sealed = api::seal_secret(&key.s("key"), &value)?;
                let mut body = json!({ "encrypted_value": sealed, "key_id": key.s("key_id") });
                if org {
                    body["visibility"] = json!("private");
                }
                client.json("PUT", &format!("{put_base}/{name}"), Some(&body))
            })
            .ok("密钥已保存")
            .inval(invalidate.clone())
            .act())
        })
        .act()
}

impl Hub {
    pub fn repo_security(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let view_key = format!("security.view:{repo}");
        let view = self.choice(&view_key, "dependabot");
        let chips = widgets::chips(vec![
            (
                "Dependabot".into(),
                view == "dependabot",
                Act::choose(&view_key, "dependabot"),
            ),
            (
                "代码扫描".into(),
                view == "code",
                Act::choose(&view_key, "code"),
            ),
            (
                "密钥扫描".into(),
                view == "secrets",
                Act::choose(&view_key, "secrets"),
            ),
            (
                "Advisories".into(),
                view == "advisories",
                Act::choose(&view_key, "advisories"),
            ),
            (
                "策略与功能".into(),
                view == "policy",
                Act::choose(&view_key, "policy"),
            ),
        ]);
        let state_key = format!("security.state:{repo}");
        let state = self.choice(&state_key, "open");
        let state_chips = widgets::chips(vec![
            (
                "Open".into(),
                state == "open",
                Act::choose(&state_key, "open"),
            ),
            (
                "Closed".into(),
                state != "open",
                Act::choose(&state_key, "closed"),
            ),
        ]);
        let repo_s = repo.to_string();
        let body = match view.as_str() {
            "code" => {
                let spec = ListSpec::new(
                    format!(
                        "/repos/{repo}/code-scanning/alerts?state={}",
                        if state == "open" { "open" } else { "dismissed" }
                    ),
                    move |a| {
                        let n = a.i("number");
                        let sev = a.s("rule.security_severity_level");
                        let sev = if sev.is_empty() {
                            a.s("rule.severity")
                        } else {
                            sev
                        };
                        let path = format!("/repos/{repo_s}/code-scanning/alerts/{n}");
                        let inval = format!("/repos/{repo_s}/code-scanning");
                        let mut row = Row::new(a.s("rule.description"))
                            .icon("shield", severity_color(&sev))
                            .tag(sev, severity_color(&a.s("rule.security_severity_level")))
                            .meta(format!(
                                "#{n}  ·  {}:{}  ·  {}  ·  {}",
                                a.s("most_recent_instance.location.path"),
                                a.i("most_recent_instance.location.start_line"),
                                a.s("tool.name"),
                                time::ago(&a.s("created_at"))
                            ))
                            .open(Act::Url(a.s("html_url")));
                        row = if a.s("state") == "open" {
                            row.action(
                                "Dismiss…",
                                FormSpec::new("忽略告警")
                                    .submit("Dismiss")
                                    .field(Field::choice(
                                        "dismissed_reason",
                                        "Reason",
                                        &[
                                            ("误报", "误报"),
                                            ("不修复", "不修复"),
                                            ("测试中使用", "测试中使用"),
                                        ],
                                    ))
                                    .field(Field::multiline("dismissed_comment", "Comment"))
                                    .rest("PATCH", path)
                                    .extra(json!({ "state": "dismissed" }))
                                    .ok("告警已忽略")
                                    .inval(inval)
                                    .act(),
                            )
                        } else {
                            row.action(
                                "Reopen",
                                Req::rest("PATCH", path)
                                    .body(json!({ "state": "open" }))
                                    .ok("告警已重新打开")
                                    .inval(inval)
                                    .act(),
                            )
                        };
                        row
                    },
                )
                .empty("暂无代码扫描告警（或尚未设置代码扫描）。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(state_chips)
                    .child(list)
                    .into_any_element()
            }
            "secrets" => {
                let spec = ListSpec::new(
                    format!(
                        "/repos/{repo}/secret-scanning/alerts?state={}",
                        if state == "open" { "open" } else { "resolved" }
                    ),
                    move |a| {
                        let n = a.i("number");
                        let path = format!("/repos/{repo_s}/secret-scanning/alerts/{n}");
                        let inval = format!("/repos/{repo_s}/secret-scanning");
                        let mut row = Row::new(a.s("secret_type_display_name"))
                            .icon("key", widgets::red())
                            .meta(format!(
                                "#{n}  ·  {}  ·  {}",
                                a.s("state"),
                                time::ago(&a.s("created_at"))
                            ))
                            .open(Act::Url(a.s("html_url")));
                        row = if a.s("state") == "open" {
                            row.action(
                                "关闭并标记为…",
                                FormSpec::new("关闭告警")
                                    .submit("关闭告警")
                                    .field(Field::choice(
                                        "解决",
                                        "Resolution",
                                        &[
                                            ("revoked", "Revoked"),
                                            ("false_positive", "误报"),
                                            ("wont_fix", "不修复"),
                                            ("used_in_tests", "测试中使用"),
                                        ],
                                    ))
                                    .field(Field::multiline("resolution_comment", "Comment"))
                                    .rest("PATCH", path)
                                    .extra(json!({ "state": "resolved" }))
                                    .ok("告警已关闭")
                                    .inval(inval)
                                    .act(),
                            )
                        } else {
                            row.action(
                                "Reopen",
                                Req::rest("PATCH", path)
                                    .body(json!({ "state": "open" }))
                                    .ok("告警已重新打开")
                                    .inval(inval)
                                    .act(),
                            )
                        };
                        row
                    },
                )
                .empty("暂无密钥扫描告警（或未启用密钥扫描）。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(state_chips)
                    .child(list)
                    .into_any_element()
            }
            "advisories" => {
                let create = FormSpec::new("新建安全公告草稿")
                    .submit("创建公告草稿")
                    .width(640.0)
                    .field(Field::text("summary", "Title").required())
                    .field(Field::multiline("description", "Description").required())
                    .field(Field::choice("severity", "Severity", &[("低", "Low"), ("中", "Medium"), ("高", "High"), ("严重", "Critical")]))
                    .field(Field::text("cve_id", "CVE 编号"))
                    .field(Field::choice("ecosystem", "Ecosystem", &[("Npm", "Npm"), ("Pip", "Pip"), ("Rust", "Rust"), ("Go", "Go"), ("Maven", "Maven"), ("NuGet", "NuGet"), ("RubyGems", "RubyGems"), ("Composer", "Composer"), ("actions", "Actions"), ("其他", "Other")]))
                    .field(Field::text("package", "受影响软件包").required())
                    .field(Field::text("vulnerable", "受影响版本").hint("e.g. < 1.2.3"))
                    .field(Field::text("patched", "已修复版本").hint("e.g. 1.2.3"))
                    .rest("POST", format!("/repos/{repo}/security-advisories"))
                    .map(|_, v| {
                        let mut body = json!({
                            "summary": v.s("summary"),
                            "description": v.s("description"),
                            "severity": v.s("severity"),
                            "vulnerabilities": [{
                                "package": { "ecosystem": v.s("ecosystem"), "name": v.s("package") },
                                "vulnerable_version_range": v.s("vulnerable"),
                                "patched_versions": v.s("patched"),
                            }],
                        });
                        if !v.s("cve_id").is_empty() {
                            body["cve_id"] = json!(v.s("cve_id"));
                        }
                        body
                    })
                    .ok("公告草稿已创建")
                    .inval(format!("/repos/{repo}/security-advisories"))
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/security-advisories"), move |a| {
                    let id = a.s("ghsa_id");
                    let path = format!("/repos/{repo_s}/security-advisories/{id}");
                    let inval = format!("/repos/{repo_s}/security-advisories");
                    let mut row = Row::new(a.s("summary"))
                        .icon("shield", severity_color(&a.s("severity")))
                        .tag(a.s("severity"), severity_color(&a.s("severity")))
                        .tag(a.s("state"), widgets::gray())
                        .meta(format!("{id}  ·  {}", time::ago(&a.s("created_at"))))
                        .open(Act::Url(a.s("html_url")));
                    if a.s("state") == "draft" || a.s("state") == "triage" {
                        row = row
                            .action(
                                "Publish",
                                Req::rest("PATCH", path.clone())
                                    .body(json!({ "state": "published" }))
                                    .ok("公告已发布")
                                    .inval(inval.clone())
                                    .act(),
                            )
                            .action(
                                "申请 CVE",
                                Req::rest("POST", format!("{path}/cve"))
                                    .ok("已申请 CVE")
                                    .inval(inval.clone())
                                    .act(),
                            )
                            .danger(
                                "Close",
                                Req::rest("PATCH", path)
                                    .body(json!({ "state": "closed" }))
                                    .ok("公告已关闭")
                                    .inval(inval)
                                    .act(),
                            );
                    }
                    row
                })
                .empty("暂无安全公告。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn(
                                "new-advisory",
                                "新建公告草稿",
                                create,
                            )),
                    )
                    .child(list)
                    .into_any_element()
            }
            "policy" => self.security_policy(repo, cx),
            _ => {
                let spec = ListSpec::new(
                    format!(
                        "/repos/{repo}/dependabot/alerts?state={}",
                        if state == "open" {
                            "打开"
                        } else {
                            "dismissed,fixed,auto_dismissed"
                        }
                    ),
                    move |a| {
                        let n = a.i("number");
                        let sev = a.s("security_advisory.severity");
                        let path = format!("/repos/{repo_s}/dependabot/alerts/{n}");
                        let inval = format!("/repos/{repo_s}/dependabot");
                        let mut row = Row::new(a.s("security_advisory.summary"))
                            .icon("alert", severity_color(&sev))
                            .tag(sev.clone(), severity_color(&sev))
                            .meta(format!(
                                "#{n}  ·  {} ({})  ·  {}  ·  {}",
                                a.s("dependency.package.name"),
                                a.s("dependency.package.ecosystem"),
                                a.s("dependency.manifest_path"),
                                time::ago(&a.s("created_at"))
                            ))
                            .open(Act::Url(a.s("html_url")));
                        if a.has("security_vulnerability.first_patched_version.identifier") {
                            row = row.body(format!(
                                "修复于 {}",
                                a.s("security_vulnerability.first_patched_version.identifier")
                            ));
                        }
                        row = if a.s("state") == "open" {
                            row.action(
                                "Dismiss…",
                                FormSpec::new("忽略告警")
                                    .submit("忽略告警")
                                    .field(Field::choice(
                                        "dismissed_reason",
                                        "Reason",
                                        &[
                                            ("fix_started", "修复已开始"),
                                            ("no_bandwidth", "暂无精力修复"),
                                            ("tolerable_risk", "风险可接受"),
                                            ("inaccurate", "告警不准确"),
                                            ("not_used", "未使用易受攻击的代码"),
                                        ],
                                    ))
                                    .field(Field::multiline("dismissed_comment", "Comment"))
                                    .rest("PATCH", path)
                                    .extra(json!({ "state": "dismissed" }))
                                    .ok("告警已忽略")
                                    .inval(inval)
                                    .act(),
                            )
                        } else {
                            row.action(
                                "Reopen",
                                Req::rest("PATCH", path)
                                    .body(json!({ "state": "open" }))
                                    .ok("告警已重新打开")
                                    .inval(inval)
                                    .act(),
                            )
                        };
                        row
                    },
                )
                .empty("暂无 Dependabot 告警（或 Dependabot 告警已禁用）。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(state_chips)
                    .child(list)
                    .into_any_element()
            }
        };
        widgets::col()
            .gap_3()
            .child(chips)
            .child(body)
            .into_any_element()
    }

    /// The security policy and the switches for the security features.
    fn security_policy(&mut self, repo: &str, cx: &mut Context<Self>) -> AnyElement {
        let probe = |hub: &mut Hub, path: String, cx: &mut Context<Hub>| -> Option<bool> {
            let key = format!("{path}#probe");
            hub.fetch_with(
                key,
                Work::Custom(Arc::new(move |client| {
                    let reply = client.send("GET", &path, None, None)?;
                    Ok(Value::Bool(match reply.status {
                        200..=299 => serde_json::from_str::<Value>(&reply.body)
                            .map(|v| v.b("enabled") || v.is_null() || !v.has("enabled"))
                            .unwrap_or(true),
                        _ => false,
                    }))
                })),
                cx,
            )
            .ready()
            .map(|v| v.b(""))
        };
        let alerts = probe(self, format!("/repos/{repo}/vulnerability-alerts"), cx);
        let fixes = probe(self, format!("/repos/{repo}/automated-security-fixes"), cx);
        let reporting = probe(
            self,
            format!("/repos/{repo}/private-vulnerability-reporting"),
            cx,
        );
        let toggle = |id: &'static str, label: &str, state: Option<bool>, path: String| {
            let on = state.unwrap_or(false);
            widgets::row()
                .p_3()
                .border_b_1()
                .border_color(rgb(palette().divider))
                .child(div().flex_1().child(label.to_string()))
                .child(widgets::dim(match state {
                    None => "…",
                    Some(true) => "Enabled",
                    Some(false) => "Disabled",
                }))
                .child(widgets::btn(
                    id,
                    if on { "Disable" } else { "Enable" },
                    Req::rest(if on { "DELETE" } else { "PUT" }, path.clone())
                        .ok("Saved")
                        .inval(path)
                        .act(),
                ))
        };
        let policy = self.fetch_text(
            &format!("/repos/{repo}/contents/SECURITY.md"),
            "application/vnd.github.raw",
            cx,
        );
        let policy_el = match policy {
            Load::Ready(text) => {
                let md = self.markdown("security-md", &text.s(""), cx);
                widgets::card().p_6().child(md).into_any_element()
            }
            Load::Loading => widgets::loading(),
            Load::Failed(_) => widgets::empty("暂无安全策略。添加 SECURITY.md 说明如何上报漏洞。"),
        };
        widgets::col()
            .gap_3()
            .child(
                widgets::card()
                    .child(toggle(
                        "t-alerts",
                        "Dependabot 告警",
                        alerts,
                        format!("/repos/{repo}/vulnerability-alerts"),
                    ))
                    .child(toggle(
                        "t-fixes",
                        "Dependabot 安全更新",
                        fixes,
                        format!("/repos/{repo}/automated-security-fixes"),
                    ))
                    .child(toggle(
                        "t-report",
                        "私有漏洞报告",
                        reporting,
                        format!("/repos/{repo}/private-vulnerability-reporting"),
                    )),
            )
            .child(widgets::h2("安全策略"))
            .child(policy_el)
            .into_any_element()
    }

    pub fn repo_insights(
        &mut self,
        repo: &str,
        info: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view_key = format!("insights.view:{repo}");
        let gitlab = crate::forge::is_gitlab();
        let bitbucket = crate::forge::is_bitbucket();
        let view = self.choice(
            &view_key,
            if gitlab || bitbucket {
                "贡献者"
            } else {
                "activity"
            },
        );
        let gitlab_names = [
            ("contributors", "Contributors"),
            ("forks", "Forks"),
            ("stargazers", "Stars"),
        ];
        let bitbucket_names = [
            ("contributors", "近期贡献者"),
            ("forks", "Forks"),
            ("watchers", "Watchers"),
        ];
        let github_names = [
            ("activity", "提交活动"),
            ("contributors", "Contributors"),
            ("traffic", "Traffic"),
            ("community", "Community"),
            ("dependencies", "Dependencies"),
            ("forks", "Forks"),
            ("stargazers", "Stargazers"),
            ("watchers", "Watchers"),
        ];
        let names: &[(&str, &str)] = if bitbucket {
            &bitbucket_names
        } else if gitlab {
            &gitlab_names
        } else {
            &github_names
        };
        let chips = widgets::chips(
            names
                .iter()
                .map(|(v, l)| (l.to_string(), view == *v, Act::choose(&view_key, *v)))
                .collect(),
        );
        let body = match view.as_str() {
            "contributors" => {
                let spec = ListSpec::new(format!("/repos/{repo}/contributors"), |c| {
                    user_row(c)
                        .meta(format!("{} 个提交", c.i("contributions")))
                        .body(String::new())
                })
                .people();
                self.list(&spec, cx)
            }
            "traffic" => {
                let views = self.fetch(&format!("/repos/{repo}/traffic/views"), cx);
                let clones = self.fetch(&format!("/repos/{repo}/traffic/clones"), cx);
                let mut col = widgets::col().gap_4();
                let chart = |v: &Value, key: &str, title: &str| {
                    let bars = v
                        .list(key)
                        .iter()
                        .map(|d| (time::date(&d.s("timestamp")), d.i("count")))
                        .collect();
                    widgets::bar_chart(
                        key,
                        &format!(
                            "{title} — 共 {}，独立 {}",
                            v.i("count"),
                            v.i("uniques")
                        ),
                        bars,
                        120.0,
                    )
                };
                col = match views {
                    Load::Ready(v) => {
                        col.child(widgets::card().p_4().child(chart(&v, "views", "Views")))
                    }
                    other => col.child(widgets::placeholder(&other)),
                };
                if let Some(v) = clones.ready() {
                    col = col.child(widgets::card().p_4().child(chart(v, "clones", "Clones")));
                }
                let paths = ListSpec::new(format!("/repos/{repo}/traffic/popular/paths"), |p| {
                    Row::new(p.s("title")).meta(p.s("path")).right(format!(
                        "{} 次浏览 · {} 独立访客",
                        p.i("count"),
                        p.i("uniques")
                    ))
                })
                .unpaged()
                .empty("暂无热门内容。");
                let referrers =
                    ListSpec::new(format!("/repos/{repo}/traffic/popular/referrers"), |r| {
                        Row::new(r.s("referrer")).right(format!(
                            "{} 次浏览 · {} 独立访客",
                            r.i("count"),
                            r.i("uniques")
                        ))
                    })
                    .unpaged()
                    .empty("暂无引荐站点。");
                let paths = self.list(&paths, cx);
                let referrers = self.list(&referrers, cx);
                col.child(widgets::h2("热门内容"))
                    .child(paths)
                    .child(widgets::h2("引荐站点"))
                    .child(referrers)
                    .into_any_element()
            }
            "community" => {
                let profile = self.fetch(&format!("/repos/{repo}/community/profile"), cx);
                match profile {
                    Load::Ready(v) => {
                        let items = [
                            ("Description", v.has("description")),
                            ("README", v.has("files.readme")),
                            ("行为准则", v.has("files.code_of_conduct")),
                            ("贡献指南", v.has("files.contributing")),
                            ("License", v.has("files.license")),
                            ("议题模板", v.has("files.issue_template")),
                            (
                                "拉取请求模板",
                                v.has("files.pull_request_template"),
                            ),
                        ];
                        let mut card = widgets::card().child(widgets::card_header().child(
                            widgets::h3(format!(
                                "社区标准 — 已完成 {}%",
                                v.i("health_percentage")
                            )),
                        ));
                        for (label, done) in items {
                            card = card.child(
                                widgets::row()
                                    .px_4()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(rgb(palette().divider))
                                    .child(icon(
                                        if done { "check-circle" } else { "circle" },
                                        16.0,
                                        if done {
                                            widgets::green()
                                        } else {
                                            widgets::gray()
                                        },
                                    ))
                                    .child(label),
                            );
                        }
                        card.into_any_element()
                    }
                    other => widgets::placeholder(&other),
                }
            }
            "dependencies" => {
                let sbom = self.fetch(&format!("/repos/{repo}/dependency-graph/sbom"), cx);
                match sbom {
                    Load::Ready(v) => {
                        let packages = v.list("sbom.packages");
                        let mut card = widgets::card().child(
                            widgets::card_header()
                                .child(widgets::h3(format!("{} 个软件包", packages.len()))),
                        );
                        for (i, pkg) in packages.iter().take(400).enumerate() {
                            card = card.child(
                                widgets::row()
                                    .id(("dep", i))
                                    .px_4()
                                    .py_1()
                                    .border_b_1()
                                    .border_color(rgb(palette().divider))
                                    .child(div().flex_1().child(pkg.s("name")))
                                    .child(widgets::dim(pkg.s("versionInfo")))
                                    .child(widgets::faint(pkg.s("licenseConcluded"))),
                            );
                        }
                        let export =
                            Act::Copy(serde_json::to_string_pretty(&*v).unwrap_or_default());
                        widgets::col()
                            .gap_2()
                            .child(widgets::row().child(widgets::spacer()).child(widgets::btn(
                                "export-sbom",
                                "复制 SBOM（SPDX JSON）",
                                export,
                            )))
                            .child(card)
                            .into_any_element()
                    }
                    other => widgets::placeholder(&other),
                }
            }
            "forks" => {
                let spec = ListSpec::new(format!("/repos/{repo}/forks?sort=stargazers"), repo_row)
                    .empty("暂无复刻。");
                self.list(&spec, cx)
            }
            "stargazers" => {
                let spec = ListSpec::new(format!("/repos/{repo}/stargazers"), user_row)
                    .empty("暂无星标。")
                    .people();
                self.list(&spec, cx)
            }
            "watchers" => {
                let spec = ListSpec::new(format!("/repos/{repo}/subscribers"), user_row)
                    .empty("暂无关注者。")
                    .people();
                self.list(&spec, cx)
            }
            _ => {
                // The stats endpoints answer 202 while GitHub computes them.
                let path = format!("/repos/{repo}/stats/commit_activity");
                let load = self.fetch_with(
                    path.clone(),
                    Work::Custom(Arc::new(move |client| {
                        let reply = client.send("GET", &path, None, None)?;
                        if reply.status == 202 {
                            return Ok(json!({ "computing": true }));
                        }
                        Ok(serde_json::from_str(&reply.body).unwrap_or(Value::Null))
                    })),
                    cx,
                );
                match load {
                    Load::Ready(v) if v.b("computing") => widgets::col()
                        .gap_2()
                        .child(widgets::empty(
                            "GitHub 仍在计算这些统计数据。",
                        ))
                        .child(widgets::btn(
                            "retry-stats",
                            "重试",
                            Act::run({
                                let repo = repo.to_string();
                                move |hub, _, cx| {
                                    hub.invalidate(&format!("/repos/{repo}/stats"));
                                    cx.notify();
                                }
                            }),
                        ))
                        .into_any_element(),
                    Load::Ready(v) => {
                        let weeks = v.list("");
                        let bars = weeks
                            .iter()
                            .map(|w| {
                                let secs = w.i("week");
                                (format!("{} 当周", date_from_secs(secs)), w.i("total"))
                            })
                            .collect();
                        widgets::col()
                            .gap_3()
                            .child(widgets::card().p_4().child(widgets::bar_chart(
                                "提交",
                                "每周提交数（近一年）",
                                bars,
                                140.0,
                            )))
                            .child(
                                widgets::row()
                                    .gap_6()
                                    .child(widgets::dim(format!(
                                        "{} 个打开的议题和拉取请求",
                                        info.i("open_issues_count")
                                    )))
                                    .child(widgets::dim(format!("磁盘占用 {} KB", info.i("size"))))
                                    .child(widgets::dim(format!(
                                        "创建于 {}",
                                        time::date(&info.s("created_at"))
                                    ))),
                            )
                            .into_any_element()
                    }
                    other => widgets::placeholder(&other),
                }
            }
        };
        widgets::col()
            .gap_3()
            .child(chips)
            .child(body)
            .into_any_element()
    }

    pub fn repo_settings(
        &mut self,
        repo: &str,
        info: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view_key = format!("settings.view:{repo}");
        let view = self.choice(&view_key, "general");
        let names = [
            ("general", "General"),
            ("access", "Collaborators"),
            ("teams", "Teams"),
            ("invites", "Invitations"),
            ("hooks", "Webhooks"),
            ("keys", "部署密钥"),
            ("secrets", "Secrets"),
            ("variables", "Variables"),
            ("environments", "Environments"),
            ("pages", "Pages"),
            ("rules", "Rulesets"),
            ("autolinks", "Autolinks"),
            ("actions", "Actions 权限"),
        ];
        let chips = widgets::chips(
            names
                .iter()
                .map(|(v, l)| (l.to_string(), view == *v, Act::choose(&view_key, *v)))
                .collect(),
        );
        let r = repo.to_string();
        let body = match view.as_str() {
            "access" => {
                let invite = FormSpec::new("添加协作者")
                    .submit("发送邀请")
                    .field(Field::text("username", "GitHub 用户名").required())
                    .field(Field::choice(
                        "权限",
                        "Role",
                        &[
                            ("pull", "Read"),
                            ("triage", "Triage"),
                            ("push", "Write"),
                            ("maintain", "Maintain"),
                            ("admin", "Admin"),
                        ],
                    ))
                    .build_with({
                        let r = r.clone();
                        move |v| {
                            Ok(Req::rest(
                                "PUT",
                                format!("/repos/{r}/collaborators/{}", enc(v.s("username").trim())),
                            )
                            .body(json!({ "permission": v.s("permission") }))
                            .ok("邀请已发送")
                            .inval(format!("/repos/{r}/invitations"))
                            .inval(format!("/repos/{r}/collaborators"))
                            .act())
                        }
                    })
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/collaborators"), move |u| {
                    let login = u.s("login");
                    let path = format!("/repos/{r}/collaborators/{login}");
                    let inval = format!("/repos/{r}/collaborators");
                    user_row(u)
                        .meta(u.s("role_name"))
                        .action(
                            "更改角色…",
                            FormSpec::new(format!("{login} 的角色"))
                                .field(Field::choice(
                                    "权限",
                                    "Role",
                                    &[
                                        ("pull", "Read"),
                                        ("triage", "Triage"),
                                        ("push", "Write"),
                                        ("maintain", "Maintain"),
                                        ("admin", "Admin"),
                                    ],
                                ))
                                .rest("PUT", path.clone())
                                .ok("角色已更新")
                                .inval(inval.clone())
                                .act(),
                        )
                        .danger(
                            "Remove",
                            Req::rest("DELETE", path)
                                .ok("协作者已移除")
                                .inval(inval)
                                .act()
                                .confirm(
                                    "移除协作者？",
                                    format!("{login} 将失去对此仓库的访问权限。"),
                                    "Remove",
                                ),
                        )
                })
                .empty("暂无协作者。")
                .people();
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-collab", "添加成员", invite)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "teams" => {
                let owner = repo.split('/').next().unwrap_or("").to_string();
                let add = FormSpec::new("添加团队")
                    .field(Field::text("slug", "团队 slug").required())
                    .field(Field::choice(
                        "权限",
                        "Role",
                        &[
                            ("pull", "Read"),
                            ("triage", "Triage"),
                            ("push", "Write"),
                            ("maintain", "Maintain"),
                            ("admin", "Admin"),
                        ],
                    ))
                    .build_with({
                        let (r, owner) = (r.clone(), owner.clone());
                        move |v| {
                            Ok(Req::rest(
                                "PUT",
                                format!("/orgs/{owner}/teams/{}/repos/{r}", v.s("slug")),
                            )
                            .body(json!({ "permission": v.s("permission") }))
                            .ok("团队已添加")
                            .inval(format!("/repos/{r}/teams"))
                            .act())
                        }
                    })
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/teams"), move |t| {
                    let slug = t.s("slug");
                    Row::new(t.s("name"))
                        .icon("people", widgets::gray())
                        .meta(format!("{}  ·  {}", t.s("permission"), t.s("description")))
                        .open(Act::Go(Route::Team {
                            org: owner.clone(),
                            slug: slug.clone(),
                        }))
                        .danger(
                            "Remove",
                            Req::rest("DELETE", format!("/orgs/{owner}/teams/{slug}/repos/{r}"))
                                .ok("团队已移除")
                                .inval(format!("/repos/{r}/teams"))
                                .act(),
                        )
                        .inline()
                })
                .empty("暂无可访问的团队（团队仅存在于组织仓库）。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-team", "添加团队", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "invites" => {
                let spec = ListSpec::new(format!("/repos/{repo}/invitations"), move |i| {
                    let id = i.i("id");
                    Row::new(i.s("invitee.login"))
                        .avatar(i.s("invitee.avatar_url"))
                        .meta(format!(
                            "{}  ·  invited {} by {}",
                            i.s("permissions"),
                            time::ago(&i.s("created_at")),
                            i.s("inviter.login")
                        ))
                        .action(
                            "更改角色…",
                            FormSpec::new("邀请角色")
                                .field(Field::choice(
                                    "权限",
                                    "Role",
                                    &[
                                        ("read", "Read"),
                                        ("triage", "Triage"),
                                        ("write", "Write"),
                                        ("maintain", "Maintain"),
                                        ("admin", "Admin"),
                                    ],
                                ))
                                .rest("PATCH", format!("/repos/{r}/invitations/{id}"))
                                .ok("邀请已更新")
                                .inval(format!("/repos/{r}/invitations"))
                                .act(),
                        )
                        .danger(
                            "取消邀请",
                            Req::rest("DELETE", format!("/repos/{r}/invitations/{id}"))
                                .ok("邀请已取消")
                                .inval(format!("/repos/{r}/invitations"))
                                .act(),
                        )
                })
                .empty("暂无待处理的邀请。");
                self.list(&spec, cx)
            }
            "hooks" => self.webhooks(&format!("/repos/{repo}/hooks"), cx),
            "keys" => {
                let add = FormSpec::new("添加部署密钥")
                    .submit("添加密钥")
                    .field(Field::text("title", "Title").required())
                    .field(Field::multiline("key", "公钥").required())
                    .field(Field::bool(
                        "read_only",
                        "只读（无写入权限）",
                        true,
                    ))
                    .rest("POST", format!("/repos/{repo}/keys"))
                    .ok("部署密钥已添加")
                    .inval(format!("/repos/{repo}/keys"))
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/keys"), move |k| {
                    Row::new(k.s("title"))
                        .icon("key", widgets::gray())
                        .meta(format!(
                            "{}  ·  added {}  ·  {}",
                            if k.b("read_only") {
                                "read-only"
                            } else {
                                "read/write"
                            },
                            time::ago(&k.s("created_at")),
                            json::clip(&k.s("key"), 40)
                        ))
                        .danger(
                            "Delete",
                            Req::rest("DELETE", format!("/repos/{r}/keys/{}", k.i("id")))
                                .ok("部署密钥已删除")
                                .inval(format!("/repos/{r}/keys"))
                                .act()
                                .confirm(
                                    "删除部署密钥？",
                                    "正在使用它的对象将失去访问权限。",
                                    "Delete",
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
                            .child(widgets::go_btn("add-key", "添加部署密钥", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "secrets" => {
                let scope_key = format!("secrets.scope:{repo}");
                let scope = self.choice(&scope_key, "actions");
                let base = format!("/repos/{repo}/{scope}/secrets");
                let add = secret_form(
                    "新建密钥",
                    format!("{base}/public-key"),
                    base.clone(),
                    base.clone(),
                    "",
                );
                let (b, k) = (base.clone(), format!("{base}/public-key"));
                let spec = ListSpec::new(base.clone(), move |s| {
                    let name = s.s("name");
                    Row::new(name.clone())
                        .icon("lock", widgets::gray())
                        .meta(format!("更新于 {}", time::ago(&s.s("updated_at"))))
                        .action(
                            "Update…",
                            secret_form("更新密钥", k.clone(), b.clone(), b.clone(), &name),
                        )
                        .danger(
                            "Delete",
                            Req::rest("DELETE", format!("{b}/{name}"))
                                .ok("密钥已删除")
                                .inval(b.clone())
                                .act()
                                .confirm(
                                    "删除密钥？",
                                    format!("使用 {name} 的工作流将不再收到它。"),
                                    "Delete",
                                ),
                        )
                })
                .items("secrets")
                .empty("暂无密钥。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::chips(vec![
                                ("Actions".into(), scope == "actions", Act::choose(&scope_key, "actions")),
                                ("Dependabot".into(), scope == "dependabot", Act::choose(&scope_key, "dependabot")),
                                ("Codespaces".into(), scope == "codespaces", Act::choose(&scope_key, "codespaces")),
                            ]))
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-secret", "新建密钥", add)),
                    )
                    .child(widgets::faint("发送前，值会先用仓库公钥在本机加密。"))
                    .child(list)
                    .into_any_element()
            }
            "variables" => self.variables(&format!("/repos/{repo}/actions/variables"), cx),
            "environments" => {
                let add = FormSpec::new("新建环境")
                    .submit("配置环境")
                    .field(Field::text("name", "Name").required())
                    .field(Field::number("wait_timer", "等待时间（分钟）"))
                    .field(
                        Field::list("reviewers", "必需评审人")
                            .hint("用户 ID，以逗号分隔（可选）。"),
                    )
                    .build_with({
                        let r = r.clone();
                        move |v| {
                            let mut body = json!({});
                            if let Ok(n) = v.s("wait_timer").trim().parse::<i64>() {
                                body["wait_timer"] = json!(n);
                            }
                            let reviewers: Vec<Value> = v
                                .items("reviewers")
                                .iter()
                                .filter_map(|id| id.parse::<i64>().ok())
                                .map(|id| json!({ "type": "User", "id": id }))
                                .collect();
                            if !reviewers.is_empty() {
                                body["reviewers"] = Value::Array(reviewers);
                            }
                            Ok(Req::rest(
                                "PUT",
                                format!("/repos/{r}/environments/{}", enc(v.s("name").trim())),
                            )
                            .body(body)
                            .ok("环境已保存")
                            .inval(format!("/repos/{r}/environments"))
                            .act())
                        }
                    })
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/environments"), move |e| {
                    let name = e.s("name");
                    let rules: Vec<String> = e
                        .list("protection_rules")
                        .iter()
                        .map(|p| p.s("type"))
                        .collect();
                    let base = format!("/repos/{r}/environments/{}", enc(&name));
                    Row::new(name.clone())
                        .icon("deploy", widgets::gray())
                        .meta(if rules.is_empty() {
                            "暂无保护规则".to_string()
                        } else {
                            rules.join(", ")
                        })
                        .action(
                            "Secrets…",
                            secret_form(
                                &format!("为 {name} 新建密钥"),
                                format!("{base}/secrets/public-key"),
                                format!("{base}/secrets"),
                                base.clone(),
                                "",
                            ),
                        )
                        .action(
                            "添加变量…",
                            FormSpec::new(format!("为 {name} 新建变量"))
                                .field(Field::text("name", "Name").required())
                                .field(Field::multiline("value", "Value").required())
                                .rest("POST", format!("{base}/variables"))
                                .ok("变量已创建")
                                .inval(base.clone())
                                .act(),
                        )
                        .danger(
                            "Delete",
                            Req::rest("DELETE", base)
                                .ok("环境已删除")
                                .inval(format!("/repos/{r}/environments"))
                                .act()
                                .confirm(
                                    "删除环境？",
                                    format!(
                                        "{name} 及其密钥和保护规则将被移除。"
                                    ),
                                    "Delete",
                                ),
                        )
                })
                .items("environments")
                .empty("暂无环境。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-env", "新建环境", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "pages" => self.pages_settings(repo, info, cx),
            "rules" => {
                let spec = ListSpec::new(format!("/repos/{repo}/rulesets"), move |s| {
                    Row::new(s.s("name"))
                        .icon("shield", widgets::gray())
                        .meta(format!("{}  ·  {}  ·  {}", s.s("target"), s.s("enforcement"), s.s("source_type")))
                        .open(Act::Url(format!("{}/{r}/rules/{}", api::WEB, s.i("id"))))
                        .action(
                            if s.s("enforcement") == "active" { "Disable" } else { "Enable" },
                            Req::rest("PUT", format!("/repos/{r}/rulesets/{}", s.i("id")))
                                .body(json!({ "enforcement": if s.s("enforcement") == "active" { "disabled" } else { "active" } }))
                                .ok("规则集已更新")
                                .inval(format!("/repos/{r}/rulesets"))
                                .act(),
                        )
                        .danger(
                            "Delete",
                            Req::rest("DELETE", format!("/repos/{r}/rulesets/{}", s.i("id"))).ok("规则集已删除").inval(format!("/repos/{r}/rulesets")).act().confirm(
                                "删除规则集？",
                                "其规则将立即停止生效。",
                                "Delete",
                            ),
                        )
                })
                .empty("暂无规则集。分支保护规则在“分支”页签中管理。");
                self.list(&spec, cx)
            }
            "autolinks" => {
                let add = FormSpec::new("添加自动链接引用")
                    .field(
                        Field::text("key_prefix", "引用前缀")
                            .required()
                            .hint("如 TICKET-"),
                    )
                    .field(
                        Field::text("url_template", "目标 URL")
                            .required()
                            .hint("Must contain <num>, e.g. https://example.com/ticket?q=<num>"),
                    )
                    .field(Field::bool(
                        "is_alphanumeric",
                        "字母数字引用",
                        true,
                    ))
                    .rest("POST", format!("/repos/{repo}/autolinks"))
                    .ok("自动链接已添加")
                    .inval(format!("/repos/{repo}/autolinks"))
                    .act();
                let spec = ListSpec::new(format!("/repos/{repo}/autolinks"), move |a| {
                    Row::new(a.s("key_prefix"))
                        .icon("link", widgets::gray())
                        .meta(a.s("url_template"))
                        .danger(
                            "Delete",
                            Req::rest("DELETE", format!("/repos/{r}/autolinks/{}", a.i("id")))
                                .ok("自动链接已删除")
                                .inval(format!("/repos/{r}/autolinks"))
                                .act(),
                        )
                })
                .unpaged()
                .empty("暂无自动链接引用。");
                let list = self.list(&spec, cx);
                widgets::col()
                    .gap_3()
                    .child(
                        widgets::row()
                            .child(widgets::spacer())
                            .child(widgets::go_btn("add-autolink", "添加自动链接", add)),
                    )
                    .child(list)
                    .into_any_element()
            }
            "actions" => {
                let perms = self.fetch(&format!("/repos/{repo}/actions/permissions"), cx);
                let workflow =
                    self.fetch(&format!("/repos/{repo}/actions/permissions/workflow"), cx);
                let mut card = widgets::card().p_4().gap_2();
                if let Some(v) = perms.ready() {
                    card = card
                        .child(
                            widgets::row()
                                .child(div().flex_1().child("Actions 已启用"))
                                .child(widgets::dim(v.s("enabled"))),
                        )
                        .child(
                            widgets::row()
                                .child(div().flex_1().child("允许的 Actions"))
                                .child(widgets::dim(v.s("allowed_actions"))),
                        );
                }
                if let Some(v) = workflow.ready() {
                    card = card
                        .child(
                            widgets::row()
                                .child(div().flex_1().child("默认 GITHUB_TOKEN 权限"))
                                .child(widgets::dim(v.s("default_workflow_permissions"))),
                        )
                        .child(
                            widgets::row()
                                .child(div().flex_1().child("允许 Actions 批准拉取请求"))
                                .child(widgets::dim(v.s("can_approve_pull_request_reviews"))),
                        );
                }
                let edit = FormSpec::new("Actions 权限")
                    .field(Field::bool(
                        "已启用",
                        "在此仓库中允许 GitHub Actions",
                        perms.ready().map(|v| v.b("enabled")).unwrap_or(true),
                    ))
                    .field(
                        Field::choice(
                            "allowed_actions",
                            "允许的 Actions",
                            &[
                                ("all", "All"),
                                ("local_only", "仅本地"),
                                ("selected", "Selected"),
                            ],
                        )
                        .value(
                            perms
                                .ready()
                                .map(|v| v.s("allowed_actions"))
                                .unwrap_or_else(|| "all".into()),
                        ),
                    )
                    .rest("PUT", format!("/repos/{repo}/actions/permissions"))
                    .ok("Saved")
                    .inval(format!("/repos/{repo}/actions/permissions"))
                    .act();
                let token = FormSpec::new("工作流权限")
                    .field(
                        Field::choice(
                            "default_workflow_permissions",
                            "GITHUB_TOKEN 默认值",
                            &[
                                ("read", "读取仓库内容"),
                                ("write", "读写"),
                            ],
                        )
                        .value(
                            workflow
                                .ready()
                                .map(|v| v.s("default_workflow_permissions"))
                                .unwrap_or_else(|| "read".into()),
                        ),
                    )
                    .field(Field::bool(
                        "can_approve_pull_request_reviews",
                        "允许 Actions 创建并批准拉取请求",
                        workflow
                            .ready()
                            .map(|v| v.b("can_approve_pull_request_reviews"))
                            .unwrap_or(false),
                    ))
                    .rest("PUT", format!("/repos/{repo}/actions/permissions/workflow"))
                    .ok("Saved")
                    .inval(format!("/repos/{repo}/actions/permissions"))
                    .act();
                widgets::col()
                    .gap_3()
                    .child(card)
                    .child(
                        widgets::row()
                            .child(widgets::btn(
                                "edit-actions",
                                "编辑 Actions 权限",
                                edit,
                            ))
                            .child(widgets::btn(
                                "edit-token",
                                "编辑工作流权限",
                                token,
                            )),
                    )
                    .into_any_element()
            }
            _ => self.general_settings(repo, info, cx),
        };
        widgets::col()
            .gap_3()
            .child(chips)
            .child(body)
            .into_any_element()
    }

    /// Webhooks for a repository or an organization (`base` = .../hooks).
    pub fn webhooks(&mut self, base: &str, cx: &mut Context<Self>) -> AnyElement {
        let hook_fields = |v: &Value| {
            vec![
                Field::text("config.url", "载荷 URL")
                    .value(v.s("config.url"))
                    .required(),
                Field::choice(
                    "config.content_type",
                    "内容类型",
                    &[
                        ("json", "application/json"),
                        ("form", "application/x-www-form-urlencoded"),
                    ],
                )
                .value(if v.s("config.content_type").is_empty() {
                    "json".to_string()
                } else {
                    v.s("config.content_type")
                }),
                Field::secret("config.secret", "Secret"),
                Field::list("events", "Events")
                    .value(if v.list("events").is_empty() {
                        "push".to_string()
                    } else {
                        v.list("events")
                            .iter()
                            .filter_map(|e| e.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .hint("push, pull_request, issues, release, workflow_run, * …"),
                Field::bool("active", "Active", v.b("active") || v.is_null()),
            ]
        };
        let add = FormSpec::new("添加 Webhook")
            .submit("添加 Webhook")
            .fields(hook_fields(&Value::Null))
            .rest("POST", base.to_string())
            .extra(json!({ "name": "web" }))
            .ok("Webhook 已添加")
            .inval(base.to_string())
            .act();
        let b = base.to_string();
        let spec = ListSpec::new(base.to_string(), move |h| {
            let id = h.i("id");
            let path = format!("{b}/{id}");
            Row::new(h.s("config.url"))
                .icon(
                    "Webhook",
                    if h.b("active") {
                        widgets::green()
                    } else {
                        widgets::gray()
                    },
                )
                .meta(format!(
                    "{}  ·  最后响应 {} {}",
                    h.list("events")
                        .iter()
                        .filter_map(|e| e.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    h.s("last_response.code"),
                    h.s("last_response.status")
                ))
                .action(
                    "Edit…",
                    FormSpec::new("编辑 Webhook")
                        .fields(hook_fields(h))
                        .rest("PATCH", path.clone())
                        .ok("Webhook 已保存")
                        .inval(b.clone())
                        .act(),
                )
                .action(
                    "Ping",
                    Req::rest("POST", format!("{path}/pings"))
                        .ok("Ping 已发送")
                        .inval(b.clone())
                        .act(),
                )
                .action(
                    "测试推送",
                    Req::rest("POST", format!("{path}/tests"))
                        .ok("测试推送已发送")
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", path)
                        .ok("Webhook 已删除")
                        .inval(b.clone())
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
                    .child(widgets::go_btn("add-hook", "添加 Webhook", add)),
            )
            .child(list)
            .into_any_element()
    }

    /// Actions variables for a repository or organization.
    pub fn variables(&mut self, base: &str, cx: &mut Context<Self>) -> AnyElement {
        let add = FormSpec::new("新建变量")
            .field(Field::text("name", "Name").required())
            .field(Field::multiline("value", "Value").required())
            .rest("POST", base.to_string())
            .map({
                let org = base.starts_with("/orgs/");
                move |mut body, _| {
                    if org {
                        body["visibility"] = json!("private");
                    }
                    body
                }
            })
            .ok("变量已创建")
            .inval(base.to_string())
            .act();
        let b = base.to_string();
        let spec = ListSpec::new(base.to_string(), move |v| {
            let name = v.s("name");
            let path = format!("{b}/{name}");
            Row::new(name.clone())
                .icon("code", widgets::gray())
                .meta(json::clip(&v.s("value"), 80))
                .action(
                    "Edit…",
                    FormSpec::new(format!("编辑 {name}"))
                        .field(
                            Field::multiline("value", "Value")
                                .value(v.s("value"))
                                .required(),
                        )
                        .rest("PATCH", path.clone())
                        .ok("变量已保存")
                        .inval(b.clone())
                        .act(),
                )
                .danger(
                    "Delete",
                    Req::rest("DELETE", path)
                        .ok("变量已删除")
                        .inval(b.clone())
                        .act()
                        .confirm(
                            "删除变量？",
                            format!("{name} 将被移除。"),
                            "Delete",
                        ),
                )
        })
        .items("variables")
        .empty("暂无变量。");
        let list = self.list(&spec, cx);
        widgets::col()
            .gap_3()
            .child(
                widgets::row()
                    .child(widgets::spacer())
                    .child(widgets::go_btn("add-var", "新建变量", add)),
            )
            .child(list)
            .into_any_element()
    }

    fn pages_settings(&mut self, repo: &str, info: &Value, cx: &mut Context<Self>) -> AnyElement {
        let path = format!("/repos/{repo}/pages");
        let load = self.fetch(&path, cx);
        let enable = FormSpec::new("使用 GitHub Pages 发布")
            .submit("启用 Pages")
            .field(Field::choice(
                "build_type",
                "Source",
                &[
                    ("legacy", "从分支部署"),
                    ("workflow", "GitHub Actions"),
                ],
            ))
            .field(Field::text("source.branch", "Branch").value(info.s("default_branch")))
            .field(Field::choice(
                "source.path",
                "Folder",
                &[("/", "/ (root)"), ("/docs", "/docs")],
            ))
            .rest("POST", path.clone())
            .ok("Pages 已启用")
            .inval(path.clone())
            .act();
        match load {
            Load::Ready(v) => {
                let edit = FormSpec::new("Pages 设置")
                    .field(
                        Field::text("cname", "自定义域名")
                            .value(v.s("cname"))
                            .keep_empty(),
                    )
                    .field(Field::bool(
                        "https_enforced",
                        "强制 HTTPS",
                        v.b("https_enforced"),
                    ))
                    .field(
                        Field::choice(
                            "build_type",
                            "Source",
                            &[
                                ("legacy", "从分支部署"),
                                ("workflow", "GitHub Actions"),
                            ],
                        )
                        .value(v.s("build_type")),
                    )
                    .field(Field::text("source.branch", "Branch").value(v.s("source.branch")))
                    .field(
                        Field::choice(
                            "source.path",
                            "Folder",
                            &[("/", "/ (root)"), ("/docs", "/docs")],
                        )
                        .value(v.s("source.path")),
                    )
                    .rest("PUT", path.clone())
                    .ok("Pages 设置已保存")
                    .inval(path.clone())
                    .act();
                widgets::card()
                    .p_4()
                    .gap_2()
                    .child(
                        widgets::row()
                            .child(icon("globe", 16.0, widgets::green()))
                            .child(widgets::h3("站点已上线"))
                            .child(
                                crate::ui::Link::new("pages-url", v.s("html_url"))
                                    .url(v.s("html_url")),
                            ),
                    )
                    .child(widgets::dim(format!(
                        "Status: {}  ·  Source: {} {}",
                        v.s("status"),
                        v.s("source.branch"),
                        v.s("source.path")
                    )))
                    .child(
                        widgets::row()
                            .child(widgets::btn("edit-pages", "编辑设置", edit))
                            .child(widgets::btn(
                                "build-pages",
                                "请求构建",
                                Req::rest("POST", format!("{path}/builds"))
                                    .ok("已请求构建")
                                    .inval(path.clone())
                                    .act(),
                            ))
                            .child(widgets::danger(
                                "disable-pages",
                                "Unpublish",
                                Req::rest("DELETE", path.clone())
                                    .ok("Pages 已禁用")
                                    .inval(path.clone())
                                    .act()
                                    .confirm(
                                        "取消发布站点？",
                                        "站点将下线。",
                                        "Unpublish",
                                    ),
                            )),
                    )
                    .into_any_element()
            }
            Load::Loading => widgets::loading(),
            Load::Failed(_) => widgets::card()
                .p_4()
                .gap_2()
                .child(widgets::dim(
                    "此仓库未启用 GitHub Pages。",
                ))
                .child(div().child(widgets::go_btn("enable-pages", "启用 Pages", enable)))
                .into_any_element(),
        }
    }

    fn general_settings(
        &mut self,
        repo: &str,
        info: &Value,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette();
        let path = format!("/repos/{repo}");
        let edit = FormSpec::new("仓库设置")
            .width(640.0)
            .field(
                Field::text("name", "仓库名称")
                    .value(info.s("name"))
                    .required(),
            )
            .field(
                Field::text("description", "Description")
                    .value(info.s("description"))
                    .keep_empty(),
            )
            .field(
                Field::text("homepage", "Website")
                    .value(info.s("homepage"))
                    .keep_empty(),
            )
            .field(Field::text("default_branch", "默认分支").value(info.s("default_branch")))
            .field(Field::bool(
                "is_template",
                "模板仓库",
                info.b("is_template"),
            ))
            .field(Field::bool("has_issues", "Issues", info.b("has_issues")))
            .field(Field::bool(
                "has_projects",
                "Projects",
                info.b("has_projects"),
            ))
            .field(Field::bool("has_wiki", "Wiki", info.b("has_wiki")))
            .field(Field::bool(
                "has_discussions",
                "Discussions",
                info.b("has_discussions"),
            ))
            .field(Field::bool(
                "allow_merge_commit",
                "允许合并提交",
                info.b("allow_merge_commit"),
            ))
            .field(Field::bool(
                "allow_squash_merge",
                "允许压缩合并",
                info.b("allow_squash_merge"),
            ))
            .field(Field::bool(
                "allow_rebase_merge",
                "允许变基合并",
                info.b("allow_rebase_merge"),
            ))
            .field(Field::bool(
                "allow_auto_merge",
                "允许自动合并",
                info.b("allow_auto_merge"),
            ))
            .field(Field::bool(
                "allow_update_branch",
                "始终建议更新拉取请求分支",
                info.b("allow_update_branch"),
            ))
            .field(Field::bool(
                "delete_branch_on_merge",
                "自动删除源分支",
                info.b("delete_branch_on_merge"),
            ))
            .field(Field::bool(
                "web_commit_signoff_required",
                "要求贡献者对网页提交签名确认",
                info.b("web_commit_signoff_required"),
            ))
            .rest("PATCH", path.clone())
            .ok("设置已保存")
            .inval(path.clone())
            .then(|hub, value, cx| {
                let full = value.s("full_name");
                if let Some(r) = hub.route.repo() {
                    if r != full && !full.is_empty() {
                        hub.go(
                            Route::Repo {
                                repo: full,
                                tab: crate::hub::RepoTab::Settings,
                            },
                            cx,
                        );
                    }
                }
            })
            .act();
        let topics = FormSpec::new("Topics")
            .field(
                Field::list("names", "Topics")
                    .value(
                        info.list("topics")
                            .iter()
                            .filter_map(|t| t.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .keep_empty(),
            )
            .rest("PUT", format!("{path}/topics"))
            .ok("主题已保存")
            .inval(path.clone())
            .act();
        let private = info.b("private");
        let visibility = Req::rest("PATCH", path.clone())
            .body(json!({ "private": !private }))
            .ok("可见性已更改")
            .inval(path.clone())
            .act()
            .confirm(
                if private {
                    "将此仓库设为公开？"
                } else {
                    "将此仓库设为私有？"
                },
                if private {
                    "所有人都能看到代码、议题和历史记录。"
                } else {
                    "无访问权限者的星标和关注将被移除。"
                },
                "更改可见性",
            );
        let archived = info.b("archived");
        let archive = Req::rest("PATCH", path.clone())
            .body(json!({ "archived": !archived }))
            .ok(if archived {
                "仓库已取消归档"
            } else {
                "仓库已归档"
            })
            .inval(path.clone())
            .act()
            .confirm(
                if archived {
                    "取消归档此仓库？"
                } else {
                    "归档此仓库？"
                },
                "已归档的仓库为只读。",
                if archived { "Unarchive" } else { "Archive" },
            );
        let transfer = FormSpec::new("转移所有权")
            .submit("转移仓库")
            .danger()
            .note("将此仓库转移给其他用户，或你有权创建仓库的组织。")
            .field(Field::text("new_owner", "新所有者").required())
            .field(Field::text("new_name", "新名称（可选）"))
            .rest("POST", format!("{path}/transfer"))
            .ok("转移已开始")
            .act();
        let name = info.s("name");
        let delete = FormSpec::new(format!("删除 {repo}"))
            .submit("删除此仓库")
            .danger()
            .note("此操作将永久删除仓库、Wiki、议题、评论、软件包、密钥、工作流运行和团队权限，且无法撤销。")
            .field(Field::text("confirm", format!("输入“{repo}”以确认").as_str()).required())
            .build_with({
                let repo = repo.to_string();
                move |v| {
                    if v.s("confirm").trim() != repo {
                        return Err("名称不匹配。".into());
                    }
                    Ok(Req::rest("DELETE", format!("/repos/{repo}"))
                        .ok("仓库已删除")
                        .inval("/user/repos")
                        .then(|hub, _, cx| hub.go(Route::Repos, cx))
                        .act())
                }
            })
            .act();
        let _ = name;
        let danger_row = |title: &str, text: &str, button: AnyElement| {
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
                    .child(widgets::dim(
                        "名称、描述、功能、合并选项和分支默认值。",
                    ))
                    .child(
                        widgets::row()
                            .child(widgets::primary("edit-settings", "编辑设置", edit))
                            .child(widgets::btn("edit-topics", "编辑主题", topics)),
                    ),
            )
            .child(widgets::h2("危险区域"))
            .child(
                widgets::card()
                    .border_color(rgb(widgets::red()))
                    .child(danger_row(
                        "更改可见性",
                        if private {
                            "此仓库为私有。"
                        } else {
                            "此仓库为公开。"
                        },
                        widgets::danger("可见性", "更改可见性", visibility)
                            .into_any_element(),
                    ))
                    .child(danger_row(
                        "转移所有权",
                        "将此仓库移至其他用户或组织。",
                        widgets::danger("转移", "Transfer", transfer).into_any_element(),
                    ))
                    .child(danger_row(
                        if archived {
                            "取消归档此仓库"
                        } else {
                            "归档此仓库"
                        },
                        "将此仓库标记为已归档且只读。",
                        widgets::danger(
                            "archive",
                            if archived { "Unarchive" } else { "Archive" },
                            archive,
                        )
                        .into_any_element(),
                    ))
                    .child(danger_row(
                        "删除此仓库",
                        "一旦删除将无法恢复。",
                        widgets::danger("delete-repo", "删除此仓库", delete)
                            .into_any_element(),
                    )),
            )
            .into_any_element()
    }
}

/// "Mar 5, 2024" from seconds since the epoch.
pub fn date_from_secs(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    time::date(&format!("{y:04}-{m:02}-{d:02}T00:00:00Z"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates_from_seconds() {
        assert_eq!(super::date_from_secs(0), "Jan 1, 1970");
        assert_eq!(super::date_from_secs(951_868_800), "Mar 1, 2000");
    }
}
