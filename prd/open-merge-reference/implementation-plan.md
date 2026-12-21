# open-merge 参考项整合 · 实现计划

> 依据 `prd/open-merge-reference/requirements.md` 与 `design.md`。
> 用户未要求提交 Git 时，本计划所有任务不包含 commit 步骤；每项先写失败测试再实现，完成后跑对应 crate 测试。
> 实施顺序：P1 → P2；P3 仅保留设计，不在本计划内。

**当前状态（2026-12-21）**：P1 Task 1–4（OM-01/02/04/05）已实现，先写失败测试再实现；`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo test -p rgitui_i18n` 全部通过。未执行 Git 提交；Windows 手工冒烟与 P2（Task 5–8）尚未开始。

**目标：** 交付 P1 四项（CLI 加固、路径兼容、冲突撤销、重命名 index 同步）与 P2 四项（批量 cherry-pick、Push 预检、History for Selection、按文件储藏）。

**约束：** 不新增依赖；不复制 open-merge 源码；UI 只用现有组件与主题 token；新文案中英文同提交补齐。

---

## 文件结构总览

### P1

- 新建 `crates/rgitui_git/src/project/git_cli.rs`：环境变更纯函数、只读配置、Windows 参数引号、路径分批/`--pathspec-from-file` 辅助。
- 修改 `crates/rgitui_git/src/project/mod.rs`：`git_command()` 基础环境清理与非交互默认、新增 `git_read_command()`；`mod git_cli;`。
- 修改 `crates/rgitui_git/src/project/local_ops.rs`：`run_git` / `run_git_commands` 使用统一参数辅助；新增 `stash_save_paths_in` / `stash_save_paths_at`（OM-12，P2）。
- 修改 `crates/rgitui_git/src/project/refresh.rs`、`file_history.rs` 等：只读入口与 UTF-8 日志输出。
- 新建 `crates/rgitui_git/src/project/conflict_undo.rs`：resolve-undo 读取、校验、恢复（OM-04）。
- 修改 `crates/rgitui_git/src/file_ops.rs`：重命名后迁移 stage-0 index 条目及回滚（OM-05）。
- 修改 `crates/rgitui_git/src/project/mod.rs`（`GitProject` 字段/刷新快照，用于 OM-04 可撤销列表）。
- 修改 `crates/rgitui_workspace/src/sidebar.rs`：`RowMenuTarget::File` 增加标记、菜单项与事件（OM-04/12）。
- 修改 `crates/rgitui_workspace/src/workspace/events.rs`、`state.rs` 等：事件分发与刷新。
- 修改 `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`。

### P2

- 新建 `crates/rgitui_git/src/project/block_history.rs`（OM-11）。
- 新建 `crates/rgitui_git/src/project/push_preview.rs`（OM-10）。
- 修改 `crates/rgitui_git/src/project/local_ops.rs`：`cherry_pick_many_at` / `cherry_pick_many_in`（OM-09）。
- 修改 `crates/rgitui_graph/src/lib.rs`：多选拣选菜单、`GraphViewEvent::CherryPickMany`（OM-09）。
- 修改 `crates/rgitui_workspace/src/workspace/commands.rs`、`command_palette.rs`、`keymap/registry.rs`：命令与可用性（OM-09/11）。
- 修改 `crates/rgitui_workspace/src/confirm_dialog.rs`、`workspace/events.rs`、`network.rs`：预检推送流程与确认框变体（OM-10）。
- 修改 `crates/rgitui_diff/src/lib.rs`、`text_select.rs`：选区行范围与 `ShowSelectionHistory` 事件（OM-11）。
- 新建 `crates/rgitui_workspace/src/selection_history_view.rs` 或扩展 `file_history_view.rs` + `workspace/mod.rs` 底部面板模式（OM-11）。
- 修改 `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`（全部新增文案）。

---

## P1

### Task 1：OM-01 Git CLI 基础环境与只读入口

**Files**
- Create: `crates/rgitui_git/src/project/git_cli.rs`
- Modify: `crates/rgitui_git/src/project/mod.rs`
- Modify: `crates/rgitui_git/src/project/refresh.rs`、`file_history.rs` 及其他只读调用点
- Test: `git_cli.rs` 单测 + 子进程集成测试

