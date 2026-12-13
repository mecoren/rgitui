# 文件管理 · 设计文档

## 1. 需求理解

在侧边栏文件行提供重命名与删除到回收站；删除先进应用回滚目录并写入 journal，60 秒内可撤销，过期或退出后送系统回收站。只借鉴 GitComet 的行为与安全边界，实现独立；唯一新增第三方依赖是 MIT 的 `trash`。

## 2. 现状与落点

- `crates/rgitui_workspace/src/sidebar.rs`：
  - `FileRowContext::render()` 渲染 Staged / Unstaged 文件行（约 4685 行起），已有 click 与行内 stage/discard 按钮，没有右键菜单。
  - `RowMenuTarget`（约 2308 行）已有 Branch / Remote / RemoteBranch / Stash / Worktree；`RowMenuTarget::items()` 生成菜单项；`show_row_menu()` / `render_row_menu()` 负责弹出。
  - `SidebarEvent`（约 34 行）已有 `StageFile` / `DiscardFile` 等。
- `crates/rgitui_workspace/src/workspace/undo.rs`：
  - `UndoAction`、`push_undo_tracked()`（返回 id）、`undo_entry(id)`、`apply_undo()`、`schedule_undo_expiry()`；容量 20、TTL 60 秒。
- `crates/rgitui_workspace/src/workspace/events.rs`：处理 `SidebarEvent`，可在此接文件操作。
- `crates/rgitui_workspace/src/toast.rs`：`show_toast_with_action()` 可给成功 toast 加「撤销」按钮。
- `crates/rgitui_settings/src/lib.rs`：`cache_dir()`（约 2248 行）。
- `crates/rgitui_git/src/project/refresh.rs`：`GitProject::refresh()` 公开，可在文件操作后刷新。
- `crates/rgitui_git/src/project/mod.rs`：`operation_refresh()` 为私有；文件操作是快速文件系统操作，用 `refresh()` 即可，不新增 operation 类型。

## 3. 关键决策

| 决策 | 选择 | 理由 |
|---|---|---|
| 分层 | `rgitui_git::file_ops` 做路径校验与文件系统操作；`rgitui_workspace::file_trash` 做 journal、撤销与系统回收站 | git 相关校验（bare、worktree、子模块）留在 git 层；回收站与 UI 生命周期留在 workspace |
| 删除语义 | 回滚目录 → 60 秒后可撤销 → 系统回收站 | 同时满足「可撤销」和「最终进回收站」，只保留一份文件 |
| 回滚目录位置 | `cache_dir()/file-trash/<repo-key>/<id>/` | 不污染工作区；按仓库隔离；不需要改 `.git` |
| 跨盘符 | `rename` 失败时复制 + 删除 | Windows 上 cache 与仓库常在不同盘；文件通常较小 |
| journal | 每仓库一个 JSON，临时文件 + 原子 rename | 与现有 `history_cache.rs` 写法一致；启动可扫描 |
| 撤销 | 复用 `UndoAction` + `UndoStack` | 不新建撤销体系；路由与 TTL 已实现 |
| 重命名 | 只改文件系统，不 `git mv` | 符合「不自动暂存」；Git 自行识别为 renaming 或 delete+add |
| 系统回收站 | `trash 5.4.0`（MIT） | 跨平台、成熟；只在 workspace 依赖 |
| 串行化 | 每仓库一个内存互斥锁，后台任务内持有 | 防止同一文件并发删除/重命名；不新增线程池 |

## 4. 组件与数据流

```
Sidebar 文件行右键 / F2 / Shift+Delete
        │ SidebarEvent::FileRename / FileDelete
        ▼
Workspace（events.rs）
        │ 校验 + 后台执行（每仓库互斥）
        ├─ 重命名：rgitui_git::file_ops::rename_worktree_file
        └─ 删除：file_trash::stage_delete → move_file_to_rollback
        │ 成功后 GitProject::refresh()
        ▼
UndoStack（push_undo_tracked）+ toast（带撤销按钮）
        │ 60 秒到期 / 撤销
        ▼
file_trash::purge_expired / restore
        │ 过期
        ▼
trash::delete(rollback_path) → 系统回收站
```

## 5. 数据结构

`crates/rgitui_workspace/src/file_trash.rs`：

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TrashEntry {
    pub id: String,
    pub repo_path: PathBuf,
    pub original_path: PathBuf, // 绝对路径
    pub rollback_path: PathBuf, // 绝对路径，必须在回滚根内
    pub deleted_at: u64,        // Unix 秒
    pub expires_at: u64,
}

pub(crate) struct TrashJournal {
    root: PathBuf,          // cache_dir()/file-trash
    repo_key: String,       // md5(repo_path) 的十六进制
    entries: Vec<TrashEntry>,
}
```

撤销动作（`undo.rs`）：

```rust
UndoAction::RestoreDeletedFile {
    rollback_path: PathBuf,
    original_path: PathBuf,
},
UndoAction::RenameFileBack {
    from: PathBuf, // 新路径
    to: PathBuf,   // 旧路径
},
```

## 6. 路径校验与重命名规则

`rgitui_git::file_ops`：

```rust
pub fn rename_worktree_file(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    new_name: &str,
) -> Result<PathBuf>;

pub fn move_file_to_rollback(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    rollback_dir: &Path,
) -> Result<PathBuf>;

