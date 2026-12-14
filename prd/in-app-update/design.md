# 应用内下载更新 · 设计文档

## 1. 现状与参考实现

本项目：

- `workspace/update_checker.rs` 只用 GitHub `/releases/latest` 取 `tag_name` 与 `html_url`，不解析资产。
- 关于页（`settings_window/about_section.rs`）在自己的 `SettingsView` 任务里做手动检查。
- 顶部横幅（`workspace/layout.rs#render_update_banner`）读取 `Workspace.update_notification`。
- 两处「下载」按钮都调用 `cx.open_url`。

参考项目 `clippi`：

- `services/update.rs` 解析 Release 资产（Windows `*_x64-setup.exe`、macOS `.dmg`）并带上大小与校验地址。
- `services/downloader.rs` 用 `ureq` 同步流式下载，回调百分比，校验 SHA256。
- `services/updater.rs` 串起「下载 → 校验 → 准备 → 就绪」，由 UI 在用户点「立即重启」后启动 NSIS 安装包。
- 状态保存在 `UpdatePhase`，UI 按阶段切换按钮。

差异与取舍：

| 点 | clippi | 本项目采用 | 原因 |
|---|---|---|---|
| HTTP | `ureq` + 后台线程 | gpui `HttpClient` + `AsyncApp` 任务 | 不新增依赖，下载任务跟随后台执行器 |
| 校验 | Release 附 `.sha256` | 只校验字节数 | 本仓库 `release.yml` 不发布校验文件，本期不改发布链路 |
| 下载入口 | 设置页 | 关于页 + 顶部横幅 | 两个入口都要在应用内完成 |
| 安装 | NSIS 静默 + `runas` | Inno Setup `/SILENT /CLOSEAPPLICATIONS /RESTARTAPP=1` | 本仓库用 Inno Setup（`rgitui.iss`），默认按用户安装，无需提权 |
| macOS | 辅助脚本替换 `.app` | 只下载并打开 DMG | 用户选择：仅 Windows 做完整安装 |

## 2. 总体结构

```
GitHub /releases/latest
        │  资产解析（update_checker）
        ▼
Workspace::start_update_download   ← SettingsWindowAction / 横幅按钮
        │  流式下载 + 进度节流
        ▼
UpdateInstallState（GPUI Global）──observe_global──> 关于页 / 顶部横幅
        │
        ▼
Workspace::install_update_and_restart → 启动安装包 → cx.quit()
```

下载任务挂在 `Workspace` 实体上，而不是 `SettingsView`：设置窗口是独立 OS 窗口，关闭后其实体与任务会被丢弃；`Workspace` 与主窗口同生命周期，横幅在设置窗口关闭后仍能显示进度并完成安装。

## 3. 数据与接口

### 3.1 资产解析（`workspace/update_checker.rs`）

```rust
pub(crate) struct ReleaseAsset {
    pub name: String,
    pub url: String,   // browser_download_url
    pub size: u64,
}

pub(crate) struct ReleaseInfo {
    pub version: String,
    pub html_url: Option<String>,
    pub asset: Option<ReleaseAsset>,
}
```

平台后缀（纯函数，便于单测）：

| 平台 | 后缀 |
|---|---|
| Windows x86_64 | `-windows-setup.exe` |
| macOS aarch64 | `-aarch64-macos.dmg` |
| macOS x86_64 | `-x86_64-macos.dmg` |
| Linux x86_64 | `-x86_64.AppImage` |
| 其他 | 无（`asset: None`） |

命名来源：`release.yml` 的 `rgitui-${VERSION}-x86_64-windows-setup.exe`、`script/bundle-mac.sh` 的 `rgitui-${VERSION}-${ARCH}-macos.dmg`、`rgitui-${VERSION}-x86_64.AppImage`。

### 3.2 状态（新增 `crates/rgitui_workspace/src/update_install.rs`）

```rust
pub(crate) enum UpdateFailure {
    Network,
    MissingAsset,
    Write,
    Incomplete,
}

pub(crate) enum UpdatePhase {
    Idle,
    Downloading { percent: Option<u8> },   // None = 总大小未知
    Ready { version: String, path: PathBuf },
    Failed(UpdateFailure),
}

pub(crate) struct UpdateInstallState(pub UpdatePhase);
impl Global for UpdateInstallState {}
```