- [ ] **Step 1：写失败测试**
  - 纯函数测试：`env_overrides` 返回 `GIT_DIR`、`GIT_WORK_TREE`、`GIT_INDEX_FILE` 等的 Remove 项；`GIT_TERMINAL_PROMPT`、`GIT_PAGER`、`GIT_EDITOR`、`GIT_SEQUENCE_EDITOR` 的 Set 项；保留现有英文消息变更。
  - `read_only_config_args()` 包含 `core.fsmonitor=false`、`core.hooksPath=`、`diff.autoRefreshIndex=false`、`hook.post-index-change.enabled=false`、`diff.external=`、`core.attributesFile=`、`submodule.recurse=false`、`log.showSignature=false`、`safe.bareRepository=explicit`；不包含 `GIT_NO_LAZY_FETCH`。
  - 子进程测试：以当前测试二进制在设置 `GIT_DIR` 等环境变量的子进程运行辅助测试，断言 `git_command().current_dir(temp_repo).args(["rev-parse","--show-toplevel"])` 返回 temp_repo。

- [ ] **Step 2：运行并确认失败**

  Run: `cargo test -p rgitui_git git_cli`
  Expected: 编译失败（模块/函数不存在）。

- [ ] **Step 3：实现最小逻辑**
  - `git_command()` 内组合 `english_messages_env` + 新的环境清理/默认值。
  - `git_read_command()` 调用基础命令并追加只读 `-c` 参数、`GIT_OPTIONAL_LOCKS=0`。
  - `push_git_args`/`quoted_against_msys_globbing` 实现 Windows 引号（`#[cfg(windows)]` 使用 `raw_arg`；其他平台直接 `arg`）。
  - 迁移 `refresh.rs` / `file_history.rs` / `mod.rs` 的只读调用点；`refresh.rs` 与 `file_history.rs` 加 `-c i18n.logOutputEncoding=UTF-8`；`file_history.rs` 加 `--no-ext-diff --no-textconv`。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`
  - Expected: 全部通过。
  - Run: `cargo test -p rgitui_git --lib project::network` 或相关网络/认证测试
  - Expected: 通过（代理/凭据行为不变）。

### Task 2：OM-02 路径辅助与 Windows 兼容

**Files**
- Modify: `crates/rgitui_git/src/project/git_cli.rs`
- Modify: `crates/rgitui_git/src/project/local_ops.rs`（`run_git` / `run_git_commands` 使用 `push_git_args`）
- Test: `git_cli.rs` 单测 + 临时仓库集成测试

- [ ] **Step 1：写失败测试**
  - `quoted_against_msys_globbing`：普通字符串 → None；`~x`、`*`、`?`、`a[0]`、含 `"`、含单引号、`{a,b}`、`(x)` → Some，且转义符合 Windows 规则。
  - `batch_paths`：刚好等于上限、单条超限、空输入、多条跨批边界。
  - 集成：路径含空格、中文、`*`、`[` 的文件在临时仓库中执行 `add` / `reset` / `rm` 辅助；构造超长路径列表执行辅助（断言无命令行过长错误）。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git git_cli`
  - Expected: 失败。

- [ ] **Step 3：实现**
  - `run_git_paths(root, args, paths)`：
    - paths 非空：先构造 `--literal-pathspecs` + prefix + `--pathspec-from-file=- --pathspec-file-nul`，NUL 拼接 paths 写入 stdin（若调用方同时需要 stdin 内容则不适用，改为分批）；
    - 若子进程输出含 pathspec-from-file 不支持字样，回退 `--literal-pathspecs` + prefix + `--` + 分批 paths；
    - 保留 stdout/stderr 合并与首个错误返回。
  - `run_git` 改用 `push_git_args` 传参。
  - 在 `local_ops.rs` 暴露 `pub(crate)` 供后续 OM-04/OM-12 使用。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`
  - Expected: 全部通过；Windows 上手工验证见最终冒烟清单。

### Task 3：OM-04 冲突“撤销已解决”

**Files**
- Create: `crates/rgitui_git/src/project/conflict_undo.rs`
- Modify: `crates/rgitui_git/src/project/mod.rs`（`mod conflict_undo;`）
- Modify: `crates/rgitui_workspace/src/sidebar.rs`、`workspace/events.rs`（菜单与事件）
- Modify: `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`
- Test: `conflict_undo.rs` 单测 + `local_ops.rs` 或新模块集成测试 + sidebar 菜单测试