pub fn restore_file_from_rollback(
    repo_path: &Path,
    worktree_path: &Path,
    rollback_path: &Path,
    relative_path: &Path,
) -> Result<()>;
```

校验顺序：

1. 仓库不是 bare，`worktree_path` 非空。
2. `relative_path` 规范化后不含 `..`，且绝对路径以 worktree 为前缀。
3. 目标不是目录、不是符号链接（`symlink_metadata().file_type()`）。
4. 不在 `repo.path()`（git dir）内。
5. 不在任何子模块工作树内（`repo.submodules()` 的 path 前缀判断）。
6. 不是冲突文件（由调用方按 `FileChangeKind` 先过滤）。
7. 重命名时 `new_name` 是单段文件名：非空、不含 `/` `\`、不是 `.`/`..`、不是 Windows 保留名、不以空格或句点结尾。
8. 目标不存在；大小写不敏感文件系统上同一文件视为已存在。
9. 大小写重命名：先改到 `.rgitui-rename-<random>` 临时名，再改到目标名；失败回滚临时名。

## 7. 删除与清理时序

1. 生成 `id`（`uuid::Uuid::new_v4()`，`uuid.workspace = true` 已在 workspace 依赖中），创建回滚目录。
2. `fs::rename(original, rollback)`；跨盘失败时 `fs::copy` + `remove_file`。
3. 写入 journal（临时文件 + 原子 rename）。
4. 刷新，推送撤销项，显示带「撤销」的 toast。
5. 后台清理任务每 30 秒扫描一次：`now >= expires_at + 1` 的条目调用 `trash::delete(rollback_path)`，成功后移除条目。
6. 启动时扫描全部 journal 条目并清理；退出时尽力清理，失败留给下次启动。
7. 撤销：校验回滚路径在回滚根内 → 移除 journal 条目 → `rename(rollback, original)`（跨盘同样复制 + 删除）→ 刷新。

## 8. UI 与键位

- 文件行：在 `FileRowContext::render()` 加 `.on_mouse_down(MouseButton::Right, ...)`，`RowMenuTarget::File { path, staged, conflicted }`。
- 菜单项：
  - 重命名（`F2`）：staged / conflicted / 目录 / 不存在 时禁用。
  - 删除到回收站（`Shift+Delete`）：conflicted / 目录 / 不存在 时禁用。
- 重命名弹窗：新增 `file_rename_dialog.rs`，复用 `dialog_frame::{Dialog, field, field_note}` 与 `TextInput`；`show(path, current_name)`；实时校验；提交发自己的 `FileRenameDialogEvent::{Rename { path, new_name }, Dismissed}`，由 `Workspace` 订阅处理，不借用 `SidebarEvent`。
- keymap（`keymap/registry.rs`）：
  - `FileRename "f2"`，context `"Sidebar && !modal && !TextInput"`。
  - `FileDeleteToTrash "shift-delete"`，同 context。`Delete` 已被现有 `DiscardRow` 占用，不改它。
- toast：复用现有 `workspace.undo.action` 文案，`show_toast_with_action(..., workspace.undo.action, move |_,_,cx| workspace.undo_entry(id, cx))`。
- 刷新后若当前 diff 文件被删除，`Workspace` 清空 diff 或选中相邻文件。

## 9. 错误处理

- 所有 git 层函数返回 `anyhow::Result`，错误信息保留系统错误；workspace 转成 i18n toast，并附简短原因。
- 校验失败在菜单/弹窗阶段尽量前置；后台失败时显示 toast，不改变文件。
- journal 写入失败：回滚目录中的文件保留并记录日志；撤销仍可用（内存中的 action），但重启后无法清理——记录警告。
- journal 损坏：跳过无法解析的条目，不删除未知路径。
- 清理前再次校验 `rollback_path` 的 canonical 路径以回滚根为前缀，防止 journal 被篡改后删除任意文件。

## 10. 测试

- `rgitui_git::file_ops`（`rgitui_test_support::TempRepo`）：
  - 重命名未跟踪 / 已修改文件；索引不变；Git 状态符合预期。
  - 冲突文件、目录、符号链接、`.git` 内路径、工作区外路径、子模块路径全部拒绝。
  - 非法文件名、目标已存在、大小写重命名。
  - 删除到回滚目录、撤销还原、原路径被占用时拒绝。
- `file_trash` 单测：
  - journal 序列化/反序列化、过期判定、路径包含校验、损坏条目跳过。
  - 清理只处理回滚根内的路径。
- workspace 视图测试：右键菜单项、F2 / Shift+Delete 事件、toast 撤销按钮。
- i18n 测试与全量门禁。
- Windows 手工冒烟：真实文件、被占用文件、跨盘仓库、系统回收站确认。

## 11. 实施步骤

1. 新增 `rgitui_git::file_ops` 与 TempRepo 测试（先不接 UI）。
2. 新增 `file_trash` journal、回滚、清理与测试；加入 `trash` 依赖。
3. 扩展 `UndoAction`、sidebar 事件与右键菜单。
4. 重命名弹窗、toast 撤销、刷新与 diff 选择处理。
5. i18n、keymap、`docs/KEYBINDINGS.md`、全量校验与 Windows 冒烟。

## 12. 风险

| 风险 | 应对 |
|---|---|
| 跨盘复制大文件慢 | 只处理单文件；后台执行；toast 显示进行中；失败不删源文件 |
| 文件被占用 / 权限不足 | 保留原文件；错误 toast 带系统原因；不重试覆盖 |
| 崩溃后 journal 残留 | 启动扫描；canonical 路径校验；清理失败保留条目 |
| 多实例并发写 journal | 每仓库一个文件 + 原子写；最后写入者生效；删除前校验 |
| 撤销与清理竞争 | 清理宽限 1 秒；撤销先移除 journal 条目再移动文件 |
| 误删受保护路径 | 统一校验函数；菜单禁用 + 后台二次校验 |
| 新增依赖违反许可要求 | `trash 5.4.0` 为 MIT；提交正文记录来源与理由；CI 许可证检查后续接入 |
