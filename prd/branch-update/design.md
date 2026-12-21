# 右键更新分支 — 设计文档

## 1. 需求理解

在本地分支右键菜单新增「更新分支」，对齐 IDEA 的 Update：对选中分支执行 fetch 上游并应用更改。当前分支复用现有 Pull；非当前分支在不检出的前提下抓取并快进本地分支引用；分叉时报错提示；在其它工作树检出的分支在该工作树内快进；无上游的分支不显示菜单项。

## 2. 现状与落点

- 菜单与事件：`crates/rgitui_workspace/src/sidebar.rs` 的 `RowMenuTarget::Branch { name, is_head }`、`RowMenuItem`、`RowMenuTarget::items()`、`render_local_branch_row`、`SidebarEvent`。
- 事件分发：`crates/rgitui_workspace/src/workspace/events.rs`（`SidebarEvent` 处理，如 `RemoteFetch`、`RemoteBranchPull`）。
- Git 网络能力：`crates/rgitui_git/src/project/network.rs` 的 `fetch_at`、`pull_default_at`、`pull_from_at`、`run_pull_with_proxy`、`run_fetch_with_proxy`、`PullReport`、`PullFailure`、`PullOutcome`。
- 分支与辅助：`crates/rgitui_git/src/project/mod.rs` 的 `parse_remote_tracking_ref`、`head_branch_name`、`pull_target`；`types.rs` 的 `BranchInfo`。
- 操作体系：`GitOperationKind`（`types.rs`）、`begin_network_operation` / `complete_op` / `fail_op_with_error`（`project/mod.rs`）、`operations.rs` 的 `note_fetched`、工具栏 `set_pulling`、`retry_git_operation`、`network_activity.rs` 的成功重置条件。
- i18n：`crates/rgitui_i18n/src/en.rs` + `assets/locales/zh-CN.json`。
- 测试：`sidebar.rs` 菜单事件断言、`network.rs` 集成测试、`rgitui_i18n` 快捷键/排序测试。

## 3. 关键决策

| 决策 | 选择 | 理由 |
|---|---|---|
| 当前分支路径 | workspace 判定目标分支 == 当前有效工作树 HEAD 分支，直接调用 `pull_default_at` | 与 IDEA “Update 对当前分支就是 pull”一致；完整复用本地改动策略、冲突横幅、autostash、代理回退与重试 |
| 非当前分支路径 | 新增 `GitProject::update_branch_at(branch_name, worktree_path, cx)`，操作种类 `GitOperationKind::UpdateBranch` | 非当前分支不能直接 `git pull`；单独种类避免重试误拉当前分支 |
| 非当前分支更新方式 | fetch 上游 remote（`run_fetch_with_proxy`）→ 比较本地 tip 与上游 tip → 仅快进引用 | 无需检出、不碰当前工作区；分叉时不擅自合并/变基 |
| 提交关系判定 | `repo.graph_ahead_behind(local_oid, upstream_oid)` → `(ahead_local, behind_local)` | 与 `push_preview.rs` 用法一致；区分已同步 / 本地领先 / 可快进 / 分叉 |
| 引用更新（未检出） | libgit2 `find_reference("refs/heads/<branch>").set_target(upstream_oid, reflog_msg)` | 只移动引用并写 reflog，不触发工作区检出 |
| 已在其它工作树检出 | 遍历工作树按 HEAD 匹配目标分支；可快进则在该工作树执行 `git merge --ff-only <upstream_oid>` | 直接改引用会让该工作树 HEAD 与文件失步；对齐 IDEA 文档“在另一工作树内快进” |
| 上游解析 | `branch.upstream()` → `parse_remote_tracking_ref`；缺失返回“无上游”错误 | 与 `BranchInfo.upstream` 来源一致，菜单显隐与执行判断一致 |
| 菜单显隐 | `BranchInfo.upstream.is_some()` 时显示「更新分支」 | IDEA 只对存在远程跟踪分支的分支提供 Update；本 fork 菜单暂无禁用态 |
| 代理边界 | 非当前分支仅 fetch 走现有 `run_fetch_with_proxy`（匿名代理 + 失败直连）；引用更新与其它工作树 merge 为本地操作，不走代理 | 遵守 AGENTS.md 第 11 节；不新增远端写操作 |
| 重试 | `UpdateBranch` 失败可重试，记录目标分支；重试时按当前 HEAD 重新路由（当前→pull，否则→`update_branch_at`） | 与现有操作重试体系一致，避免分支被检出后的误操作 |

## 4. 数据结构与接口

### 4.1 菜单与事件（sidebar.rs）

```rust
enum RowMenuTarget {
    Branch {
        name: String,
        is_head: bool,
        has_upstream: bool,
    },
    // ...
}

enum SidebarEvent {
    // ...
    /// 将选中的本地分支与其上游同步：当前分支走 pull，非当前分支 fetch + 快进。
    BranchUpdate(String),
}
```

`RowMenuTarget::Branch::items()` 生成菜单项（`IconName::ArrowDown`，`t!("sidebar.update_branch")`，事件 `SidebarEvent::BranchUpdate(name)`）：