- [ ] **Step 1：写失败测试**
  - 临时仓库构造 merge 冲突（复用现有 `make_repo_with_conflicting_merge` 模式或新建辅助）：
    - 解决（accept ours）后 `resolved_conflict_paths_at` 返回该路径；
    - `revert_conflict_resolutions_at`（或同步内部函数）后 `git ls-files -u` 恢复 3 个 stage，工作区含冲突标记。
    - modify/delete 冲突：解决后撤销恢复 unmerged index 与工作区。
    - 非操作状态返回空/拒绝；外部再次改写 index 后撤销返回 stale。
  - Sidebar 菜单：`revert_conflict == true` 才出现菜单项；点击发出事件。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git conflict_undo`
  - Expected: 失败。
  - Run: `cargo test -p rgitui_workspace sidebar`
  - Expected: 失败（新字段/菜单项不存在）。

- [ ] **Step 3：实现后端**
  - 结构体 `ResolvedConflict` / `ResolvedStage`；`resolved_conflicts_at`：操作状态判断 + `git ls-files --resolve-undo -z` + 过滤当前仍 unmerged。
  - 恢复函数：重新读取操作状态与 resolve-undo，全量校验所有路径当前为 stage-0 且存在于 resolve-undo；双方路径用 `git checkout --merge --no-recurse-submodules --ignore-skip-worktree-bits`；单侧路径用 `git update-index -z --index-info` 写回 stages 后 `git checkout --ours/--theirs`。
  - 导出 `resolved_conflict_paths_at`；workspace 的 `refresh_resolved_conflicts` 在后台查询并更新到 Sidebar（覆盖 inspected worktree），失败视为空。
  - UI：Sidebar 增加 `resolved_conflicts` 集合、`revert_conflict` 标记/事件；workspace 调用异步恢复并刷新。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`、`cargo test -p rgitui_workspace`
  - Expected: 通过；`cargo test -p rgitui_i18n` 通过。

### Task 4：OM-05 重命名 / 移动保留 index 状态

**Files**
- Modify: `crates/rgitui_git/src/file_ops.rs`
- Test: `file_ops.rs` 单测
- 可能修改：`crates/rgitui_git/src/project/git_cli.rs`（若改用 CLI index-info 回退路径）

- [ ] **Step 1：写失败测试**
  - 替换/新增 `rename_leaves_a_tracked_files_index_entry_alone` 为迁移契约：`a.txt` 已暂存修改后改名 `b.txt`，断言 `index.get_path("b.txt",0).id == staged_blob`、旧路径不存在。
  - 未暂存修改改名：index blob 仍为 HEAD 版本，条目在新路径。
  - 未跟踪文件改名：index 无变化（保留旧测试，改名后断言）。
  - 冲突文件 / skip-worktree / 目标路径已有条目：index 不被改写。
  - 反向调用（模拟 undo）：条目迁回旧路径。
  - 仅在大小写不同的改名：条目 path 变为新拼写（Windows 实测，Linux 断言迁移逻辑）。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git file_ops`
  - Expected: 失败（旧契约断言失败）。

- [ ] **Step 3：实现**
  - 在 `rename_worktree_file` 磁盘改名成功后调用 `move_index_entry`；条件不满足直接返回 Ok；`index.write()` 失败时反向 `fs::rename` 回滚并返回 `FileOpError::Io`（或新增 `Index` 变体，视需要）。
  - 同步更新文档注释与已有测试名/断言。
  - 检查 `workspace/undo.rs::RenameFileBack` 反向调用兼容。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git file_ops`
  - Run: `cargo test -p rgitui_workspace`
  - Expected: 通过。

---

## P2

### Task 5：OM-09 批量 cherry-pick 与断点续作

**Files**
- Modify: `crates/rgitui_git/src/project/local_ops.rs`
- Modify: `crates/rgitui_graph/src/lib.rs`
- Modify: `crates/rgitui_workspace/src/workspace/events.rs`、`commands.rs`、`command_palette.rs`、`keymap/registry.rs`
- Modify: `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`
- Test: `local_ops.rs` / 新测试模块 + `rgitui_graph` 菜单测试

- [ ] **Step 1：写失败测试**
  - 纯/集成辅助 `cherry_pick_many_in`：
    - 3 个线性提交按旧→新应用成功，HEAD 提交顺序正确。
    - 中间提交冲突 → `conflicted=true`、`remaining>0`；解决后 `run_continue_subcommand(..., "cherry-pick")` 完成剩余。
    - 冲突后中止：检查 `abort_operation_at` 或直接 `git cherry-pick --abort` 清理状态并回到原 HEAD。
    - 含合并提交：返回错误且 HEAD 不变。
  - 图菜单：多选 ≥2 时出现「拣选所选提交」，单选不出现；事件带正确 oids。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git cherry_pick`
  - Expected: 失败。
  - Run: `cargo test -p rgitui_graph`
  - Expected: 失败（菜单/事件不存在）。

- [ ] **Step 3：实现**
  - 后端 `cherry_pick_many_in` 用 `git_command()` 执行 `git cherry-pick --no-edit <oids...>`，校验合并提交，冲突时解析 `sequencer/todo` 剩余数。
  - 核查 `abort_operation_at` 对批量 cherry-pick 的清理路径：若 libgit2 `cleanup_state` 不足以清理 `sequencer/`，改为优先执行 `git cherry-pick --abort`（或 git reset + 清理状态文件），补测试。
  - `cherry_pick_many_at` 异步包装 + 操作进度/完成/冲突提示；成功刷新。
  - Graph：新增菜单项/动作/事件/多选过滤；workspace 反转选区顺序后调用后端并推 undo（沿用单提交方式）。
  - 命令面板/键位：新增 `CommandId::CherryPickSelected`（不绑定默认键或按现有模式 unbound）；可用性随选择数量更新。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`、`cargo test -p rgitui_graph`、`cargo test -p rgitui_workspace`
  - Expected: 通过。

