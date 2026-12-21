# open-merge 参考项整合 · 设计文档

## 1. 需求理解

借鉴 open-merge（Openidea 分支）在 Git 底层调用、冲突恢复、部分提交与历史查询上的实现经验，在 rgitui 现有 `rgitui_git`（git2 + CLI）与 GPUI 架构内独立实现 P1 四项、P2 四项，保持 MIT、零新增依赖、不照搬 AGPL/IDE 代码。P3 项只留设计轮廓。

## 2. 架构与落点总览

| 层 | 负责 | 涉及项 |
|---|---|---|
| `crates/rgitui_git/src/project/` | Git CLI 封装、文件重命名、冲突恢复、cherry-pick、push 预检、block history、路径储藏 | OM-01/02/04/05/09/10/11/12 |
| `crates/rgitui_git/src/file_ops.rs` | 工作区重命名与 index 条目迁移 | OM-05 |
| `crates/rgitui_graph` | 多选提交菜单与事件 | OM-09 |
| `crates/rgitui_diff` | 选区事件、line range 获取（只读扩展） | OM-11 |
| `crates/rgitui_workspace` | 菜单项、事件分发、对话框、新视图 | OM-04/09/10/11/12 |
| `crates/rgitui_i18n`、`assets/locales/zh-CN.json` | 新增中英文文案 | 全部 |

不新增 crate，不改依赖图方向；`rgitui_git` 不依赖 `rgitui_diff` / `rgitui_workspace`。

---

## 3. 共性基础设计

### 3.1 Git CLI 封装（OM-01 + OM-02）

**现状落点**

- `crates/rgitui_git/src/project/mod.rs::git_command()`：已做 Windows `CREATE_NO_WINDOW` 与 `english_messages_env`，未清理继承环境、未设置非交互默认值、未区分只读。
- `local_ops.rs::run_git` / `run_git_commands`，以及 `auth.rs`、`refresh.rs`、`file_history.rs`、`sparse.rs` 等直接使用 `git_command().args(...)`。
- 依赖方向：`auth.rs` 的网络命令有独立环境与 askpass 逻辑，不能破坏。

**设计决策**

| 决策 | 选择 | 理由 |
|---|---|---|
| 基础环境清理 | 在 `git_command()` 统一 `env_remove` 继承的 Git 重定向变量 | GUI 进程常从终端继承 `GIT_DIR` 等，会悄悄操作错误仓库 |
| 非交互默认 | 基础命令设置 `GIT_TERMINAL_PROMPT=0`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_SEQUENCE_EDITOR=true` | 所有调用都来自 GUI；蹦出编辑器/分页器会挂起；调用点显式 `.env()` 仍可覆盖 |
| 只读限制 | 独立 `git_read_command()`，不塞进 `git_command()` | hooks / signing / lazy fetch / 网络必须保留给写与网络命令 |
| 只读参数 | `-c` 禁 fsmonitor/hooks/external diff/attributes/签名展示/子模块递归；`GIT_OPTIONAL_LOCKS=0` | 读操作不该触发用户配置里的程序，也不该写 index 锁 |
| lazy fetch / 协议 | **不设置** `GIT_NO_LAZY_FETCH=1`、`GIT_ALLOW_PROTOCOL=""` | open-merge 用于“不受信任项目”模式；rgitui 默认信任本地仓库，禁用会让 partial clone 读内容失败 |
| 输出稳定 | 只读命令加 `-c core.quotepath=off -c color.ui=false`；日志读取加 `-c i18n.logOutputEncoding=UTF-8` | 路径含中文不被引号转义；提交消息按 UTF-8 解码而非用户的 `i18n.logOutputEncoding` |
| 根相对 diff | 需要解析 diff 的命令加 `-c diff.relative=false` | 用户配置 `diff.relative=true` 会让路径相对子目录，解析失败 |
| Windows 引号 | 参数工具函数 `push_git_args(cmd, args)`：判定到 glob 敏感字符时按 Windows 规则加双引号并 `raw_arg` | MSYS2/Cygwin 的 git.exe 会把未加引号的 `*`、`?`、`[]`、引号、括号展开；Git for Windows 对已加引号的同一参数解析结果不变 |
| 路径 bulk 传递 | `run_git_paths`：`--literal-pathspecs` + `--pathspec-from-file=- --pathspec-file-nul`，路径经 stdin 以 NUL 分隔 | 不受 Windows 命令行长度限制（~32K），也避免通配符匹配 |
| 老 git 回退 | 识别 `unknown option` / `unrecognized option` 中 pathspec-from-file 字样后，回退 `-- <paths>` 并按平台上限分批 | pathspec-from-file 需要较新 git；不能因旧 Git 直接失败 |
| 分批函数 | 纯函数 `batch_paths(base_len, paths, limit)` 返回切片批次 | 可单测边界，复用于回退路径 |

**建议代码结构（不照抄 open-merge）**

```rust
// crates/rgitui_git/src/project/git_cli.rs（新模块，供 project 模块使用）
pub(super) const READ_ONLY_CONFIG_ARGS: &[&str];
pub(super) fn base_env_changes() -> Vec<EnvChange>;