- 当前分支：审阅更改 → 更新分支（有上游时）→ 重命名分支 → 复制分支名。
- 非当前分支：审阅更改 → 检出分支 → 合并到当前分支 → 更新分支（有上游时）→ 重命名分支 → 复制分支名 → 分隔线 → 删除分支。

`render_local_branch_row` 构造 `RowMenuTarget::Branch` 时传入 `has_upstream = branch.upstream.is_some()`。

### 4.2 Git 层（network.rs / types.rs）

```rust
// types.rs
enum GitOperationKind {
    // ...
    /// 将本地分支与其上游同步（非当前分支：fetch + 快进）。
    UpdateBranch,
}
// GitOperationKind::name() -> msg!("git.operation.update_branch")
```

```rust
// network.rs
impl GitProject {
    pub fn update_branch_at(
        &mut self,
        branch_name: &str,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>>;
}

enum UpdateBranchOutcome {
    FastForwarded { incoming: usize },
    UpToDate { ahead: usize },
}
```

后台流程 `update_branch(...)`：

1. `validate_branch_name(branch_name)`，打开 `worktree_path` 对应仓库。
2. 解析上游：`repo.find_branch(branch_name, Local)` → `branch.upstream()` → name → `parse_remote_tracking_ref` → `(remote, remote_branch)`；失败返回 `git.error.update_branch_no_upstream`；随后校验 `validate_remote_name` / `validate_branch_name`。
3. 防御性检查：若目标分支正是 `worktree_path` 当前 HEAD 分支，返回 `git.error.update_branch_is_current`（正常 UI 路径已由 workspace 路由到 Pull）。
4. `run_fetch_with_proxy(worktree_path, remote, progress, proxy)` 抓取（`--prune`；代理失败自动直连并上报 `proxy_failed`）。
5. 重新打开仓库并解析：
   - `local_oid`：`refs/heads/<branch>`，不存在返回 `git.error.branch_not_found`。
   - `upstream_oid`：`refs/remotes/<remote>/<remote_branch>`，不存在返回 `git.error.update_branch_upstream_missing`。
   - `(ahead_local, behind_local) = repo.graph_ahead_behind(local_oid, upstream_oid)`。
   - 情况 A：`local_oid == upstream_oid` 或（`ahead_local > 0 && behind_local == 0`）→ `UpToDate { ahead: ahead_local }`。
   - 情况 B：`ahead_local == 0 && behind_local > 0` → 快进：
     - 用 `worktree_checked_out_branch(repo, branch_name)` 找到检出路径；
     - 命中当前 `worktree_path` → 防御性错误 `git.error.update_branch_is_current`；
     - 命中其它工作树 → 在 `worktree_path` 下以 `git_command()` 运行 `git -C <other> merge --ff-only <upstream_oid>`；失败原样返回 git 输出；
     - 未检出 → `refs/heads/<branch>` 引用 `set_target(upstream_oid, "update branch: fast-forward to '<remote>/<remote_branch>'")`。
     - 返回 `FastForwarded { incoming: behind_local }`。
   - 情况 C：`ahead_local > 0 && behind_local > 0` → 返回 `git.error.update_branch_diverged`（含 branch、remote/branch、本地与远程提交数）。
   - 其它：`UpToDate { ahead: ahead_local }`。

操作上报：

- 启动：`begin_network_operation(GitOperationKind::UpdateBranch, msg!("git.update_branch.running", branch), None, Some(branch), worktree_path, progress, cx)`。
- 成功：`complete_op(UpdateBranch, 摘要, (Some(详情), Some(remote), Some(branch)), cx)`，并 `apply_operation_refresh` + `emit(RefsChanged)`。
  - 快进摘要 `git.update_branch.done`；详情 `git.update_branch.fast_forward_detail`（按提交数单复数）。
  - 已最新摘要 `git.update_branch.up_to_date`；详情 `git.update_branch.up_to_date_detail` 或领先时 `git.update_branch.ahead_detail`（按提交数单复数）。
- 失败：`fail_op_with_error(UpdateBranch, msg!("git.update_branch.failed", branch), &e, (remote, Some(branch), true), cx)`，并与 fetch/pull 一样 `mark_proxy_failed`（当 `proxy_failed`）。

### 4.3 Workspace 分发（events.rs / operations.rs / network_activity.rs）

`events.rs`：

```rust
SidebarEvent::BranchUpdate(name) => {
    let name = name.clone();
    let worktree_path = this.effective_worktree_path(cx);
    let local_changes = Workspace::pull_local_changes_setting(cx);
    let is_current = project
        .read(cx)
        .head_branch_at(&worktree_path)
        .as_deref()
        == Some(name.as_str());
    project.update(cx, |proj, cx| {
        if is_current {
            proj.pull_default_at(local_changes, &worktree_path, cx).detach();
        } else {
            proj.update_branch_at(&name, &worktree_path, cx).detach();
        }
    });
}
```

`operations.rs`：

