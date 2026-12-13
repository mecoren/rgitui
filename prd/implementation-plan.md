# diff 内查找 + 文件管理 · 实现计划

> 依据已确认的 `prd/diff-search/{requirements,design}.md` 与 `prd/file-management/{requirements,design}.md`。
> 用户未要求提交 Git：本计划所有任务都不包含 commit 步骤；每个任务以失败测试开始。

**目标：** 在 rgitui 中交付 C1 diff 内查找与 B7 文件管理（重命名 / 删除到回收站 / 撤销），保持 MIT、零 AGPL 代码复制。

**架构：**

- C1 全部落在 `rgitui_diff`：新增纯逻辑 `find.rs`，`DiffViewer` 持有 `FindState` 与 `TextInput`，`RowPainter` 在 `code_runs` 里叠加高亮。
- B7 分两层：`rgitui_git::file_ops` 做路径校验与文件系统操作，`rgitui_workspace::file_trash` 做回滚目录、journal、撤销与系统回收站；UI 走 sidebar 右键菜单 + 重命名弹窗 + 带撤销按钮的 toast。

**技术栈：** Rust、GPUI、git2、serde、`trash 5.4.0`（MIT）、`uuid`（已有 workspace 依赖）。

---

## 文件结构

### C1

- 新建 `crates/rgitui_diff/src/find.rs`：匹配数据结构、纯查找函数、大小写映射、匹配上限。
- 修改 `crates/rgitui_diff/src/lib.rs`：`DiffViewer` 字段、行变化重算、跳转、查找栏渲染、命令方法。
- 修改 `crates/rgitui_diff/src/text_select.rs`：把 `SourceRows::{len, drawn}` 提升为 `pub(crate)` 供 `find.rs` 使用。
- 修改 `crates/rgitui_diff/src/row_view.rs`：`FindOverlay`、`overlay_highlights`、`RowPainter::find`、`code_runs` 叠加。
- 修改 `crates/rgitui_diff/src/file_view.rs`：文件视图把 `FindOverlay` 传进行绘制。
- 修改 `crates/rgitui_workspace/src/keymap/registry.rs`、`command_palette.rs`、`workspace/commands.rs`：`DiffFind*` 命令与键位。
- 修改 `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`：`diff.find.*`。
- 修改 `docs/KEYBINDINGS.md`：由现有 generate 测试/工具重新生成。

### B7

- 新建 `crates/rgitui_git/src/file_ops.rs`：路径校验、重命名、移入回滚目录、从回滚目录还原。
- 修改 `crates/rgitui_git/src/lib.rs`：`pub mod file_ops;`。
- 新建 `crates/rgitui_workspace/src/file_trash.rs`：`TrashJournal`、回滚路径、过期清理、系统回收站后端 trait。
- 修改 `crates/rgitui_workspace/src/lib.rs`：`mod file_trash;`。
- 修改 `crates/rgitui_workspace/Cargo.toml`：`trash = "5.4"`、`uuid.workspace = true`。
- 修改 `crates/rgitui_workspace/src/workspace/undo.rs`：`RestoreDeletedFile`、`RenameFileBack` 与 `apply_undo` 分支。
- 修改 `crates/rgitui_workspace/src/sidebar.rs`：`SidebarEvent::FileRename/FileDelete`、`RowMenuTarget::File`、文件行右键、菜单项。
- 修改 `crates/rgitui_workspace/src/workspace/events.rs`：处理事件、后台执行、刷新、撤销与 toast。
- 新建 `crates/rgitui_workspace/src/file_rename_dialog.rs`：文件重命名弹窗与校验。
- 修改 `crates/rgitui_workspace/src/lib.rs`、`workspace/mod.rs`：注册 dialog。
- 修改 `crates/rgitui_workspace/src/keymap/registry.rs`、`workspace/commands.rs`：`FileRename` / `FileDeleteToTrash`。
- 修改 i18n 两个文件、`docs/KEYBINDINGS.md`。