### Task 6：OM-10 Push 预检

**Files**
- Create: `crates/rgitui_git/src/project/push_preview.rs`
- Modify: `crates/rgitui_git/src/project/mod.rs`（`mod push_preview;`）
- Modify: `crates/rgitui_workspace/src/confirm_dialog.rs`、`workspace/events.rs`
- Modify: `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`
- Test: `push_preview.rs` 单测 + 本地 bare 远端集成测试 + confirm_dialog 测试

- [ ] **Step 1：写失败测试**
  - 纯函数 `classify_push_state(local, remote_tip, exists_locally, ahead, behind)`：覆盖 Ready/Diverged/FetchRequired/远端缺失/相同 tip 等边界。
  - 本地 bare 远端集成（临时仓库，不联网）：远端无分支 → Ready；本地领先 → Ready；远端领先（已 fetch）→ FetchRequired；双方分叉 → Diverged；远端 tip 本地无对象 → FetchRequired。
  - confirm_dialog：新变体文案/图标/严重级别测试。
  - 断言预检路径未传代理参数（检查调用参数/配置为空）。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git push_preview`
  - Expected: 失败。

- [ ] **Step 3：实现**
  - `PushInspection` / `PushTargetState` / `inspect_push_at`：复用 `push_target` 解析目标；`run_git_network_command_with_config` 执行 `ls-remote --exit-code --refs -- <url> <target>`，不传额外配置（无代理）；退出码 2 视为远端无分支；解析 tip 后按状态判定；返回 `ahead/behind`。
  - workspace：`ToolbarEvent::Push` 及命令调用改为先预检：
    - Err → 直接原推送；
    - Ready → 原推送；
    - Diverged → `ConfirmAction::PushDiverged { remote, branch, ahead, behind }` 确认后 `push_default_at(true, ...)`；
    - FetchRequired → `ConfirmAction::PushNeedsFetch { remote, behind }` 确认后触发现有 fetch。
  - `ConfirmAction` 新变体接入 `text` / `confirm_label` / 图标 / `events.rs` 的确认分发 / 测试。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`、`cargo test -p rgitui_workspace`
  - Expected: 通过；手工验证正常推送无额外弹窗。

### Task 7：OM-11 History for Selection

**Files**
- Create: `crates/rgitui_git/src/project/block_history.rs`
- Modify: `crates/rgitui_git/src/project/mod.rs`（`mod block_history;`）
- Modify: `crates/rgitui_diff/src/lib.rs`、`text_select.rs`（选区行范围与事件）
- Create/Modify: `crates/rgitui_workspace/src/selection_history_view.rs`（或扩展 `file_history_view.rs`）
- Modify: `crates/rgitui_workspace/src/workspace/{mod,layout,events,commands}.rs`、`command_palette.rs`、`keymap/registry.rs`
- Modify: `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`
- Test: `block_history.rs` 单测/集成 + workspace view 测试