- `UpdateFailure` 只存错误类别，渲染时用 i18n key 翻译，避免把英文底层错误直接显示给用户。
- 提供 `phase(cx)`、`set_phase(cx, phase)`、`percent(downloaded, total)` 纯函数。
- 同一个模块放平台相关动作：`installer_command(path)`（Windows 参数拼接）、`open_artifact(path)`（macOS `open`、Linux `xdg-open`）、`reveal_artifact(path)`（复用 `open_file_explorer`）、`cleanup_temp_dir()`。

### 3.3 跨窗口动作（`settings_window/channel.rs`）

新增两个变体，由 `Workspace::handle_settings_window_action` 处理：

```rust
StartUpdateDownload,
InstallUpdate,
```

关于页按钮只发动作，不直接跑下载任务。

## 4. 下载与安装流程

### 4.1 开始下载 `Workspace::start_update_download`

1. 若当前阶段是 `Downloading`，直接返回（防重复点击）。
2. 立即置 `Downloading { percent: None }`，UI 显示不确定进度。
3. `cx.spawn` 一个任务：
   - 重新请求 `/releases/latest`（点击时解析，避免使用过期的资产地址）。
   - 无资产 → `Failed(MissingAsset)`，UI 提供「打开 Release 页面」。
   - 清理临时目录，创建 `%TEMP%/rgitui-update/`。
   - 校验资产文件名只含字母、数字、`.`、`-`、`_` 且不以 `.` 开头，再拼路径。
   - 以 64 KiB 缓冲流式读取 `body`，写文件；每跨过一个整数百分比 `cx.update` 一次 `set_global`。
   - 结束条件：读到的字节数必须等于 `Content-Length`（缺失时用资产 `size`）；不等 → `Failed(Incomplete)`。
   - 成功 → `Ready { version, path }`。

### 4.2 安装 `Workspace::install_update_and_restart`

- 仅 `Ready` 且文件存在时执行，否则 `Failed(Write)`。
- Windows：`Command::new(setup.exe).args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPP=1"])`，spawn 成功后 `cx.quit()`。`/CLOSEAPPLICATIONS` 由 Inno Setup 的 Restart Manager 关闭其他仍在运行的 rgitui；重启由安装脚本负责——应用先退出，Setup 启动时已经没有它关闭过的进程，`/RESTARTAPPLICATIONS` 因此不会拉起任何东西，所以脚本在 `[Run]` 里按 `/RESTARTAPP=1` 启动新装的 `{app}\rgitui.exe`。
- macOS / Linux：不退出应用，打开下载文件或所在文件夹，由用户自行安装。
- 启动失败 → `Failed(Write)`，保留文件并允许重试。

### 4.3 启动清理

`Workspace::new` 调用 `update_install::cleanup_temp_dir()`（后台线程），删除上一次运行留下的安装包。

## 5. UI 状态机

两个入口共用同一组状态：

| 阶段 | 关于页（更新卡片） | 顶部横幅 |
|---|---|---|
| `Idle` + 有新版本 | 「下载更新」主按钮 | 版本说明 + 「下载」 |
| `Downloading { None }` | 不确定进度条 + 「正在下载…」 | 同上，按钮禁用 |
| `Downloading { Some(p) }` | 进度条 + 「正在下载 p%」 | 进度条 + p% |
| `Ready`（Windows） | 「vX.Y.Z 已下载」 + 「安装并重启」 | 同左，替换下载按钮 |
| `Ready`（其他平台） | 「打开文件」「打开所在文件夹」 | 同左 |
| `Failed(kind)` | 错误一行 + 「重试」 | 错误一行 + 「重试」 |

- 关于页在 `AboutState.update == Available` 时才渲染下载区；横幅本来只在有更新时出现。
- 设置窗口监听 `UpdateInstallState` 全局变化刷新；横幅所在 `Workspace` 也订阅同一全局。
- 进度条：4px 高、主题 `border` 轨道 + `accent` 填充，两个入口共用 `update_install::progress_bar` 渲染函数，避免复制样式。

## 6. i18n key

`en.rs` 登记、`zh-CN.json` 同步（占位符保持一致）：