---

## Task 1：查找纯逻辑与测试

**Files:**
- Create: `crates/rgitui_diff/src/find.rs`
- Modify: `crates/rgitui_diff/src/lib.rs`（`mod find;`）
- Modify: `crates/rgitui_diff/src/text_select.rs`（`len`、`drawn` 改 `pub(crate)`）
- Test: `crates/rgitui_diff/src/find.rs` 内 `#[cfg(test)] mod tests`

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn empty_query_has_no_matches() {
    let rows = unified_rows(["alpha", "beta"]);
    assert!(search_rows(&rows, &[UNIFIED_SCOPE], "", false).is_empty());
}

#[test]
fn case_sensitive_matches_exact_substring() {
    let rows = unified_rows(["Alpha alpha"]);
    let hits = search_rows(&rows, &[UNIFIED_SCOPE], "alpha", true);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].range, 6..11);
}

#[test]
fn case_insensitive_maps_back_to_original_bytes() {
    let rows = unified_rows(["Ärger ärger"]);
    let hits = search_rows(&rows, &[UNIFIED_SCOPE], "ärger", false);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[1].range, 7..13);
}

#[test]
fn continuation_rows_are_not_searched_twice() {
    // 构造带 continuation 的 unified rows，断言只命中的首段行。
    let rows = unified_rows_with_continuation([("abcdef", "ghijkl")]);
    let hits = search_rows(&rows, &[UNIFIED_SCOPE], "def", false);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].row, 0);
}

