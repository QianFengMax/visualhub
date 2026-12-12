# 中文版维护手册

本仓库是 [IAmJSD/visualhub](https://github.com/IAmJSD/visualhub) 的 fork，做了两件事：

1. **编译原生 Windows ARM64 版本**（上游只发 x86_64）
2. **界面汉化**（上游没有 i18n 层，中文是直接替换字符串字面量）

这份文档记录怎么做，以及**踩过的所有坑**。上游更新后照着做即可。

---

## 一、仓库与工作流

| 项 | 值 |
|---|---|
| fork 仓库 | `QianFengMax/visualhub` |
| 上游 | `IAmJSD/visualhub` |
| 编译工作流 | `.github/workflows/windows-arm64.yml` |
| Runner | `windows-11-arm`（GitHub 原生 ARM64 机器） |
| 产物 | `visualhub-windows-arm64.exe` + `VisualHub-<版本>-setup-arm64.exe` |

### 工作流为什么能原生编译

`windows-11-arm` 镜像**自带**：
- Rust 1.99+（且默认 target 就是 `aarch64-pc-windows-msvc`）
- VS2022 ARM64 工具链（`Microsoft.VisualStudio.Component.VC.Tools.ARM64`）
- Windows SDK 10.0.26100
- LLVM 22、NSIS 3.10

所以**不需要交叉编译**，也不需要 `--target` 参数。

### 唯一需要特殊处理的：libclang

`gpui` 的 build script 用 `bindgen`，需要 `libclang.dll`，但镜像没把它加进 PATH。工作流里有一步专门找它并写入 `LIBCLANG_PATH`。

> 注意：镜像历史上从 VS2022 换到过 VS2026，所以查找路径用了通配符 `Microsoft Visual Studio\*\*\VC\Tools\Llvm\*\bin\libclang.dll`。如果哪天又变了，改这一处。

---

## 二、上游更新后怎么合

```powershell
cd C:\Users\sheng\AIWORK\visualhub

# 1. 加上游
git remote add upstream https://github.com/IAmJSD/visualhub.git   # 只需一次

# 2. 拉上游
git fetch upstream
git log --oneline HEAD..upstream/main        # 看有哪些新提交

# 3. 合并（大概率有冲突，见下节）
git merge upstream/main
```

### 冲突处理原则

汉化直接改了英文原文，所以**上游改过的同一行会冲突**。原则：

- **优先保留上游的新逻辑**，然后把新出现的英文文案补翻
- 汉化过的行如果上游没动，直接保留汉化版

---

## 三、汉化的核心规则（最重要）

### 3.1 判断标准：这字符串是给人看的，还是给机器用的？

**只有给人看的才翻。** 给机器用的一个都不能动。

| 该翻（UI 文案） | 不能翻（机器值） |
|---|---|
| 按钮、菜单、标题、空状态 | API 字段名、URL 参数值 |
| 错误提示、确认弹窗 | OAuth scope、HTTP 头 |
| 表单的 label（第 2 个参数） | 表单的 key（第 1 个参数） |
| 状态徽章的显示文字 | 状态枚举值（`open`/`closed`） |

### 3.2 已确认的「不能翻」清单

按踩坑次数排序，**每一条都真实导致过故障**：

#### ① `self.choice()` / `Act::choose()` 的值（第 2 个参数）

```rust
// 错：值变中文后，match 匹配不上，URL 里也会出现中文
let sort = self.choice("repos.sort", "已推送");
Act::choose("repos.tab", "你的");

// 对
let sort = self.choice("repos.sort", "pushed");
Act::choose("repos.tab", "yours");
```

**后果**：仓库页 URL 变成 `?sort=已推送` → GitHub 返回 **400 Bad Request**，页面空白。

涉及：`repos.tab` `repos.kind` `repos.sort` `gists.tab` `notif.filter`
`search.kind` `settings.section` `todos.state` `todos.type` `newgist.public`

#### ② `Field::*` 的第 1 个参数（API 字段名）

```rust
// 错
Field::text("仓库名称", "仓库名称")
// 对：第 1 个是提交给 GitHub 的 key，第 2 个才是显示文本
Field::text("name", "仓库名称")
```

**后果**：表单提交时字段名错误，GitHub 忽略或报错。

#### ③ 三元表达式的分支返回值（最隐蔽！）

```rust
// 错：值被拼进 URL
format!("/user/starred?sort={}", if sort == "pushed" { "已更新" } else { "已创建" })
// 对
format!("/user/starred?sort={}", if sort == "pushed" { "updated" } else { "created" })
```

**后果**：星标页**必现 400**。这类最难发现，因为它在 `format!` 里，不在函数参数位置。

#### ④ 状态映射表的第 1 个元素

```rust
// 错
"SUCCESSFUL" => ("已完成", "成功"),
// 对：第 1 个是内部状态，第 2 个是显示文字
"SUCCESSFUL" => ("completed", "成功"),
```

**后果**：Actions 流水线状态永远显示不出正确值。

#### ⑤ 图标名

```rust
// 错：图标名必须与 assets/icons/*.svg 文件名精确匹配
IconButton::new("新建", "加号")
.icon("播放")
// 对
IconButton::new("新建", "plus")
.icon("play")
```

**后果**：图标全部不显示。`ibtn(标签, 图标, ...)` 的第 2 个参数是图标名。

#### ⑥ 元组 `(值, 标签)` 的第 1 个元素

```rust
// 错
("误报", "误报"), ("低", "Low"), ("npm" 变 ("Npm", ...)
// 对
("false positive", "误报"), ("low", "Low"), ("npm", "Npm")
```

涉及：告警忽略原因、漏洞等级、包生态、排序选项、关闭原因等。

#### ⑦ 命令行参数

```rust
// 错
.args(["auth", "刷新", "--hostname", ...])
// 对
.args(["auth", "refresh", "--hostname", ...])
```

**后果**：`gh` 报 `unknown flag: --hostname`，权限申请完全失效。

同理：`xdg-mime` 的 `"default"`。

#### ⑧ OAuth scope 名

```rust
// 错
("仓库", "仓库、议题、拉取请求与通知")
// 对：第 1 个是 GitHub 认识的 scope 名
("repo", "仓库、议题、拉取请求与通知")
```

**后果**：权限申请失败。

#### ⑨ 协议/查询关键字

`" AND "`（Bitbucket 查询连接词）、`is:open is:pr`（搜索语法）、
GraphQL 片段、HTTP 头名。

#### ⑩ 用于比较的字符串

```rust
// 比较的双方必须同时改，或同时不改
let watching = "关注中";   // 赋值
watching == "关注中"       // 比较 —— 一致才正确
```

> 这类只要**赋值和比较成对**就没问题。`repo.rs` 的 watch 状态就是这种，已正确。

### 3.3 文件与命令速查

| 位置 | 说明 |
|---|---|
| `scopes.rs` | OAuth scope 表（第 1 列英文） |
| `screens/repos.rs` | 仓库页，`sort`/`tab` 值最容易搞错 |
| `screens/home.rs` | 通知筛选 |
| `*shape.rs` | 状态映射表（第 1 个元素英文） |
| `widgets.rs` | `UI` 常量（中文字体） |

---

## 四、中文字体

`src/widgets.rs` 里定义了 `UI` 常量，`shell.rs` 的根节点应用它：

```rust
pub const UI: &str = "Microsoft YaHei UI";   // Windows
```

GPUI 在 Windows 上走 DirectWrite，`GetSystemFontFallback()` 会自动为缺失字形找备用字体，
但**显式指定带 CJK 的字体更稳妥**（避免中文变方框）。

---

## 五、出包与验收

### 触发编译

源码推送后**自动触发**（工作流已监听 `src/**` 等路径）。
也可手动：

```powershell
gh workflow run windows-arm64.yml -R QianFengMax/visualhub --ref main
```

### 下载产物

`gh run download` 走 Azure blob，本机常失败。用 API 更稳：

```powershell
$tok = gh auth token
$runId = <运行ID>
$artId = (gh api repos/QianFengMax/visualhub/actions/runs/$runId/artifacts | ConvertFrom-Json).artifacts[0].id
Invoke-WebRequest -Uri "https://api.github.com/repos/QianFengMax/visualhub/actions/artifacts/$artId/zip" `
  -Headers @{Authorization="Bearer $tok";'User-Agent'='gh';Accept='application/vnd.github+json'} `
  -OutFile out.zip -UseBasicParsing
```

### 验收三步

1. **架构校验**（PE 头必须是 `0xAA64`）

```powershell
$b=[IO.File]::ReadAllBytes($exe); $pe=[BitConverter]::ToInt32($b,0x3C)
"0x{0:X4}" -f [BitConverter]::ToUInt16($b,$pe+4)   # 应为 0xAA64
```

2. **运行校验**：加载的 `ntdll`/`kernel32` 也应是 `0xAA64`（证明非 x64 模拟）

3. **界面校验**：窗口标题应为「主页 · VisualHub」，侧边栏全中文、无方框

### 安装

```powershell
Get-Process visualhub* | Stop-Process -Force
Copy-Item <新exe> 'C:\Program Files\VisualHub\visualhub.exe' -Force
```

> 若提示文件被占用，先强杀 `visualhub.exe` 再复制。

---

## 六、排障：页面报错怎么定位

**开日志抓真实请求 URL**（界面里 URL 会脱敏成 `******`，日志文件里是完整的）：

```powershell
Get-Process visualhub* | Stop-Process -Force
$env:RUST_LOG='ureq=debug'
& 'C:\Program Files\VisualHub\visualhub.exe' 2> "$env:TEMP\vh.log"
# 复现问题后看日志
Get-Content "$env:TEMP\vh.log" | Select-String 'status: 4\d\d'
```

- 日志里 `status: 400` + `content-type: text/html` → **URL 参数非法**（八成是中文值）
- `os error 11001` / `Connection refused` → **网络/DNS 瞬断**，重启可恢复
- `avatars.githubusercontent.com` 400 → 头像加载失败，不影响功能

### 网络问题（本机特有）

这台机器 `github.com:443` 间歇性被重置，但 `api.github.com` 一直可用：

| 操作 | 走哪个域名 | 是否可用 |
|---|---|---|
| API 请求 | api.github.com | ✅ 稳定 |
| `git push/fetch` | github.com | ⚠️ 间歇失败 |
| `gh auth refresh` | github.com | ❌ 需网络稳定 |

**git 不通时用 API 推送**：建 blob → tree → commit → 更新 ref 四步
（本会话就是这么推的）。

`gh auth refresh` 需要**持续在线几十秒**完成轮询，网络抖动会白跑。

---

## 七、汉化工作量参考

| 项 | 数量 |
|---|---|
| 改动源文件 | 70 个 |
| 文案条目 | 约 2200 处 |
| 已修复的技术值 bug | 9 大类、40+ 处 |

**扫描建议**：先全量提取，再逐条判断。判断不准时，**宁可保留英文**——
中文没翻只是不美观，机器值翻错会直接让功能失效。

---

## 八、本会话踩坑总结（写给未来的自己）

1. **第一轮只扫了「函数参数位置」**，漏掉了 `format!` 三元分支、`match` 分支值、
   元组第 1 元素、状态映射表 —— 这些才是真正致命的
2. **同一个英文词在不同位置含义不同**：`"updated"` 在 URL 参数里是值，
   在界面上是文案 `已更新`。不能按「词」判断，要按「位置」判断
3. **编译产物没装进 Program Files** 导致用户看到旧版，浪费了一轮排查
   —— 每次出包后**务必确认哈希一致**
4. **验证要看到真实请求 URL**，界面报错信息往往看不出根因