- `note_fetched` 条件加入 `UpdateBranch`（成功更新后视为已抓取）。
- 工具栏 `set_pulling`：`matches!(kind, GitOperationKind::Pull | GitOperationKind::UpdateBranch)`。
- `retry_git_operation` 新增 `GitOperationKind::UpdateBranch` 分支：`update.branch_name` 存在时按当前 HEAD 重新路由（当前分支 → `pull_default_at`，否则 → `update_branch_at`）。

`network_activity.rs`：

- 成功重置 `credentials_rejected` / `failure_reported` 的条件增加 `GitOperationKind::UpdateBranch`（与 Fetch/Pull 同级）。

### 4.4 其它工作树检出定位

```rust
fn worktree_checked_out_branch(repo: &Repository, branch: &str) -> Option<PathBuf>
```

- 候选路径：当前 `repo.workdir()`、`repo.worktrees()` 每个 name 经 `repo.find_worktree(name)?.path()`、以及主工作树（`repo.commondir().parent()`，仅当目录存在）。
- 去重并跳过不存在路径；对每个候选 `Repository::open(path)` 成功且 `head_branch_name(&repo) == Ok(branch)` 时返回该路径。
- 注：`git -C <path> merge --ff-only <oid>` 使用 `git_command()` 并显式指定 working dir，参数前加 `-C <path>`；错误文本按现有网络命令风格取 stderr/stdout。

### 4.5 i18n 新增 key（en.rs 登记 + zh-CN.json 同步，按字节序）

```
git.error.update_branch_diverged
git.error.update_branch_is_current
git.error.update_branch_no_upstream
git.error.update_branch_upstream_missing
git.operation.update_branch
git.update_branch.ahead_detail.one
git.update_branch.ahead_detail.other
git.update_branch.done
git.update_branch.failed
git.update_branch.fast_forward_detail.one
git.update_branch.fast_forward_detail.other
git.update_branch.running
git.update_branch.up_to_date
git.update_branch.up_to_date_detail
sidebar.update_branch
```

中文侧复数只写 `.other`（`other_only` 规则）；占位符与英文一致；术语沿用现有中文目录（分支、远程、快进等）。

## 5. 实现步骤

1. **Git 层**：`types.rs` 增加 `GitOperationKind::UpdateBranch` 与操作名；`network.rs` 实现 `update_branch_at`、上游解析、工作树检出定位与结果枚举；补整合测试。
2. **Workspace 接线**：`sidebar.rs` 增加菜单项、事件与显隐；`events.rs` 分发；`operations.rs` 与 `network_activity.rs` 将 `UpdateBranch` 纳入同步操作行为与重试。
3. **i18n**：`en.rs` 登记 key，`assets/locales/zh-CN.json` 补译文并保持排序。
4. **测试**：sidebar 菜单断言、git 集成测试、i18n 完整性测试。
5. **校验**：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`；按 `README_TESTING.md` 在 Windows 上本地冒烟。

## 6. 测试计划

- `sidebar.rs` 单测：
  - 当前分支带上游：审阅 / 更新 / 重命名 / 复制；不带上游：无更新项。
  - 非当前分支带上游：审阅 / 检出 / 合并 / 更新 / 重命名 / 复制 / 分隔线 / 删除；不带上游：无更新项且删除仍为最后危险项。
- `network.rs` 集成测试（TempRepo + 本地 bare/本地路径远程）：
  - 非当前分支落后 → 本地分支引用快进到上游 tip，当前分支与工作区不变。
  - 非当前分支已同步或本地领先 → 成功且引用不变。
  - 非当前分支分叉 → 失败，引用不变，错误包含分叉信息。
  - 无上游 / 上游远程分支不存在 → 失败。
  - 分支在另一工作树检出且可快进 → 该工作树文件与分支一起更新。
- i18n：`cargo test -p rgitui_i18n` 通过且 `zh-CN.json` 无缺失。
- 手动冒烟（Windows）：本地仓库 + 本地 bare 远程，右键当前/非当前分支更新，观察卡片、ahead/behind 刷新、中文文案、分叉失败提示。

## 7. 边界与风险

- `head_branch_at` 为快照值；极端并发下若路由误判，`update_branch_at` 会检测“在当前工作树检出”并返回明确错误，不破坏工作区。
- 其它工作树有未提交修改且上游改动会覆盖：`git merge --ff-only` 由 git 拒绝并输出原因，不丢改动。
- 上游 remote 配置异常/网络失败：原样展示 git 错误；失败横幅可重试。
- 非标准 fetch refspec 导致 `refs/remotes/<remote>/<remote_branch>` 不存在：返回“上游分支不存在”，提示检查 fetch 配置。
- 分支名/远程名均经过 argsafe 校验，防止选项注入。
- 菜单渲染无新增开销；更新仅在点击后后台执行。

## 8. 已确认决策（2026-12-21）

1. 非当前分支与上游分叉时仅快进，分叉直接报错并提示检出后手动合并/变基，不自动检出或改动工作区。
2. 当前分支「更新分支」等同拉取 Pull，复用现有 pull 流程（git 的 pull 策略、本地改动设置、冲突处理与代理回退）。
3. 没有上游跟踪分支的本地分支不显示「更新分支」菜单项。