#[test]
fn matches_are_capped() {
    let rows = unified_rows([&"a".repeat(20_000)]);
    let hits = search_rows(&rows, &[UNIFIED_SCOPE], "a", false);
    assert_eq!(hits.len(), MAX_MATCHES);
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_diff --lib find::tests`
Expected: 编译失败（`find` 模块/`search_rows`/`MAX_MATCHES` 不存在）。

- [ ] **Step 3：实现最小逻辑**

`find.rs`：

```rust
use std::ops::Range;

use crate::text_select::SourceRows;

pub(crate) const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindMatch {
    pub scope: u64,
    pub row: u32,
    pub range: Range<usize>,
}

pub(crate) fn search_rows(
    rows: &SourceRows,
    scopes: &[u64],
    query: &str,
    case_sensitive: bool,
) -> Vec<FindMatch> {
    // 逐行、逐 scope 取 drawn() 文本；跳过 continuation；大小写映射后回填原区间。
}
```

`lib.rs` 增加 `mod find;`；`text_select.rs` 的 `fn len`、`fn drawn` 改为 `pub(crate) fn`。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_diff --lib find::tests`
Expected: PASS。

---

## Task 2：高亮区间叠加

**Files:**
- Modify: `crates/rgitui_diff/src/row_view.rs`
- Test: `crates/rgitui_diff/src/row_view.rs` 内 `#[cfg(test)] mod tests`

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn overlay_splits_syntax_span_at_match_boundaries() {
    let base = vec![(0..10, style_a())];
    let out = overlay_highlights(base, &[(3..6, style_b())]);
    assert_eq!(ranges(&out), vec![0..3, 3..6, 6..10]);
    assert_eq!(out[1].1.background, style_b().background);
    assert_eq!(out[0].1.background, style_a().background);
}

#[test]
fn overlay_adds_match_inside_empty_line() {
    let out = overlay_highlights(Vec::new(), &[(0..2, style_b())]);
    assert_eq!(ranges(&out), vec![0..2]);
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_diff --lib row_view::tests::overlay`
Expected: 编译失败（函数不存在）。

- [ ] **Step 3：实现 `overlay_highlights`**

```rust
pub(crate) fn overlay_highlights(
    syntax: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    find: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    // 有序、不重叠地把 find 区间切入 syntax；重叠片段克隆语法样式并替换 background。
}
```

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_diff --lib row_view::tests::overlay`
Expected: PASS。

---

## Task 3：DiffViewer 状态、重算与跳转

**Files:**
- Modify: `crates/rgitui_diff/src/lib.rs`
- Modify: `crates/rgitui_diff/src/find.rs`
- Test: `crates/rgitui_diff/src/find.rs` 内纯状态测试

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn next_wraps_from_last_to_first() {
    let mut state = FindState::with_matches(vec![m(0, 0..1), m(1, 0..1)]);
    state.current = Some(1);
    state.next();
    assert_eq!(state.current, Some(0));
}

#[test]
fn prev_wraps_from_first_to_last() {
    let mut state = FindState::with_matches(vec![m(0, 0..1), m(1, 0..1)]);
    state.current = Some(0);
    state.prev();
    assert_eq!(state.current, Some(1));
}

#[test]
fn empty_matches_leave_current_none() {
    let mut state = FindState::default();
    state.next();
    assert_eq!(state.current, None);
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_diff --lib find::tests`
Expected: FAIL（`FindState` 方法不存在）。

- [ ] **Step 3：实现状态与接线**

- `FindState { open, case_sensitive, query, matches, current, dirty }`，实现 `next/prev/recompute`。
- `DiffViewer` 新增 `find: FindState`、`find_input: Entity<TextInput>`；在 `new()` 创建并订阅 `TextInputEvent::{Changed, Submit}`。
- 行安装函数（`install_diff` / `install_three_way_rows` / 文件视图安装）设置 `find.dirty = true`。
- `render()` 开头：若 `find.open && find.dirty`，用当前 presentation 的 `SourceRows` 重算。
- `find_next/find_prev` 调 `scroll_row_into_view(row, ScrollStrategy::Center, cx)`。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_diff --lib find::tests`
Expected: PASS。

---

## Task 4：查找栏 UI、键位与 i18n

**Files:**
- Modify: `crates/rgitui_diff/src/lib.rs`（`render_find_bar`、`render_file_view`）
- Modify: `crates/rgitui_diff/src/row_view.rs`（`RowPainter.find`、`code_runs`）
- Modify: `crates/rgitui_workspace/src/keymap/registry.rs`
- Modify: `crates/rgitui_workspace/src/command_palette.rs`
- Modify: `crates/rgitui_workspace/src/workspace/commands.rs`
- Modify: `crates/rgitui_i18n/src/en.rs`
- Modify: `assets/locales/zh-CN.json`

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn find_bar_opens_and_counts_matches() {
    // ViewTest：设置 3 行 diff，按 Ctrl+F，输入 "a"，断言计数 "1/3"。
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_workspace --test view_tests find_bar_opens -- --test-threads=1`
Expected: FAIL（查找栏不存在）。

- [ ] **Step 3：实现 UI 与键位**

- `render_find_bar(cx)`：`TextInput` + `Aa` + 计数 + 上一个/下一个 + 关闭。
- `render()` 与 `render_file_view()` 在 header 后插入查找栏。
- `RowPainter` 增加 `find: Option<FindOverlay>`；`code_runs` 用 `overlay_highlights`。
- keymap：`DiffFind "secondary-f"`、`DiffFindClose "escape" in "DiffViewer && FindOpen && !modal"`；`TextInput.clear_on_escape = false`。
- 命令：`DiffFind` / `DiffFindNext` / `DiffFindPrevious` / `DiffFindClose`。
- i18n：`diff.find.*` 中英文。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_workspace --test view_tests find_bar_opens -- --test-threads=1`
Expected: PASS。

---

## Task 5：C1 全量验证

- [ ] `cargo test -p rgitui_diff`
- [ ] `cargo test -p rgitui_i18n`
- [ ] `cargo test -p rgitui_workspace --test view_tests -- --test-threads=1`
- [ ] `cargo fmt --all`
- [ ] `cargo clippy -p rgitui_diff -p rgitui_workspace --all-targets -- -D warnings`
- [ ] Windows 手工冒烟：大 diff、side-by-side、冲突、文件视图、换行、中文、`Esc`。

---

## Task 6：git 层文件操作

**Files:**
- Create: `crates/rgitui_git/src/file_ops.rs`
- Modify: `crates/rgitui_git/src/lib.rs`
- Test: `crates/rgitui_git/src/file_ops.rs` 内 `#[cfg(test)] mod tests`（`TempRepo`）

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn rename_untracked_file_changes_only_the_worktree() {
    let repo = TempRepo::new();
    repo.write("a.txt", "a");
    rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt").unwrap();
    assert!(repo.path().join("b.txt").exists());
    assert_eq!(repo.status("a.txt"), Some(Status::WT_NEW)); // 索引未变
}

#[test]
fn rejects_git_dir_and_submodule_paths() {
    assert!(rename_worktree_file(..., Path::new(".git/config"), "x").is_err());
}

#[test]
fn case_only_rename_works() {
    // Windows 上 a.txt -> A.txt
}

#[test]
fn rename_refuses_existing_target() {
    // b.txt 已存在时返回 Err
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_git file_ops`
Expected: 编译失败（模块不存在）。

- [ ] **Step 3：实现**

- `validate_relative_path`、`is_protected`、`validate_new_name`、`rename_worktree_file`、`move_file_to_rollback`、`restore_file_from_rollback`。
- 只处理文件；拒绝目录、符号链接、`.git`、子模块、工作区外、`..`。
- 大小写重命名走临时名。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_git file_ops`
Expected: PASS。

---

## Task 7：回滚目录与 journal

**Files:**
- Create: `crates/rgitui_workspace/src/file_trash.rs`
- Modify: `crates/rgitui_workspace/src/lib.rs`
- Modify: `crates/rgitui_workspace/Cargo.toml`
- Test: `crates/rgitui_workspace/src/file_trash.rs` 内 `#[cfg(test)] mod tests`

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn journal_round_trips_entries() {
    let dir = tempdir();
    let mut journal = TrashJournal::load(dir.path(), "repo-key");
    journal.push(entry("a.txt"));
    journal.save().unwrap();
    let loaded = TrashJournal::load(dir.path(), "repo-key");
    assert_eq!(loaded.entries.len(), 1);
}

#[test]
fn expired_entries_are_purged_through_sink() {
    // FakePurgeSink 记录被清理的路径；过期条目走 sink，未过期不走。
}

#[test]
fn purge_refuses_paths_outside_the_rollback_root() {
    // 篡改 rollback_path 到根外，断言不调用 sink。
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_workspace file_trash`
Expected: 编译失败（模块/依赖不存在）。

- [ ] **Step 3：实现**

- `TrashEntry`、`TrashJournal::{load, save, push, remove, expired}`。
- `trait PurgeSink { fn purge(&self, path: &Path) -> anyhow::Result<()>; }`，生产实现 `OsTrash` 调 `trash::delete`。
- `stage_delete`：创建回滚目录，调用 `file_ops::move_file_to_rollback`，写 journal。
- `restore`：校验路径在回滚根内，移除条目，调用 `file_ops::restore_file_from_rollback`。
- `purge_expired(now)` / `purge_all()`。
- `Cargo.toml` 加 `trash = "5.4"`、`uuid.workspace = true`。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_workspace file_trash`
Expected: PASS。

---

## Task 8：撤销动作与侧边栏菜单

**Files:**
- Modify: `crates/rgitui_workspace/src/workspace/undo.rs`
- Modify: `crates/rgitui_workspace/src/sidebar.rs`
- Modify: `crates/rgitui_workspace/src/workspace/events.rs`
- Test: `crates/rgitui_workspace/src/workspace/undo.rs`、sidebar 视图测试

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn undo_action_rename_file_back_keeps_paths() {
    let action = UndoAction::RenameFileBack {
        from: "/w/b.txt".into(),
        to: "/w/a.txt".into(),
    };
    // 断言字段与 match 分支存在。
}

#[test]
fn sidebar_file_row_menu_offers_rename_and_delete() {
    // ViewTest：展开 Unstaged，右键文件行，断言两项菜单。
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_workspace undo::tests sidebar_file_row_menu -- --test-threads=1`
Expected: FAIL。

- [ ] **Step 3：实现**

- `UndoAction::RestoreDeletedFile { rollback_path, original_path }`、`RenameFileBack { from, to }`；`apply_undo` 后台调用 restore / rename，成功后 `project.refresh()`，失败 toast。
- `SidebarEvent::{FileRenameRequested(String), FileDelete(String)}`。
- `RowMenuTarget::File { path, staged, conflicted }`；`items()` 加重命名/删除；文件行 `.on_mouse_down(Right, ...)`。
- `events.rs`：删除调用 `file_trash::stage_delete` + `push_undo_tracked` + toast 撤销；重命名先开弹窗。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_workspace undo::tests sidebar_file_row_menu -- --test-threads=1`
Expected: PASS。

---

## Task 9：重命名弹窗

**Files:**
- Create: `crates/rgitui_workspace/src/file_rename_dialog.rs`
- Modify: `crates/rgitui_workspace/src/lib.rs`
- Modify: `crates/rgitui_workspace/src/workspace/mod.rs`（dialogs 注册）
- Modify: `crates/rgitui_workspace/src/workspace/events.rs`（订阅）
- Test: `crates/rgitui_workspace/src/file_rename_dialog.rs` 内单测

- [ ] **Step 1：写失败测试**

```rust
#[test]
fn empty_name_is_rejected() {
    assert_eq!(validate_file_name("", &dir), Err(NameProblem::Empty));
}

#[test]
fn path_separator_is_rejected() {
    assert_eq!(validate_file_name("a/b", &dir), Err(NameProblem::Separator));
}

#[test]
fn existing_target_is_rejected() {
    // dir/b.txt 已存在
    assert_eq!(validate_file_name("b.txt", &dir), Err(NameProblem::Exists));
}
```

- [ ] **Step 2：运行并确认失败**

Run: `cargo test -p rgitui_workspace file_rename_dialog`
Expected: FAIL。

- [ ] **Step 3：实现**

- `FileRenameDialogEvent::{Rename { path, new_name }, Dismissed}`。
- `FileRenameDialog::show(path, current_name, cx)`；`TextInput` 预填并全选；实时校验；Enter 提交，Esc 关闭。
- `Dialog`/`field`/`field_note` 复用现有风格。
- workspace 订阅：`Rename` 后后台调用 `file_ops::rename_worktree_file`，刷新，push undo，toast。

- [ ] **Step 4：运行并确认通过**

Run: `cargo test -p rgitui_workspace file_rename_dialog`
Expected: PASS。

---

## Task 10：B7 收尾与全量验证

- [ ] keymap：`FileRename "f2"`、`FileDeleteToTrash "shift-delete"`（`"Sidebar && !modal && !TextInput"`）。
- [ ] i18n：`sidebar.file_*`、`file_rename.*`、`file_ops.*` 中英文。
- [ ] `docs/KEYBINDINGS.md` 重新生成。
- [ ] `cargo test -p rgitui_workspace file_trash file_rename_dialog undo`
- [ ] `cargo test -p rgitui_i18n`
- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Windows 手工冒烟：右键菜单、F2、Shift+Delete、撤销、回收站、重启清理、跨盘仓库。

---

## 自检

- 覆盖需求：C1 FR-1..FR-10 → Task 1–5；B7 FR-1..FR-11 → Task 6–10。
- 无 TBD/TODO；所有任务都有失败测试与运行命令。
- 类型命名在 Task 1/3/6/7/8/9 间一致：`FindMatch`、`FindState`、`FindOverlay`、`TrashEntry`、`TrashJournal`、`RestoreDeletedFile`、`RenameFileBack`、`FileRenameDialogEvent`。
- 不提交 Git，符合用户要求。