pub(crate) fn push_git_args(cmd: &mut Command, args: &[&str]);
pub(crate) fn quoted_against_msys_globbing(arg: &str) -> Option<String>;
pub(crate) fn batch_paths(base_len: usize, paths: &[String], limit: usize) -> Vec<Range<usize>>;
pub(crate) fn run_git_paths(root: &Path, args: &[&str], paths: &[String]) -> Result<Output>;
pub(crate) fn run_git_paths_batched(root: &Path, args: &[&str], paths: &[String]) -> Result<Output>;
```

`git_command()` 保留原签名供现有调用点使用并叠加 `base_env_changes()`，新增 `git_read_command()` 给只读路径（追加 `READ_ONLY_CONFIG_ARGS` 与 `GIT_OPTIONAL_LOCKS=0`）；`run_git` 改为调用 `push_git_args`，使现有 `local_ops` CLI 调用自动获得 Windows 引号保护。`run_git_paths` 目前固定走普通写命令入口，未来若有只读子命令支持 `--pathspec-from-file` 再增加只读变体（避免保留未使用枚举）。

**只读调用点审计（实施时逐个确认）**

- `refresh.rs` 中 `git_command()` 的两处日志/引用读取 → 改只读入口 + `i18n.logOutputEncoding=UTF-8`。
- `file_history.rs::compute_file_history_at` 的 `git log` → 改只读入口 + UTF-8 + `--no-ext-diff --no-textconv`。
- `mod.rs` 中 `rev-parse` / `merge-base` / `for-each-ref` 等元数据读取 → 改只读入口。
- `search.rs`、`blame` 若走 CLI → 按只读处理（blame 保持 `--no-textconv` 语义需测试）。
- `local_ops.rs` 的序列器 continue/abort、worktree 命令、`read_tree_checkout` 等写操作 → 保持 `git_command()`。
- `auth.rs` / `network.rs` → 保持现状，不改代理与凭据路径。

**测试**

- 纯函数单测：`env_overrides` 的 remove/set 列表；`read_only_config_args` 顺序；`quoted_against_msys_globbing` 覆盖无反斜杠、含 `"`、尾部 `\`、`~`、`*`、`[]`；`batch_paths` 覆盖刚好等于上限、单条超限、空列表。
- 子进程集成测试：用当前测试二进制在设置了 `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` 的子进程里运行一个 `#[test]` 命名的辅助测试，调用 `git_command()` / `git_read_command()` 执行 `rev-parse --show-toplevel`，断言指向当前临时仓库而非外部目录。
- 现有全部测试必须保持绿色，尤其 `auth.rs`、`network.rs`、`hooks.rs`、`rebase.rs`、`worktree_patch.rs`、`sparse` 相关测试。

---

## 4. P1 详细设计

### 4.1 OM-04 冲突“撤销已解决”

**现状落点**

- 冲突解决：`local_ops.rs::resolve_conflict_at` / `accept_conflict_ours_at` / `accept_conflict_theirs_at` / `stage_conflict_worktree_at`；已有 `ConflictSnapshot` 防外部覆盖。
- 冲突 UI 在 `rgitui_diff` 的三栏视图，已支持逐冲突选择与剩余冲突填充。
- 全仓无 `resolve-undo` 处理；解决后文件进入暂存列表（stage-0），无法回到冲突。

**行为契约（从 Git 行为验证得出）**

- 解决冲突（`git add` 或等价写入 stage-0）后，Git 在 index 的 `resolve-undo` 扩展里保留原 stage 1–3 的 `(mode, oid)`。
- `git checkout --merge -- <path>` 能读取 `resolve-undo` 恢复双方冲突（实测：解决后 index 仅 stage-0，执行后恢复 stage 1–3 并重写冲突标记）。
- modify/delete 只有一侧存在，`checkout --merge` 不能恢复；需先把保存的 stages 写回 index，再检出存在的一侧文件。
- 该能力只在 merge/rebase/revert/cherry-pick/am 等操作进行中有意义；操作结束后应隐藏入口。

**数据结构与接口**