- [ ] **Step 1：写失败测试**
  - 行号映射纯函数：修改行、纯新增、删除、前后偏移、多 hunk、无修改。
  - 输出解析纯函数：多提交样本、新增文件（before 空）、删除文件（after 空）、无记录、截断。
  - 集成（临时仓库 3 次提交 + 未提交修改）：`compute_block_history` 返回 3 条修订且 before/after 正确；纯新增选区返回空/`local_only`；limit=2 时 truncated。
  - DiffViewer 事件：有选区时触发命令产生正确 path/range；无选区不触发。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git block_history`
  - Expected: 失败。

- [ ] **Step 3：实现后端**
  - `compute_block_history`：只读入口 `git -c diff.relative=false diff --no-color --no-ext-diff --unified=0 HEAD -- <path>` 映射行号；再执行 `git -c i18n.logOutputEncoding=UTF-8 log --no-color --no-ext-diff --no-textconv --format=... -L<start>,<end>:<rel> HEAD`。
  - 子进程流式读取、输出上限、修订上限、取消（复用 `project/cancel.rs` 的取消/进程管理能力）。
  - 解析提交头与 diff 段为 `BlockRevision { before, after }`；无映射返回空结果标记。

- [ ] **Step 4：实现 UI**
  - DiffViewer：从当前文本/行选区得到文件内行范围（unified/side/文件视图取源文件行号）；新增命令 `DiffHistoryForSelection`、右键菜单项、命令面板；触发 `ShowSelectionHistory` 事件（事件包含 path 与 range）。
  - Workspace：新增底部面板 `SelectionHistory`（或复用 FileHistory 面板）：后台查询、代际校验丢弃过期结果、列表展示提交元信息、选中行显示 before/after 文本块、操作选中提交进入现有提交详情/diff 路径。
  - 刷新/切换仓库/关闭面板处理清空与取消。

- [ ] **Step 5：验证**
  - Run: `cargo test -p rgitui_git`、`cargo test -p rgitui_diff`、`cargo test -p rgitui_workspace`
  - Expected: 通过。

### Task 8：OM-12 按文件部分储藏

**Files**
- Modify: `crates/rgitui_git/src/project/local_ops.rs`
- Modify: `crates/rgitui_workspace/src/sidebar.rs`、`workspace/events.rs`
- Modify: `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`
- Test: `local_ops.rs` 集成测试 + sidebar 菜单测试

- [ ] **Step 1：写失败测试**
  - `stash_save_paths_in`：
    - 两文件修改，仅 stash `a.txt` → `a.txt` 回到 HEAD，`b.txt` 修改保留；stash 列表 +1；apply/pop 后 `a.txt` 修改回来。
    - 未跟踪文件（`include_untracked=true`）→ 工作区文件消失，pop 恢复。
    - 已暂存修改文件 → stash 包含该改动，其他暂存文件仍在 index。
    - 冲突文件路径 → 返回错误；无本地变化 → nothing 错误。
    - 稀疏 checkout skip-worktree 路径不被影响。
  - Sidebar：非冲突文件行出现「储藏此文件的更改」；未跟踪文件标记 `untracked=true`；冲突文件不出现；触发事件。

- [ ] **Step 2：运行并确认失败**
  - Run: `cargo test -p rgitui_git stash`
  - Expected: 失败。

- [ ] **Step 3：实现**
  - `stash_save_paths_in` 用 `git_command()` 构造 `git stash push [-m msg] [-u]` + OM-02 路径辅助；检测 `No local changes to save` 输出。
  - `stash_save_paths_at` 异步包装，复用 `begin_operation` / `refresh.gather` / `complete_op` / 失败上报。
  - Sidebar `RowMenuTarget::File` 增加 `untracked`（及菜单项）与 `SidebarEvent::StashFile`；workspace 调用后端。

- [ ] **Step 4：验证**
  - Run: `cargo test -p rgitui_git`、`cargo test -p rgitui_workspace`
  - Expected: 通过。

---

## 最终校验与手工冒烟

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cargo test -p rgitui_i18n`
- [ ] Windows 手工冒烟（按 design.md 第 8 节清单）：
  - [ ] 带空格/中文/`*`/`[]` 路径的 stage/unstage/checkout/stash
  - [ ] 外部设置 `GIT_DIR` 后打开仓库不受影响
  - [ ] merge 冲突解决后还原冲突解决，再重新解决
  - [ ] 重命名已暂存文件、仅大小写重命名、撤销
  - [ ] 多选提交批量拣选、冲突继续、中止
  - [ ] push 正常直推无弹窗；分叉确认 force-with-lease；落后提示先 fetch
  - [ ] diff 选行查看历史（含本地修改与纯新增行）
  - [ ] 侧边栏按文件储藏与 stash 面板 pop
- [ ] 核对 `git status --short` 与提交内容：仅相关代码/文案/PRD，无截图、日志、测试产物；按项拆分提交（如用户要求提交）。

## 需求覆盖对照

| 需求 | Task |
|---|---|
| OM-01 | Task 1 |
| OM-02 | Task 2 |
| OM-04 | Task 3 |
| OM-05 | Task 4 |
| OM-09 | Task 5 |
| OM-10 | Task 6 |
| OM-11 | Task 7 |
| OM-12 | Task 8 |
| P3（OM-06/13/14/15/16/19/20） | 仅 design.md 第 6 节草案，不在本计划 |
