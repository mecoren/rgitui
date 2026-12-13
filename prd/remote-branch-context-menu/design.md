# 远程分支右键菜单 — 设计文档

## 1. 需求理解

给侧边栏「远程分支」和「远程」两类行补齐右键菜单，动作与顺序对齐 IDEA；远程分支的写操作（重命名、删除）属于远端公开变更，先确认再执行。菜单只复用现有能力，新增的 Git 能力只有“删除远程分支”和“重命名远程分支”两个网络操作。

## 2. 关键技术决策

### 2.1 菜单复用现有行菜单框架

`sidebar.rs` 已有 `RowMenuTarget` / `RowMenuState` / `render_row_menu` / `show_row_menu`，本地分支、储藏、工作树的右键菜单都走这套。新增两个目标：

```rust
enum RowMenuTarget {
    // ...现有分支、储藏、工作树
    Remote { name: String, url: Option<String> },
    RemoteBranch { name: String, remote: String },
}
```

- 远程分支行补 `on_mouse_down(MouseButton::Right, ...)`，与本地分支行一致：先把键盘光标放到该行，再打开菜单。
- 远程行同样补右键处理。原先远程行只有悬停按钮，没有菜单。
- 菜单项由 `RowMenuTarget::items()` 生成，`RowMenuItem::destructive` 保证删除类操作排在分隔线之后、使用危险色。

### 2.2 菜单动作全部走事件，不直接调 Git

沿用 `SidebarEvent` → `workspace/events.rs` 的分发方式，新增：

```rust
SidebarEvent::RemoteBranchCreateFrom(String), // 完整远程分支名，如 origin/feature
SidebarEvent::RemoteBranchPull(String),       // 完整远程分支名
SidebarEvent::RemoteBranchRename(String),     // 完整远程分支名
SidebarEvent::RemoteBranchDelete(String),     // 完整远程分支名
SidebarEvent::RemoteCopyUrl(String),          // 远程名
```

分发规则：

| 事件 | 处理 |
|---|---|
| `RemoteBranchCreateFrom(name)` | 打开 `BranchDialog`，`base_ref = Some(name)`，`taken = 本地分支名` |
| `RemoteBranchPull(name)` | 按第一个 `/` 切出 remote 与 branch，复用 `pull_from_at`，本地改动策略沿用 `pull_local_changes_setting` |
| `RemoteBranchRename(name)` | 打开重命名对话框（远程模式），完成后再走确认对话框 |
| `RemoteBranchDelete(name)` | 打开确认对话框 |
| `RemoteCopyUrl(remote)` | 复制 remote 的 URL 并 toast |

### 2.3 新增 Git 能力：删除 / 重命名远程分支

在 `rgitui_git/src/project/network.rs` 的 `impl GitProject` 中新增：

```rust
pub fn delete_remote_branch_at(
    &mut self,
    remote_name: &str,
    branch_name: &str,
    worktree_path: &Path,
    cx: &mut Context<Self>,
) -> Task<Result<()>>;

pub fn rename_remote_branch_at(
    &mut self,
    remote_name: &str,
    old_branch: &str,
    new_branch: &str,
    worktree_path: &Path,
    cx: &mut Context<Self>,
) -> Task<Result<()>>;
```

实现要点：

- 都使用 `begin_network_operation` + `run_git_network_command`，带 `NetworkProgress`，与 fetch/push 一致。
- 删除：校验远程名/分支名（`argsafe`），执行 `git push <remote> --delete <branch>`；完成后 `refresh.gather()`，`complete_op`，发出 `RefsChanged`。
- 重命名：先解析本地 `refs/remotes/<remote>/<old>` 拿到 OID，再执行 `git push <remote> <oid>:refs/heads/<new>`，然后执行 `git push <remote> --delete <old>`。
  - 第二步失败属于“部分成功”：返回专用错误文案，说明新分支已创建、旧分支仍在。
  - 成功后显式清理本地 `refs/remotes/<remote>/<old>`（若 git 没有自行删除），保证侧边栏立即一致。
- 名称校验、分支是否存在的检查都在后台任务内完成，失败通过操作失败提示上报，与 fetch/push 的现有做法一致；不额外做同步预检，避免在主线程打开仓库。
- `GitOperationKind` 新增 `DeleteRemoteBranch`、`RenameRemoteBranch` 两个变体，只用于操作记录与展示；两者不进入 `operations.rs` 的重试分支，避免失败后“重试”误推当前分支。

### 2.4 重命名流程：对话框 + 二次确认

重命名沿用现有 `RenameDialog`，扩展一个“远程模式”：

- 新增字段 `remote: Option<String>`；新增 `show_remote_visible(remote, old_branch, taken, cx)`。
- 校验仍用 `ref_name::check_name(RefKind::Branch, taken)`；`taken` 为该远程下已存在的分支短名（去掉 `origin/` 前缀），防止重名。
- 事件扩展为 `Rename { old_name, new_name, remote: Option<String> }`。
  - `remote = None`：行为不变，调用 `rename_branch`。
  - `remote = Some(remote)`：不直接执行，先打开确认对话框 `ConfirmAction::RemoteBranchRename`，确认后调用 `rename_remote_branch_at`。

确认对话框新增两个动作：

```rust
ConfirmAction::RemoteBranchDelete { remote: String, branch: String },
ConfirmAction::RemoteBranchRename { remote: String, old_branch: String, new_branch: String },
```

- 删除：危险样式（Trash / Error），按钮文案“删除远程分支”。
- 重命名：警告样式（AlertTriangle / Warning），文案说明“将在远端创建新分支并删除旧分支”。
- 两者都补 `confirm_dialog.rs` 的 `is_destructive`、`severity_icon`、`severity_color`、`confirm_label`、`text` 以及对应测试中的穷举匹配。