| key | 英文 | 中文 |
|---|---|---|
| `settings.about.update.downloading` | Downloading… {percent}% | 正在下载… {percent}% |
| `settings.about.update.ready` | Version {version} is downloaded. | 版本 {version} 已下载。 |
| `settings.about.update.install` | Install and Restart | 安装并重启 |
| `settings.about.update.open_file` | Open File | 打开文件 |
| `settings.about.update.reveal` | Show in Folder | 打开所在文件夹 |
| `settings.about.update.retry` | Retry | 重试 |
| `workspace.update.downloading` | Downloading rgitui {latest}… {percent}% | 正在下载 rgitui {latest}… {percent}% |
| `workspace.update.ready` | rgitui {latest} is ready to install | rgitui {latest} 已下载，可以安装 |
| `workspace.update.install` | Install and Restart | 安装并重启 |
| `workspace.update.open_file` | Open File | 打开文件 |
| `workspace.update.reveal` | Show in Folder | 打开所在文件夹 |
| `workspace.update.retry` | Retry | 重试 |
| `update.failure.network` | Couldn't reach GitHub. Check your connection and try again. | 无法连接 GitHub，请检查网络后重试。 |
| `update.failure.missing_asset` | This release has no installer for this platform. | 该版本没有适用于当前平台的安装包。 |
| `update.failure.write` | Couldn't save the update on disk. | 更新文件无法保存到磁盘。 |
| `update.failure.incomplete` | The download was incomplete. | 下载不完整，请重试。 |

已有 `settings.about.update.download`、`workspace.update.download` 保留。

## 7. 文件变更

| 文件 | 变更 |
|---|---|
| `crates/rgitui_workspace/src/update_install.rs` | 新增：状态、全局、临时目录、安装/打开动作、进度条渲染、单测 |
| `crates/rgitui_workspace/src/lib.rs` | 注册模块 |
| `crates/rgitui_workspace/src/workspace/update_checker.rs` | `ReleaseInfo` 增加资产，解析 `assets`，平台后缀与安全文件名 |
| `crates/rgitui_workspace/src/workspace/update_download.rs` | 新增：`start_update_download` / `install_update_and_restart` |
| `crates/rgitui_workspace/src/workspace/mod.rs` | 注册模块、订阅全局、处理两个新动作 |
| `crates/rgitui_workspace/src/settings_window/channel.rs` | 两个新动作 |
| `crates/rgitui_workspace/src/settings_window/about_section.rs` | 下载/就绪/失败状态渲染 |
| `crates/rgitui_workspace/src/settings_window/view.rs` | 订阅 `UpdateInstallState` |
| `crates/rgitui_workspace/src/workspace/layout.rs` | 横幅状态化 |
| `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json` | 新文案 |

## 8. 风险与边界

- **升级目录权限**：安装包按 `PrivilegesRequired=lowest` 静默运行；如果用户曾手动提升权限装到 `Program Files`，静默安装可能写不进去。本期接受该限制，失败时用户仍可手动运行下载好的安装包。
- **无断点续传**：失败重试从头开始，已下载内容丢弃。
- **GitHub API 限流**：每次开始下载只多一次 `latest` 请求，不轮询。
- **窗口关闭**：任务在 `Workspace` 上，设置窗口关闭不影响；应用整体退出时任务随执行器结束。
- **临时文件**：安装包可能被安全软件短暂锁定，清理失败只记日志，下次启动再试。
- **资产缺失**：`asset: None` 时保底回退到打开 Release 页面，不阻塞关于页原有检查流程。
- **文件名注入**：资产名来自外部 API，拼路径前做白名单校验，防止目录穿越或切换到其他盘符。

## 9. 测试计划

单元测试：

- 平台资产后缀与 `select_release_asset` 的匹配（每种平台各一例，忽略 `.zip`、`.deb`、校验文件）。
- 资产文件名白名单（拒绝 `..\\evil.exe`、`C:evil.exe`、空名）。
- `percent(downloaded, total)`：总量为 0、整除、越界上限。
- Inno Setup 参数拼接与就绪文件校验。
- 关于页在 `Downloading`、`Ready`、`Failed` 三个阶段的 headless 渲染不 panic。

人工冒烟（Windows）：

1. 构造一个比当前版本高的 Release（或临时把下载地址指向测试资产），点击「下载更新」看进度。
2. 关闭设置窗口，确认横幅继续显示进度。
3. 点击「安装并重启」，确认应用退出、安装完成、新版本自动启动且「关于」页版本号已更新。
4. 断网重试，确认提示与重试可用。
