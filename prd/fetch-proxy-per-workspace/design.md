# 代理总开关与工作区/仓库级开启代理 — 设计文档

## 1. 需求理解

设置中的代理开关升级为总开关。总开关开启后，工作区、仓库与克隆对话框才显示「开启代理 / 关闭代理」按钮；只有在对应范围开启后，克隆、获取、拉取才使用代理，代理失败回退直连。推送等有安全风险的远端写操作永远直连，并写入 `AGENTS.md` 约束。

## 2. 关键技术决策

### 2.1 设置层：总开关 + 工作区 + 仓库覆盖

- `CloneProxySettings::enabled` 作为总开关；`effective_prefix()` 仅在总开关开启且地址有效时返回前缀。
- `address_prefix()` 仍只解析地址不看开关，供设置页校验/提示使用。
- `StoredWorkspace.fetch_proxy` 保留，作为工作区级代理开关。
- `AppSettings` 新增 `repo_proxy_overrides: BTreeMap<PathBuf, bool>`，记录仓库级显式开关。
- `SettingsState::effective_network_proxy_prefix(workspace_id, repo_path)`：
  1. `effective_prefix()` 为 `None`（总开关关闭或地址无效）→ 恒为 `None`；
  2. 仓库存在显式覆盖值 → 使用该值；
  3. 否则跟随该仓库所在工作区的 `fetch_proxy`；
  4. 为真才返回代理前缀。
- `SettingsState::repo_proxy_effective_enabled(...)` 提供同一规则给 UI 展示。
- 工作区级前缀查询同样要求总开关开启。

### 2.2 Workspace 层同步与 UI

- 打开、切换、恢复工作区及设置变更时，对每个标签页按其仓库路径计算前缀并调用 `GitProject::set_network_proxy`，使仓库级覆盖即时生效。
- 标题栏按钮仅在总开关开启且存在活动工作区时显示；图标强调色表示工作区开关开启，警告色表示地址不可用。
- 主页工作区卡片菜单仅在总开关开启时显示「开启代理 / 关闭代理」项。
- 主页最近仓库行在总开关开启时为每个可打开仓库显示代理图标按钮，状态按仓库有效设置显示，点击写入仓库级显式覆盖并刷新已打开标签页。
- 设置页总开关说明更新为总开关语义，并在设置变更时刷新主页与标签页。

### 2.3 克隆代理控制

- `CloneProxyDialog` 新增本次克隆的 `proxy_enabled` 状态；总开关开启时对话框显示「克隆代理」开关按钮。
- 打开对话框时默认状态跟随活动工作区开关（无工作区为关闭）；用户可在对话框内切换。
- `RepoCloneEvent::CloneRepo` 携带 `proxy_enabled`；Workspace 在总开关开启且该值开启时把 `effective_prefix()` 传给 `GitProject::clone_repo`。
- `GitProject::clone_repo` 不再读取全局克隆前缀，改为接收调用方传入的 `Option<String>`；保留现有「代理失败 → 直连」回退与匿名配置。

### 2.4 安全边界

- 仅 `run_fetch_with_proxy`、`run_pull_with_proxy` 与克隆尝试使用代理。
- 推送、远程分支删除/恢复/重命名等继续直接调用 `run_git_network_command`，不接收代理配置。
- `AGENTS.md` 新增强制规则：任何远端写操作永不使用代理，代理仅用于只读传输且必须匿名。

### 2.5 文案

- 工作区/仓库/标题栏按钮统一改为「开启代理 / 关闭代理」，英文 `Enable proxy / Disable proxy`；地址不可用提示保留。
- 新增 `clone_dialog.proxy`（克隆代理）。
- 更新 `settings.clone_proxy.description` 为总开关说明。

## 3. 实现步骤

1. 设置层：总开关约束、仓库覆盖表、有效前缀与单测。
2. Git 层：`clone_repo` 接收代理前缀参数；补克隆前缀传递相关测试/编译校验。
3. Workspace 层：按标签页同步有效前缀；标题栏/主页菜单总开关显隐；仓库行按钮与事件；设置变更刷新首页。
4. 克隆对话框：代理开关按钮、默认跟随工作区、事件携带开关。
5. AGENTS.md 安全规则与 i18n 文案；`cargo fmt` / `clippy` / `test --workspace`。

## 4. 边界条件

- 仓库覆盖为显式开关，工作区开关变化不会覆盖已显式设置的仓库，除非用户在仓库行再次切换。
- 地址不可用时开启会被拒绝并 toast；已开启但地址随后失效时有效前缀为 `None`，操作直连并在 UI 显示不可用。
- 推送与所有远程写操作没有任何路径可进入代理配置。