### 2.5 i18n

用户可见文案全部走 i18n，`en.rs` 登记 key，`zh-CN.json` 同步译文，key 按字节序排列。新增 key 规划：

```
sidebar.remote.copy_url
sidebar.remote_branch.new_branch
sidebar.remote_branch.pull_into_current
sidebar.remote_branch.update
sidebar.remote_branch.rename
sidebar.remote_branch.delete
confirm.title.delete_remote_branch
confirm.body.delete_remote_branch
confirm.delete_remote_branch
confirm.title.rename_remote_branch
confirm.body.rename_remote_branch
confirm.rename_remote_branch
rename_dialog.remote_hint
git.operation.delete_remote_branch
git.operation.rename_remote_branch
git.delete_remote_branch.running / .done / .failed / .detail
git.rename_remote_branch.running / .done / .failed / .detail / .partial
git.error.remote_branch_not_found
```

其余菜单项复用现有 key：`sidebar.checkout_branch.tooltip`、`sidebar.review_changes`、`sidebar.merge_branch.tooltip`、`sidebar.copy_branch.tooltip`、`common.fetch_remote.tooltip`、`common.pull_remote.tooltip`、`common.push_remote.tooltip`、`sidebar.edit_remote.tooltip`、`sidebar.remove_remote.tooltip`。

删除确认文案明确“从远程仓库删除、其他人拉取后该分支消失”；重命名文案明确“先推送新引用、再删除旧引用”。

## 3. 实现步骤

1. **Git 层**：`types.rs` 增加两个 `GitOperationKind` 变体与操作名；`network.rs` 实现删除/重命名远程分支，补网络集成测试（`TempRepo` + 本地 bare 远程，覆盖删除成功、重命名成功、旧分支受保护导致的部分成功）。
2. **对话框与确认**：`RenameDialog` 增加远程模式；`ConfirmAction` 增加删除/重命名远程分支，补齐 `confirm_dialog.rs` 的文案、样式与测试。
3. **侧边栏 UI**：`RowMenuTarget` 增加 `Remote` / `RemoteBranch`，生成菜单项；两类行补右键处理；`SidebarEvent` 增加五个事件。
4. **Workspace 接线**：`events.rs` 处理新事件，分别打开分支对话框、重命名对话框、确认对话框，或直接执行拉取/复制；`remote` 菜单复用现有 fetch/pull/push/edit/remove。
5. **i18n 与校验**：补 `en.rs`、`assets/locales/zh-CN.json`；跑 `cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`，并按 `README_TESTING.md` 做本地冒烟（右键两类行、执行删除/重命名/拉取）。

## 4. 边界条件与风险

- **远程名含 `/`**：`origin/feature/x` 按第一个 `/` 切分，与现有 `checkout_branch` 的约定一致；若远程名本身含 `/`，菜单动作会解析错误，但这是现有代码已存在的前提。
- **重命名部分成功**：第二步删除失败时，远端同时存在新旧分支；错误文案必须写清这一点，不能只显示原始 git 错误。
- **受保护/默认分支**：远端可能拒绝删除；直接展示 git 返回的错误，不重试。
- **删除当前正在跟踪的分支**：允许执行，但成功后本地跟踪引用消失，依赖统一刷新更新界面。
- **菜单定位**：沿用现有 `render_row_menu` 的边界收拢逻辑，不需要新逻辑。
- **无 URL 的远程**：复制地址菜单项不提供，避免复制空字符串。
- **键盘操作**：本次只加鼠标右键；键盘 Enter 对远程分支仍是检出，不改动。
- **性能**：菜单只在打开时生成少量字符串，无新增每帧开销。

## 5. 远端删除的撤销

- 确认删除时先用 `resolve_branch_to_oid("<remote>/<branch>")` 记录 tip；列表里拿不到 OID 时不入撤销栈，只执行删除。
- 新增 `UndoAction::RecreateRemoteBranch { remote, branch, oid_hex }`，撤销时调用新增的 `restore_remote_branch_at`，执行 `git push <remote> <oid>:refs/heads/<branch>`；远端若已有同名分支且不是快进，plain push 会被拒绝，按错误提示，不加强制覆盖。
- `UndoEntry` 增加自增 `id`；`UndoStack::remove(id)` 用于精确取出某一项，避免卡片按钮误撤销更新的条目。
- `OperationOutput` 携带 `undo_entry_id`，操作成功时由 `PendingCardUndo` 认领对应引用；卡片标题行渲染「撤销」按钮，点击后移除该条目并执行反向操作。操作失败或取消时删除待认领条目。
- `GitOperationKind` 增加 `RestoreRemoteBranch` 用于操作记录；仍不进入自动重试分支。
- 撤销栈沿用现有 60 秒 TTL；卡片自动隐藏后仍可从命令面板 Undo，不新增快捷键。

## 6. 测试计划

- `sidebar.rs` 单测：
  - 远程分支菜单包含“检出 / 新建分支 / 审阅 / 合并 / 拉取 / 更新 / 复制 / 重命名 / 删除”，删除在分隔线之后且为危险项。
  - 远程菜单包含“获取 / 拉取 / 推送 / 复制地址 / 编辑 / 移除”，移除在分隔线之后且为危险项；无 URL 时不出复制项。
- `confirm_dialog.rs` 单测：新增两个动作的标题、正文、按钮文案与危险/警告样式。
- `rgitui_git` 集成测试：删除远程分支、重命名远程分支（成功与部分成功）。
- `cargo test -p rgitui_i18n`：确认新增 key 中英文齐全。
- 手动冒烟：Windows 上启动应用，右键远程分支与远程节点，逐项执行并观察 toast、侧边栏刷新与错误提示。