新增 `crates/rgitui_git/src/project/conflict_undo.rs`：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConflict {
    pub path: String,
    /// 1..=3；保存的是原始一侧，可能只有 stage 2 或 3（modify/delete）。
    pub stages: Vec<ResolvedStage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStage {
    pub stage: u8,
    pub mode: String,
    pub oid: String,
}

impl GitProject {
    /// 列出当前进行中操作里可撤销的已解决冲突路径。
    pub fn resolved_conflicts_at(&self, worktree_path: &Path) -> Result<Vec<ResolvedConflict>>;
    /// 把指定路径恢复为未解决冲突状态。
    pub fn revert_conflict_resolutions_at(
        &mut self,
        paths: Vec<String>,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>>;
}
```

实现要点：

1. **操作状态判断**：`git2::Repository::open(worktree_path)?.state()` 必须属于 `Merge | Revert | RevertSequence | CherryPick | CherryPickSequence | Rebase | RebaseInteractive | RebaseMerge | ApplyMailbox | ApplyMailboxOrRebase`。git2 识别不到 sequencer rebase 时，回退检查 `git_dir` 下 `rebase-merge` / `rebase-apply` / `MERGE_HEAD` / `CHERRY_PICK_HEAD` / `REVERT_HEAD` / `REBASE_HEAD` 文件存在性。
2. **读取 resolve-undo**：用只读入口执行 `git ls-files --resolve-undo -z`，按 NUL 切分，每条 `<mode> <oid> <stage>\t<path>`；同一路径聚合。`git ls-files --unmerged -z` 或 `repo.index()?.conflict_get(path)` 过滤当前仍未解决的路径。
3. **恢复**：
   - 执行时重新读取当前操作状态与 resolve-undo 集合，校验全部请求路径都仍存在于其中且当前 index 为 stage-0（`index.get_path(path, 0)` 存在、无 stage 1–3）。任一不满足 → 返回错误且不写任何东西（实现以“重新读取 + 校验”代替固定的 HEAD 快照，避免 UI 列表过期导致误恢复）。
   - 双方都有 stage 2 与 3 的路径：收进 `merge` 列表。
   - 只有 stage 2 或只有 stage 3 的路径：构造 `index-info` 记录（先 `0 <zero>\t<path>` 清掉 stage-0，再写回保存的 stage 行），收进 `ours` / `theirs` 列表。
   - 执行顺序：
     1. `git checkout --merge --no-recurse-submodules --ignore-skip-worktree-bits` 恢复双方路径（路径经 OM-02 辅助）。
     2. `git update-index -z --index-info`（stdin）写回单侧路径的 stage。
     3. `git checkout --ours -- <paths>` / `git checkout --theirs -- <paths>` 恢复单侧工作区（稀疏 checkout 时加同样的忽略位）。
   - 以上全部在后台线程执行；完成后 `refresh.gather()`，发出 `RepositoryChanged` / `StatusChanged`，按既有 `begin_operation` 流程提示成功/失败。
4. **并发保护**：与现有冲突写操作一样在后台一次性完成；若已有仓库级/操作级互斥，复用之；至少保证先校验后写入、失败不部分写入（先对全部路径校验）。

**Workspace / UI 接线**

- `workspace/events.rs` 提供 `refresh_resolved_conflicts`：在后台调用导出的 `rgitui_git::resolved_conflict_paths_at(worktree_path)`，结果回到 UI 线程后确认当前生效 worktree 未变再交给 Sidebar；失败按空列表处理。它覆盖主 checkout 与被检查的 linked worktree，且在每次仓库刷新（`GitProjectEvent::RepositoryChanged/StatusChanged/...`）与切换 inspected worktree 时触发，无需在 `RefreshData` 里增加字段。
- `Sidebar` 保存 `resolved_conflicts: Rc<HashSet<String>>`，新增 `update_resolved_conflicts(paths, cx)`；`FileRowContext` 持有该集合，为每行计算 `revert_conflict`；`RowMenuTarget::File` 增加 `revert_conflict: bool`，为 true 时菜单增加「还原冲突解决」。
- 新增 `SidebarEvent::RevertConflictResolution(String)` → `workspace/events.rs` 调用 `GitProject::revert_conflict_resolutions_at`。
- 菜单文案按 i18n 表登记（`sidebar.file_revert_conflict_resolution`、`git.revert_resolved.running/done/failed`）。操作结束后刷新得到空集合，菜单项消失。

**测试**

- 集成测试（`rgitui_git`）：
  - modify/modify 冲突：解决（accept ours）→ `resolved_conflicts_at` 列出 → `revert` 后 `git ls-files -u` 有 stage 1/2/3、工作区含 `<<<<<<<` 标记。
  - add/add 冲突：同样可撤销。
  - modify/delete：解决后撤销，index 恢复 unmerged、工作区恢复存在的一侧。
  - 操作结束后（continue 或 commit）返回空；外部再次 `git add` 改变状态后再撤销返回 stale。
  - 稀疏 checkout 下不恢复被跳过路径之外的意外文件。
- Sidebar 单元测试：菜单项只在 `revert_conflict == true` 时出现。

---

### 4.2 OM-05 重命名 / 移动保留 index 状态

**现状落点**

- `crates/rgitui_git/src/file_ops.rs::rename_worktree_file`：校验路径/名称/子模块/符号链接 → 目标存在时判断是否同文件（仅大小写改名，`case_only_rename`）→ `fs::rename` → 返回新相对路径；**明确不触碰 index**，测试 `rename_leaves_a_tracked_files_index_entry_alone` 固化了此行为。
- `workspace/undo.rs::UndoAction::RenameFileBack` 通过再次调用 `rename_worktree_file` 反向恢复。

**目标行为**

把 index 的旧路径条目迁到新路径，使 Git 直接显示重命名并保留已暂存内容；无法安全迁移时维持现状。

| 场景 | 处理 |
|---|---|
| 旧路径是 stage-0 普通条目、无冲突、无 skip-worktree / assume-unchanged / intent-to-add，新路径无 index 条目 | 迁移 `(mode, oid)` + 原 stat 相关字段（可直接复制 `IndexEntry` 改 path） |
| 旧路径是未跟踪文件（无 index 条目） | 不触碰 index（与现在一致） |
| 旧路径冲突（stage 1–3） | 不迁移 |
| 新路径在 index 已有条目 | 拒绝迁移（避免覆盖），保留磁盘改名后的现状；由 Git status 自然显示旧删新增 |
| 旧条目带 skip-worktree / assume-unchanged / intent-to-add | 不迁移，避免破坏稀疏检出或用户标记 |
| 仅大小写重命名（`core.ignoreCase`） | 与普通重命名同一路径：旧名 `a.txt` → 新名 `A.txt`，index 旧条目迁移后拼写变为 `A.txt` |

**实现**

在 `file_ops.rs` 内新增纯逻辑函数（可单测），由 `rename_worktree_file` 在 `fs::rename` 成功之后调用：

```rust
fn move_index_entry(
    repo: &Repository,
    old_rel: &Path,
    new_rel: &Path,
) -> Result<(), FileOpError>;
```

步骤：

1. `let mut index = repo.index()?;`
2. `if index.conflict_get(old_rel).is_ok() { return Ok(()); }`（有冲突条目则跳过）
3. `let Some(old) = index.get_path(old_rel, 0) else { return Ok(()); };`
4. 检查 `old.flags_extended` 的 skip-worktree / intent-to-add 位与假设不变位；命中则跳过。检查 `old.path` 有效。
5. `if index.get_path(new_rel, 0).is_some() { return Ok(()); }`（不覆盖已有条目）
6. 构造新 `git2::IndexEntry { path: new_rel 的字节, ..old.clone() }`，清 stage 位（应为 0）；`index.remove_path(old_rel)?; index.add(&entry)?; index.write()?;`。
   - 若 libgit2 版本/平台对 `Index::add(&IndexEntry)` 行为有差异（如重算 stat），改用 `git update-index -z --index-info`；实现时以测试断言“index blob = 原暂存 blob”为准。
7. 失败不阻断磁盘重命名？设计决策：**index 迁移失败不使整个重命名回滚**，保持磁盘成功、返回警告或记录日志？更安全的选择：若 index 写入失败，尝试把磁盘文件改回原名并报错，确保两者一致。实现：`rename_worktree_file` 在迁移失败时反向 `fs::rename` 并返回错误；测试覆盖。

**注意事项**

- 现有 `rename_worktree_file` 文档注释与测试 `rename_leaves_a_tracked_files_index_entry_alone` 需要更新为新契约；未跟踪文件测试保持。
- `case_only_rename` 在大小写不敏感文件系统上用临时中间名；迁移 index 在磁盘成功后进行，失败时用同样方式回滚。
- 重命名对话框/撤销不变；撤销调用同一函数反向迁移 index，天然对称。
- 若目录重命名（非单文件）不在该函数范围，本期不扩展。

**测试**

- `staged_modification_survives_rename`：暂存 `a.txt` 修改 → 改名为 `b.txt` → `index.get_path("b.txt",0).id == staged_blob`、`get_path("a.txt",0).is_none()`；工作区 `b.txt` 保持工作区内容。
- `unstaged_modification_rename_keeps_index_blob`：index 迁移后 blob 仍是 HEAD 版本。
- `untracked_rename_leaves_index_alone`（已有，保持）。
- `conflicted_file_rename_does_not_move_index`：构造冲突后改名（若对话框允许；否则直接调用函数）→ index 不变。
- `skip_worktree_entry_is_not_moved`。
- `case_only_rename_moves_index_path`：在支持大小写不敏感语义的平台上验证（Windows CI/本地；Linux 上至少验证普通迁移逻辑 + 纯函数 path 替换）。
- `undo_restores_index_entry`：改名 + `RenameFileBack` 反向后旧路径条目恢复。
- 更新 `rename_leaves_a_tracked_files_index_entry_alone` 或替换为新契约测试。

---

## 5. P2 详细设计

### 5.1 OM-09 批量 cherry-pick 与断点续作

**现状落点**

- 单提交：`local_ops.rs::cherry_pick_at(oid, worktree_path, cx)`，用 libgit2 `repo.cherrypick`；冲突时保留状态并提示。
- 继续：`run_continue_subcommand(worktree_path, "cherry-pick")` 用 git CLI `--continue`，已测试可完成 libgit2 开启的 cherry-pick（`run_continue_subcommand_finishes_a_resolved_cherry_pick`）。
- 中止：`abort_operation_at` 处理 cherry-pick。
- 图多选：`rgitui_graph` 已有 `CommitSelection`、`selected_commit_oids()`，目前只有 `SquashSelected` 菜单项利用多选；`GraphViewEvent::CherryPick(Oid)` 单提交。

**关键决策：用 Git 自带 sequencer 还是自建队列**

open-merge 逐条应用并在 `.git` 里保存剩余队列（`cherry_pick_plan.rs`），因为它支持逐提交选项（是否 `-x`、空提交策略）并需要用 libgit2 逐条执行。rgitui 批量拣选没有逐提交选项，直接用 `git cherry-pick --no-edit <oids...>` 即可让 Git 写入 `sequencer/todo`：冲突时停下来，`git cherry-pick --continue` 会继续剩余提交，`--abort` 会完整回滚。**因此不引入自建队列文件**，只借鉴其“中断后继续剩余提交、支持多选”的行为契约。需要关注两点：

- 与现有单提交路径（libgit2）在 hooks / 签名 / config 上的差异：批量走 CLI 会按用户 Git 配置运行 hooks 与签名，这是更标准的行为；在文档与测试中固定。若担心差异，可将批量拆成多次单提交调用 + 自建队列（同 open-merge），但复杂度高，不作为首选。
- 若后续需要在批量中支持 `-x` 或逐条选项，再评估自建 plan 文件。

**接口**

```rust
impl GitProject {
    /// 按“旧 → 新”顺序拣选多个提交；单个提交仍走 cherry_pick_at。
    pub fn cherry_pick_many_at(
        &mut self,
        oids: Vec<git2::Oid>,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>>;
}

/// 可单测的后台执行函数，返回是否因冲突暂停与剩余数量。
fn cherry_pick_many_in(
    worktree_path: &Path,
    oids: &[git2::Oid],
) -> Result<CherryPickManyOutcome>;

struct CherryPickManyOutcome {
    applied: usize,
    conflicted: bool,
    remaining: usize,
}
```

执行流程：

1. 校验 `oids` 非空；逐个 `repo.find_commit`；任一有 `parent_count() > 1` → 返回 `git.cherry_pick_batch.merge_unsupported` 错误（可在开始前一次性校验）。
2. `ensure_clean_worktree` 与现有单提交一致；记录旧 HEAD 供撤销/提示。
3. 后台执行：
   - 构造参数 `["cherry-pick", "--no-edit", oid1, oid2, ...]`；用 `git_command()`，设置 `GIT_EDITOR=true`、`GIT_SEQUENCE_EDITOR=true`（基础封装已默认，显式再设无害），不加 `--no-verify`；输出捕获 stdout/stderr。
   - 成功（exit 0）：`applied = len`，`conflicted = false`。
   - 失败且 `repo.index()?.has_conflicts()`：解析 `git_dir/sequencer/todo` 中非空非注释行数作为 `remaining`；返回 `conflicted = true`，`applied = len - remaining`（粗略即可用于文案）。不清理状态，交给 continue/abort。
   - 其他失败：返回错误（stderr 摘要）。
4. 回调：
   - 成功：`refresh.gather()`，`complete_op` 文案含已应用数量。
   - 冲突：`fail_op` 文案说明冲突与剩余提交数，提示解决后继续；不视为致命错误。
5. UI：
   - `rgitui_graph` 新增 `GraphMenuAction::CherryPickSelected`，在 `menu_items_for_selection` 中仅当 `selected_commits >= 2` 时保留；菜单文案 `graph.menu.cherry_pick_selected`。点击发出 `GraphViewEvent::CherryPickMany(Vec<Oid>)`，顺序为当前选区行序（新→旧），由 workspace 反转为旧→新后传给后端。
   - `workspace/events.rs` 处理事件：取操作前 HEAD（同单提交逻辑），调用 `cherry_pick_many_at`，沿用现有 undo 记录方式（`UndoAction::ResetTo(previous_head)`）。
   - 命令面板增加 `CommandId::CherryPickSelected`，可用性条件与菜单一致（多选 ≥2）。
   - 单选仍走 `GraphViewEvent::CherryPick(Oid)` / `cherry_pick_at`，行为与文案不变。
6. 继续/中止：复用现有 `run_continue_subcommand(worktree_path, "cherry-pick")` 与 `abort_operation_at`；需验证 Git sequencer 批量场景下二者有效。`abort_operation_at` 对 cherry-pick 若当前用 libgit2 `cleanup_state` 可能无法清理 sequencer/todo，实施时检查并改为优先 `git cherry-pick --abort`（或用 `git reset --hard` + 清理 sequencer 目录），测试覆盖。

**测试**

- `cherry_pick_many_applies_in_order`：临时仓库 `feature` 上 3 个线性提交，`main` 不同起点；执行后 `main` 上 3 个提交消息/顺序正确，文件内容正确。
- `cherry_pick_many_stops_on_conflict_and_continues`：中间提交冲突；断言停在冲突、剩余数正确；解决冲突并调用 continue 辅助后剩余提交自动应用；最终提交数与内容正确。
- `cherry_pick_many_abort_restores`：冲突后中止，HEAD 与工作区回到操作前，无残留状态文件。
- `cherry_pick_many_rejects_merge_commit`：选入合并提交时拒绝且 HEAD 不变。
- 现有 `run_continue_subcommand_finishes_a_resolved_cherry_pick`、`cherry_pick_creates_new_commit` 保持通过。

---

### 5.2 OM-10 Push 预检

**现状落点**

- 推送入口：`toolbar.rs` 按钮发出 `ToolbarEvent::Push`；`workspace/events.rs:4038` 调 `proj.push_default_at(false, &worktree_path, cx)`；强制推送由 `ConfirmAction::ForcePush` 调 `push_default_at(true, ...)`。
- 后端：`network.rs::push_default_at` / `push_at` / `push_to_at`；用 `push_target(&repo, Some(remote_name))` 解析目标分支与是否设置 upstream；账号/网络通过 `auth.rs::run_git_network_command_with_config`。
- 确认框：`confirm_dialog.rs` 的 `ConfirmAction` 是静态枚举 + 固定文案（部分带参数）。

**接口与状态**

新增 `crates/rgitui_git/src/project/push_preview.rs`（或 `network.rs` 内模块）：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushTargetState {
    Ready,
    Diverged,
    FetchRequired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushInspection {
    pub state: PushTargetState,
    pub local_tip: String,
    /// None：远端无该分支；Some("")：未知/未检查（不用于最终状态）
    pub remote_tip: Option<String>,
    /// 本地领先（待推送）提交数
    pub ahead: u32,
    /// 远端领先（未获取到本地）提交数
    pub behind: u32,
    /// 远端 tip 是否在本地对象库中存在（可精确比较）
    pub remote_checked: bool,
}

impl GitProject {
    pub fn inspect_push_at(
        &mut self,
        remote: Option<String>,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<PushInspection>>;
}
```

后台计算步骤：

1. 打开仓库；解析当前分支与推送目标。复用现有 `push_target(&repo, remote.as_deref())` 逻辑得到 `(remote_name, branch_name, set_upstream)`；分离 HEAD 或解析失败返回错误（调用方回退直接推送）。
2. 取推送 URL：`repo.find_remote(remote_name)?.pushurl()`，缺失时用 `url()`；URL 为空或 `pushurl` 多个且与 fetch URL 不一致 → 返回“不支持预检”错误（回退直接推送）。
3. 本地 tip：`repo.head()?.peel_to_commit()?.id()`（若分支与 HEAD 不一致则以目标分支 tip 为准，与 `push_target` 一致）。
4. 用现有 `run_git_network_command_with_config(worktree_path, &["ls-remote", "--exit-code", "--refs", "--", &url, &format!("refs/heads/{branch}")], None, &[], cancel, false)`；**不传代理配置**（遵守 `AGENTS.md` §11：写操作及预检直连）。
   - 退出码 2：远端无该分支 → `Ready`，`remote_tip=None`，`ahead` 用 `repo.graph_ahead_behind(local, remote)` 无法算时用 `git rev-list --count`（或保持 0，仅用于文案）。
   - 退出码 0：取输出中匹配目标 ref 的 OID；解析失败视为预检失败。
   - 其他：返回错误（调用方回退直接推送）。
5. 比较：
   - `remote_oid == local_tip` → `Ready`，`ahead=0, behind=0`。
   - `repo.find_commit(remote_oid)` 失败（本地没有远端 tip）→ `FetchRequired`，`remote_checked=false`，`ahead` 用 `git rev-list --count remote_oid..local_tip` 可能失败则记 0。
   - 否则 `let (ahead, behind) = repo.graph_ahead_behind(local_tip, remote_oid)?;`
     - `behind > 0 && ahead == 0` → `FetchRequired`（本地落后，推送会被拒或丢提交）。
     - `behind > 0 && ahead > 0` → `Diverged`。
     - 其余（`ahead >= 0, behind == 0`）→ `Ready`（含 ahead==0 表示已是最新，无需推送）。
6. 返回结果；预检过程不写 refs、不写 FETCH_HEAD、不改变配置。

**UI 流程**

`ToolbarEvent::Push` / 命令面板 Push 改为：

1. 先调用 `inspect_push_at(None, worktree_path, cx)`（异步显示操作进行中状态？不要阻塞按钮；可复用网络操作提示）。
2. 若返回 `Err`：记录 debug 日志，直接走原 `push_default_at(false, ...)`（不新增失败路径）。
3. `Ready`：直接走原 `push_default_at(false, ...)`（不增加点击）。
4. `Diverged`：显示确认框（新增 `ConfirmAction::PushDiverged { remote: String, branch: String, ahead: u32, behind: u32 }`），标题/正文说明本地领先 N、远端领先 M；确认 → `push_default_at(true, ...)`（现有 `--force-with-lease`）；取消 → 不推送。
5. `FetchRequired`：显示确认框（新增 `ConfirmAction::PushNeedsFetch { remote: String, behind: u32 }`）；确认 → 调现有 fetch 流程；取消 → 不操作。用户获取后可再次点击推送，重新走预检。

`ConfirmAction` 新增变体需要同步：

- `confirm_dialog.rs` 的 `text`、`confirm_label`、图标/严重级别匹配；
- `workspace/events.rs` 的 `Confirmed` 分发；
- 测试中的 match 分支与新增文案断言。

强制推送命令（ForcePush）仍走原确认框，不再额外预检（已有一次确认）；或可选先预检，但本期保持不变。

**测试**

- 集成测试（本地 bare 远端，无网络）：
  - 无远端分支：`inspect` 返回 `Ready`，`remote_tip=None`。
  - 本地领先、远端未动：`Ready`，`ahead>0, behind=0`。
  - 远端新增提交且本地已 fetch：本地仅落后 → `FetchRequired`；本地同时新增 → `Diverged`（ahead/behind 数正确）。
  - 远端新增提交但本地未 fetch：`remote_tip` 本地不存在 → `FetchRequired`，`remote_checked=false`。
  - 远端与本地相同：`Ready`。
- 纯逻辑测试：把状态判定抽成 `classify_push_state(local, remote_exists_locally, ahead, behind)` 纯函数测试边界。
- 手工：点击推送仍是一步（正常情况无弹窗）；分叉时出现确认框；确认后推送成功。

---

### 5.3 OM-11 History for Selection（`git log -L`）

**现状落点**

- `rgitui_git/src/project/file_history.rs::compute_file_history_at` 已用 `git log --follow --format=...` 做文件历史，最大 100 条。
- `rgitui_diff`：`text_select.rs` 有 `TextSelection` 与行选择（`selected_lines`），`DiffViewer` 有当前 `DiffSource`（文件路径、staged 标志、来源版本）。
- 底部面板：`BottomPanelMode` 枚举（`Diff / FileHistory / Blame / Worktrees / ...`），`file_history_view.rs` 为列表面板范例。
- 无 `git log -L`。

**后端接口**

新增 `crates/rgitui_git/src/project/block_history.rs`：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRevision {
    pub oid: String,
    pub short_id: String,
    pub author: String,
    pub date: String,
    pub summary: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockHistory {
    pub path: String,
    /// 映射到 HEAD 的行范围（0-based，闭区间或 [start, end) 由实现统一，文档以 1-based 展示）
    pub head_range: Option<(u32, u32)>,
    pub revisions: Vec<BlockRevision>,
    pub truncated: bool,
}

pub fn compute_block_history(
    worktree_path: &Path,
    rel_path: &Path,
    working_range: (u32, u32), // 1-based，闭区间
    limit: usize,
    cancel: &OperationCancel,
) -> Result<BlockHistory>;
```

**行号映射（working → HEAD）**

因为 `git log -L<start>,<end>:<path> HEAD` 的行号以 `HEAD` 中的文件为起点，而选区通常来自工作区 diff，需要映射：

1. 用只读 CLI：`git -c diff.relative=false diff --no-color --no-ext-diff --unified=0 HEAD -- <path>`（路径经 OM-02 辅助，避免通配符）。
2. 解析 hunk 头 `@@ -old_start,old_len +new_start,new_len @@`：
   - 若选中工作区行 `l` 落在某个 hunk 的 new 侧范围：`new_len > 0` 时映射到 `old_start + (l - new_start)`（`old_len == 0` 的纯新增块无映射）；
   - 否则按此前 hunk 的累计 delta 平移：`l - Σ(new_len - old_len)`。
3. 对选区 `[start, end]`：收集映射成功的 HEAD 行，取最小到最大为 `head_range`；全部无法映射（纯新增选区）返回空历史并标记 `local_only`。
4. 无本地修改时直接使用原范围。

也可以复用 `rgitui_git` 已有 diff 逻辑，但 `rgitui_git` 不依赖 `rgitui_diff`；用 CLI 解析最简单且无新依赖。

**执行 `git log -L`**

- 参数（只读入口，`GIT_OPTIONAL_LOCKS=0`，`-c i18n.logOutputEncoding=UTF-8`）：
  `log --no-color --no-ext-diff --no-textconv --format=%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s -L<start>,<end>:<rel> HEAD`
  - `-L` 与 `--follow` 兼容性需实测；若 Git 拒绝组合，则不强行 `--follow`，在文档与提示中注明不跟随重命名（或后续用 `--follow` 与区间映射结合，单独评估）。
- 解析：
  - 以 `\x1e` 切分记录；首段头字段以 `\x1f` 分割得到 oid/short/author/email/timestamp/summary。
  - 每条记录后紧跟该修订的 diff 段：提取 hunk 中 `' '` 上下文与 `'-'` 行拼成 `before`，`' '` 与 `'+'` 拼成 `after`（去掉行首 diff 标记与 `\r`）；新文件（`--- /dev/null`）before 为空；文件删除 after 为空。若 diff 段有多个 hunk，按出现顺序拼接。
  - 无法解析的记录跳过而不报错。
- 有界：`limit = 100`（可参数化），输出读取上限（stderr/stdout 合计或 stdout 2 MB，建议）；达到上限或达到 `limit` 时停止读取并标记 `truncated = true`（`-L` 是流式输出，使用现有 `CancellableProcess` / 子进程读取循环以支持取消与截断）。
- 取消：复用 `project/cancel.rs` 的取消机制；后台任务取消时杀掉子进程，返回 cancelled，UI 丢弃。

**UI**

- 触发：`DiffViewer` 在文件 diff（工作区来源）存在非空文本/行选区时，提供命令 `DiffHistoryForSelection`：
  - `DiffViewer` 已有选区信息（`text_selection` / `selected_lines`）；实现时从选区首尾行映射到源文件行号（unified/split 取新侧行号；无行号时按可见行起始行）。
  - 发出新事件 `DiffViewerEvent::ShowSelectionHistory { path: String, range: (u32, u32) }`。
  - 入口：diff 右键菜单项 + 命令面板命令（键位暂不绑定或按用户偏好后续加）。
- `workspace/events.rs` 收到事件：
  - 校验当前 diff 来源是工作区文件且路径可用；调用 `compute_block_history`（后台执行，带取消/结果代际校验，过期结果丢弃）。
  - 打开底部面板新的模式 `BottomPanelMode::SelectionHistory`（或复用 `FileHistory` 面板结构新建 `SelectionHistoryView`）：
    - 标题：`selection_history.title`（可带文件名与行范围）。
    - 空/局部结果：显示 `selection_history.local_only`、`selection_history.empty`。
    - 列表：每行提交短 hash、作者、日期、摘要（沿用 `FileHistoryView` 行样式与主题 token）。
    - 选中行下方或右侧显示 `before` / `after` 两个只读等宽文本块（`Label`/等宽字体、主题 token；长行截断或水平滚动，按现有组件能力）。
    - 操作：`selection_history.open_commit` 将图/详情选中该提交（发 `GraphViewEvent::CommitSelected` 或复用现有 file history 的 `CommitSelected` 路径）。
- 若新建底部面板模式：需在 `workspace/mod.rs` 枚举、`layout.rs` 的 tab/panel 切换与焦点判断中接入，与 `FileHistory` 对称。

**测试**

- 后端解析纯函数单测：多提交输出样本（含新增文件、删除文件、上下文行、非 UTF-8 字节按 lossy 解码）、截断、空输出。
- 行号映射单测：纯新增行、修改行、删除行前后偏移、多 hunk、无修改。
- 集成测试：临时仓库 3 次提交修改同一区域 + 未提交修改；查询范围返回 3 条修订且 before/after 与预期一致；只选新增行返回 local_only；限制 `limit=2` 时 truncated。
- 手工：在真实 diff 中选中行打开历史、切换提交、关闭面板、切换文件后结果不串。

---

### 5.4 OM-12 按文件部分储藏

**现状落点**

- `local_ops.rs::stash_save_in(worktree_path, message, include_untracked)` 用 libgit2 `repo.stash_save`；`stash_save_at` 是异步包装（操作类型 `StashSave`，提示 key 复用 `git.stash_save.*`）。
- `stash_save_dialog.rs` 仅 message + include_untracked 两个输入。
- Sidebar 文件行右键菜单 `RowMenuTarget::File` 当前只有重命名、删除（见 `sidebar.rs:2600`）；`RowMenuTarget::File` 字段有 `path / staged / conflicted / can_rename / can_delete`；构造处在 `sidebar.rs:4889` 有 `kind` 可用。

**为什么用 git CLI**

libgit2 的 stash API 不支持 pathspec；`git stash push [--include-untracked] [-m msg] -- <paths>` 原生支持单路径及 untracked 路径，并走 Git 自身的过滤/稀疏逻辑。与 OM-01 的基础封装配合即可。

**接口**

```rust
// local_ops.rs
fn stash_save_paths_in(
    worktree_path: &Path,
    paths: &[String],
    message: Option<&str>,
    include_untracked: bool,
) -> Result<()>;

impl GitProject {
    pub fn stash_save_paths_at(
        &mut self,
        paths: Vec<String>,
        message: Option<String>,
        include_untracked: bool,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>>;
}
```

执行流程：

1. 校验 `paths` 非空、路径在仓库内（相对路径）；转为 repo 相对路径。
2. 后台构造 `git stash push`：
   - `["stash", "push"]`；`message` 为 Some 时 `-m <msg>`；`include_untracked` 时 `-u`；
   - 路径用 OM-02 的 `run_git_paths`（`--literal-pathspecs` + `--pathspec-from-file=- --pathspec-file-nul`）传入；失败时回退 `-- <paths>` 分批。
   - 不附加 `--keep-index`（已暂存的该路径改动也要进 stash，符合“储藏此文件的更改”）。
3. 检测输出/状态：若 stdout/stderr 含 `No local changes to save` 或退出后 stash 列表未增长 → 返回 `git.stash_file.nothing` 类错误（UI 以提示展示，不视为崩溃）。
4. 成功：`refresh.gather()`，沿用 `stash_save_at` 的 `begin_operation` / `complete_op` / `GitProjectEvent` 流程与提示 key（`git.stash_save.done` 等）；失败走统一错误上报。
5. 稀疏 checkout：`git stash push -- <path>` 只处理 tracked 路径；被 skip-worktree 的路径不在工作区，不包含在 paths 中则不受影响。测试固定该行为。

**UI**

- `RowMenuTarget::File` 增加 `untracked: bool`（或 `kind: FileChangeKind` 的拷贝）与菜单项：
  - 条件：`!conflicted`；已暂存/未暂存都可（staged 行也提供，用户可能想一并储藏该文件的暂存改动）。
  - 图标：`IconName::Archive` 或现有 stash 图标（按图标表选择，不新增资源）；文案 `sidebar.file_stash`。
  - 发出 `SidebarEvent::StashFile { path: String, untracked: bool }`。
- `workspace/events.rs` 分发：取当前生效 worktree 路径，调用 `proj.stash_save_paths_at(vec![path], None, untracked, &worktree_path, cx)`；提示由后端操作完成/失败回调统一显示。
- `sidebar.rs` 菜单测试 `a_file_menu_offers_only_the_operations_the_file_supports` 需更新期望（新增项）；新增测试：冲突文件不显示、已删除文件可显示（stash 删除）、未跟踪文件带 `untracked` 标记。

**测试**

- 集成测试（`local_ops.rs` 或新模块测试）：
  - 两文件修改，仅 stash 其一：目标文件恢复 HEAD、另一文件保留；stash entry 数量 +1；pop 后目标恢复修改。
  - 未跟踪文件：`include_untracked=true` stash 后工作区文件消失，pop/apply 恢复。
  - 删除文件：stash 只包含该删除，恢复后文件回到删除前（视 git 行为，测试确认）。
  - 已暂存修改文件：stash 内含该改动，另一已暂存文件仍在 index。
  - 冲突文件：菜单不提供；后端若被直接调用路径包含冲突文件，按 Git 错误返回。
  - 稀疏 checkout：skip-worktree 文件不被意外恢复/写入工作区。
  - 无可储藏变化时返回 nothing 错误。
- 手工（Windows）：右键文件 → 储藏 → stash 面板出现条目 → pop 恢复。

---

## 6. P3 暂缓项设计草案

仅记录方向，实施前需单独评审与细化：

- **OM-06 preserve**：参考 open-merge 的 `preserve.rs` 行为：在 checkout/merge/rebase/pull 前用 `git stash create`（或等价 commit 对象）保存 tracked 修改（含 index 提交），在 `.git` 写 marker；恢复时用 `git stash apply --index` 保留 staged/unstaged 分区，冲突或失败时把 stash 放回列表/target 供用户处理；支持异常退出后的启动恢复。需解决删除文件夹恢复、submodule/稀疏场景、与现有 `autostash.rs` 合并。
- **OM-13 Shelf**：在应用数据目录按仓库 hash 存 `<shelf>/<id>/{shelved.patch, shelf.json}`；创建时对勾选路径/文件生成 `git diff --binary`（暂存与未暂存分别保存并提供顺序应用策略），随后恢复工作区/暂存；unshelve 单文件用 patch 子集；支持导入外部 patch。与 stash 区别在于不污染 stash reflog、可跨分支按 patch 应用。
- **OM-14 Changelists + 勾选提交**：持久化保存在 `config_dir()/vcs/<repo-key>/` 而非仓库内；侧边栏按活动列表分组；提交时复制 `.git/index` 到临时 `GIT_INDEX_FILE`（保留 mtime 以通过 Git stat 缓存），只放入勾选文件/部分 hunk，提交后把真实 index 对应路径 `reset HEAD` 对齐，使未选中的暂存内容保持原样。
- **OM-15 三版本对比 / Staged Editor**：先做只读三版本对比（HEAD / index / working 三列，复用 diff 行数据结构，无新编辑器）；编辑 index blob 需要 GPUI 可写代码编辑器与 `mode:oid` 乐观锁、临时 index 原子发布，成本高，需配套设计。
- **OM-16 Local History**：在 `cache_dir()`/`config_dir()` 存压缩快照；触发点为工作区文件变化事件（去抖）+ 破坏性操作前；保留策略（每文件最近 N 个、总容量上限）；UI 可复用 `FileHistoryView` 样式与 diff 视图；需评估磁盘占用与隐私（快照不进入仓库目录）。
- **OM-19 Smart Checkout/Merge**：在 OM-06 基础上，对 checkout 阻塞路径与 merge 脏工作区显示受影响文件对话框，提供「储藏并重试」与取消；冲突恢复失败时回滚到操作前并保留 stash。
- **OM-20 分支同步弹窗**：工具栏 ahead/behind 数字旁增加可点击弹窗，列出 outgoing（本地领先）与 incoming（远端领先）提交，支持从列表触发 pull/push 与查看提交详情。

---

## 7. i18n 与 UI 规范

- 所有新文案登记顺序：`crates/rgitui_i18n/src/en.rs` → `assets/locales/zh-CN.json`；中文复数采用 `other_only`（只写 `.other`），占位符与英文一致。
- 菜单/对话框/提示全部复用现有 `Menu`/`ConfirmDialog`/`Toast`/`Label` 组件与主题 token（`Color::*`、`ButtonStyle::*`），不引入字面量颜色/字号。
- 新增确认框变体（OM-10）需要补 `confirm_dialog.rs` 的图标、严重级别、按钮文案与测试；不得在 UI 层拼英文句子。
- 同步更新 `docs/KEYBINDINGS.md` 仅当新增键位（本期 OM-09/10/11/12 默认不绑定新键位，故保持文档不变；若实现时增加键位则必须由现有生成流程更新）。

## 8. 测试与验证策略

- 每项先写失败测试（纯函数 / 临时仓库集成测试），再写实现；GPUI UI 部分用现有 view test 基建或手工冒烟。
- 每个提交前运行：

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p rgitui_i18n
```

- Windows 手工冒烟清单（按改动项）：
  - OM-01/02：带空格/中文/通配符路径的 add/reset/checkout/stash；长路径批量操作；从外部终端设置 `GIT_DIR` 后打开仓库仍正确。
  - OM-04：merge 冲突 → 接受一侧 → 还原冲突 → 重新解决。
  - OM-05：重命名已暂存文件、仅大小写重命名、撤销。
  - OM-09：多选 3 个提交拣选、冲突继续、中止。
  - OM-10：分叉推送确认、落后提示、正常推送无弹窗。
  - OM-11：diff 选行查询历史、切换提交、关闭面板。
  - OM-12：右键文件储藏、stash 面板 pop。
- 性能：`git log -L` 输出上限与取消；push 预检失败即回退且不阻塞主线程；不在每帧刷新中调用 CLI（OM-04 只在操作进行中刷新时查询）。

## 9. 实施风险与应对

| 风险 | 应对 |
|---|---|
| 改 `git_command()` 基础环境导致既有操作行为变化（hooks、签名、网络认证） | 只清继承 `GIT_*` 与加非交互默认，不碰签名/代理；显式 `.env` 保留；全量测试 + Windows 冒烟 |
| 只读入口加 `-c` 影响已有解析（如 log 输出、path 引号） | 逐调用点迁移，保留 `--format`；测试确认输出未变；`core.quotepath=off` 只用于解析路径的只读命令 |
| `--pathspec-from-file` 旧 Git 不支持 | 检测错误后回退 `-- <paths>` 分批；测试用 mock/实际命令验证失败分支 |
| Windows `raw_arg` 引号规则错误导致参数变形 | 引号函数纯函数化，覆盖反斜杠/引号/尾部斜杠用例；仅对命中字符集的参数加引号；Windows 手工冒烟 |
| 批量 cherry-pick 走 CLI 与单提交 libgit2 行为不一致（hooks/签名） | 固定契约：批量走 Git 标准 sequencer；测试覆盖继续/中止；提交说明记录差异 |
| 批量 cherry-pick 冲突后 `abort_operation_at` 未清理 sequencer | 实施时检查并改为 `git cherry-pick --abort` 优先；测试断言状态文件清理干净 |
| push 预检增加网络往返导致推送变慢或卡住 | 预检失败即回退原推送；复用取消与认证流程；本地分支解析失败直接回退；后续可加超时/设置 |
| `git ls-remote` 与代理规则冲突 | 明确预检不接代理，复用普通凭据；不调用 proxy 配置函数；补测试断言未传代理参数 |
| `git log -L` 输出大、历史慢 | 修订数与输出字节双上限；显式触发；可取消；切视图丢弃过期结果 |
| resolve-undo 在非操作状态残留 | 严格校验 repo state + HEAD + index 状态；不满足隐藏/拒绝 |
| 重命名 index 迁移在冲突/稀疏/意图添加条目上破坏状态 | 明确排除条件；失败回滚磁盘改名；测试覆盖 |
| 按文件 stash 改变其他文件暂存状态 | 用 path-limited stash；测试断言其他路径 index/工作区不变；稀疏测试 |
| 新增路径/命令破坏已有右键菜单测试 | 更新并新增菜单条件测试；冲突文件不显示 |
