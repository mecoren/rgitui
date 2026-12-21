# open-merge 参考项整合 · 需求文档

## 1. 背景

参考项目：[chenyuntaot/open-merge](https://github.com/chenyuntaot/open-merge)（Apache-2.0）。它是 [Openidea](https://github.com/l0ng-ai/openidea) 的改名分支，2026-12-17 起定位为 Git 客户端，调研时版本 v0.1.64。

调研方式：只读其 README、`DESIGN.md`、`PRODUCT.md`、`AGENTS.md`、GitHub API 文件树，以及 `crates/ide-vcs`、`src/features/vcs` 下的关键源码；未运行、未构建其程序。所有结论只用于提炼行为契约与实现思路。

许可边界：rgitui 为 MIT，open-merge 为 Apache-2.0。**不复制其源码、注释、错误文案或测试夹具**；涉及的行为按 rgitui 的 crate 分层、命名、错误处理和 i18n 方案独立重写。实施提交正文注明参考来源，例如 `ref open-merge: crates/ide-vcs/src/cli.rs`。

open-merge 是 Tauri 2 + React/CSS Modules + CodeMirror + Rust（`ide-*` crates，VCS 核心 `crates/ide-vcs`，gix 与 `git` CLI 混用），rgitui 是 GPUI 原生 + git2 + `git` CLI。技术栈与 UI 方向不同，因此只吸收工程实践和产品行为，不搬前端或编辑器体系。

## 2. 目标

1. 把 open-merge 中值得参考的点**逐项编号罗列**，说明依据、rgitui 现状与处置结论（做 / 暂缓 / 并入既有计划 / 已具备 / 不做）。
2. 对纳入本期的项给出可验收的需求与独立设计方案。
3. 先完成 P1「Git 底层与正确性」四项，再按确认顺序推进 P2「工作流增强」四项；P3 只留设计草案，需另行确认。

## 3. 范围

### 做

- P1：OM-01 Git CLI 调用加固；OM-02 路径传参与 Windows 兼容；OM-04 冲突撤销已解决；OM-05 重命名/移动保留 index 状态。
- P2：OM-09 批量 cherry-pick 与断点续作；OM-10 Push 预检；OM-11 History for Selection（`git log -L`）；OM-12 按文件部分储藏。
- 上述项的中英文文案、单元/集成测试。
- P3 项只写设计草案，不进入本轮代码实现。

### 不做

- 不引入 Tauri、React、CodeMirror、gix 等 open-merge 技术栈或依赖。
- 不照搬 IntelliJ 键位体系、Islands 视觉语言或插件/多语言 IDE 架构。
- 不重复实现 `prd/gitcomet-integration/integration-plan.md` 已列项：文本编码探测（OM-07）、Git LFS（OM-08）、冲突解决器三栏增强（OM-17 大部分已具备）。
- 不改变现有代理安全边界（`AGENTS.md` 第 11 节）：推送类操作直连、代理仅用于显式开启的 clone/fetch/pull。

## 4. rgitui 现状基线（已核实）

| 方面 | 现状 | 依据 |
|---|---|---|
| CLI 封装 | `git_command()` 只做 Windows 无窗口与英文消息环境；未清理继承的 `GIT_*` 环境，未区分只读/写命令 | `crates/rgitui_git/src/project/mod.rs::git_command` |
| 路径传参 | 多为 `git xxx -- <path>` 直接拼参数；无 pathspec-from-file、无命令行长分批、无 Windows MSYS 通配符引号处理 | `local_ops.rs::run_git` 等 |
| 写操作 | libgit2 为主；sequencer 继续/中止、worktree、sparse、网络走 `git` CLI | `local_ops.rs`、`network.rs`、`sparse.rs` |
| watcher | 已有 Git 状态指纹与自有写入刷新机制 | `project/watcher.rs` |
| autostash | 已有 `autostash.rs` 处理 Git 自带 `MERGE_AUTOSTASH` / rebase autostash 的收尾；pull 阻断本地修改有专门识别 | `autostash.rs`、`network.rs` |
| 冲突解决 | 三栏冲突视图、逐冲突选择、未解决计数、剩余冲突填充、快照校验、进行中 banner 与 continue/abort 均已存在 | `rgitui_diff`、`workspace/layout.rs`、`local_ops.rs::resolve_conflict_at` |
| 冲突撤销 | 无 `resolve-undo` 撤销已解决冲突 | 全仓无 `resolve-undo` / `ls-files --unresolve` 处理 |
| 重命名 | 文件重命名（含仅大小写）只移动磁盘文件，显式保持 index 不动 | `file_ops.rs::rename_worktree_file` 及其测试 |
| 提交图多选 | 已有多选与 `selected_commit_oids()`，目前用于 squash | `rgitui_graph/src/lib.rs`、`commands.rs::squash_selected_commits` |
| cherry-pick | 仅按单个 OID 触发，libgit2 实现；继续/中止走 git CLI | `events.rs:2640`、`local_ops.rs::cherry_pick_at` |
| 推送 | 工具栏按钮直接推送，仅强制推送有确认框；无远端 tip 预检 | `toolbar.rs`、`events.rs:4038`、`confirm_dialog.rs` |
| 储藏 | 对话框只有 message 与 include_untracked，整仓储藏；无按路径储藏 | `stash_save_dialog.rs`、`local_ops.rs::stash_save_in` |
| diff 选择 | 已有文本选择、行选择及复制/应用操作 | `rgitui_diff/src/text_select.rs` |
| 文件历史/追溯 | 已有 `git log --follow` 文件历史与 blame 视图 | `file_history.rs`、`blame_view.rs` |
| 行范围历史 | 无 `git log -L` 能力 | 全仓无 `-L` 调用 |
| 编码 / LFS | 无专门处理 | 已列在 `prd/gitcomet-integration` |

## 5. 参考项总表（一一罗列）

处置：**做 P1** = 本轮首先实现；**做 P2** = 随后实现；**暂缓 P3** = 只留设计，需确认；**并入** = 已有其他 PRD 覆盖；**已具备** = rgitui 已有等价能力；**观察** = 暂不实施；**不做** = 不适合本项目。

### 5.1 参考项总表

| 编号 | 参考点 | open-merge 依据 | rgitui 现状 | 处置 | 复杂度 |
|---|---|---|---|---|---|
| OM-01 | Git CLI 调用基础加固：清理继承的 `GIT_*`、非交互默认值、只读命令禁 hooks/fsmonitor/external diff、日志输出 UTF-8、根相对路径 | `crates/ide-vcs/src/cli.rs`（`command`、`restrict`、`UTF8_LOG_OUTPUT`、`NO_RELATIVE_DIFF`） | `git_command()` 仅英文消息与无窗口；调用点各自设置环境变量 | **做 P1** | 低 |
| OM-02 | 大量路径传参：`--literal-pathspecs` + `--pathspec-from-file=- --pathspec-file-nul`、命令行长分批、Windows MSYS/Cygwin 通配符引号 | `cli.rs`（`run_paths_env`、`batch_paths`、`quoted_against_globbing`） | 直接 `-- path`；无分批/引号处理 | **做 P1** | 低 |
| OM-03 | 自身写 index 的识别，避免 watcher 自激 | `index_writes.rs`、`cli.rs::IndexRefresh` | CLI 读路径少（diff/status 主要走 libgit2），watcher 已有指纹 | **观察** | 低 |
| OM-04 | 冲突“撤销已解决”：`git ls-files --resolve-undo` + 恢复冲突 stage；支持 modify/delete | `conflict_resolution.rs`（`accept_side`、`saved_resolutions`、`revert_resolved`） | 有冲突解决与快照，但无撤销已解决 | **做 P1** | 中 |
| OM-05 | 重命名/移动保留 index 条目（含 `core.ignoreCase` 仅大小写重命名） | `case_rename.rs`、`write.rs::move_index_entries` | 磁盘改名已有（含 case-only），index 显式不动 | **做 P1** | 中 |
| OM-06 | 操作前后保存本地修改，保留 staged/unstaged 分区，`.git` 标记支持中断/崩溃恢复 | `preserve.rs` | 已有 `autostash.rs` 收尾；pull 阻断识别已有；未自管暂存分区 | **暂缓 P3** | 高 |
| OM-07 | 文本编码/BOM 保留（GBK/UTF-16 等） | `text_encoding.rs` | 无；`prd/gitcomet-integration` 已列编码探测 | **并入** | 中 |
| OM-08 | Git LFS pointer 识别、预览解析与拉取 | `lfs.rs` | 无；`prd/gitcomet-integration` B11 已列 | **并入** | 中 |
| OM-09 | 批量 cherry-pick 与冲突中断后的续作 | `cherry_pick_plan.rs` + 多选 UI | 仅单 OID；图支持多选；continue 已走 git CLI | **做 P2** | 中 |
| OM-10 | Push 预检：`ls-remote` 比对远端 tip、区分 Ready/Diverged/FetchRequired、待推送计数 | `push_preview.rs`（`inspect_push`、`outgoing_commits`） | 工具栏直推；仅 force 确认；已有 ahead 数字 | **做 P2** | 中 |
| OM-11 | History for Selection：选中行的 `git log -L` 历史，显示每修订前后块 | `block_history.rs`、`SelectionHistory.tsx` | 有文本选择、blame、文件历史；无行范围历史 | **做 P2** | 中 |
| OM-12 | 按文件/所选路径储藏（部分储藏） | `shelf.rs`（按路径 shelf 部分）+ Smart Checkout 用法 | stash 仅整仓 + include_untracked | **做 P2** | 中 |
| OM-13 | 完整 Shelf：独立 patch 存储、单文件 unshelve、patch 导入、逐文件 diff | `shelf.rs`、`StashesPanel` 对应实现 | 无 | **暂缓 P3** | 高 |
| OM-14 | 变更列表（Changelists）+ 临时 index 勾选部分提交 | `changelists.rs`、`write.rs::commit_selected` | 仅 staged/unstaged；提交整个 index | **暂缓 P3** | 高 |
| OM-15 | Staged Editor / HEAD–index–working 三版本对比 | `staged_text.rs`、`StagedEditor.tsx` | diff 只读；无 index blob 编辑 | **暂缓 P3** | 高 |
| OM-16 | Local History：独立于 Git 的本地文件快照、标记、回滚 | `LocalHistory.tsx`、`ide-workspace::history` | 无本地快照，只有 Git 撤销栈 | **暂缓 P3** | 高 |
| OM-17 | 冲突/合并编辑器增强（三栏、逐冲突、自动应用非冲突、剩余计数） | `MergeEditor.tsx`、`mergeModel.ts` | 三栏、逐冲突选择、未解决/剩余填充、进行中 banner 均已具备 | **已具备** | — |
| OM-18 | Merge/Rebase 进行中状态 widget（continue/abort/冲突数） | `MergeRebaseWidget.tsx` | `workspace/layout.rs` 已有 InProgress banner + Continue/Abort | **已具备** | — |
| OM-19 | Smart Checkout / Merge 对话框：阻塞文件列表 + 一键储藏重试 | `LocalChangesReviewDialog.tsx`、`write.rs::checkout_with`/`merge_attempt` | pull 阻断已有识别与 autostash 选项；merge 要求工作区干净；checkout 错误列出路径 | **暂缓 P3** | 高 |
| OM-20 | BranchSync 可点击 ahead/behind 打开 incoming/outgoing 提交列表 | `BranchSync.tsx`、`SyncCommitsPopup.tsx` | 工具栏已显示 ahead/behind 数字，点击直接 fetch/pull/push | **暂缓 P3** | 中 |
| OM-21 | 提交信息辅助（补全、trailer、格式化、Vim 模式） | `CommitMessageCompletion.tsx`、`commit_message.rs` | 已有长度提示、共作者、粘贴拆分、AI 生成 | **观察** | 中 |
| OM-22 | 多仓库/混合项目、目录对比、插件体系 | `mixedProject*`、`DirectoryCompare`、`plugins/` | rgitui 为多标签/工作区形态，非 IDE | **不做** | — |
| OM-23 | 设计/评审流程：设计 token、i18n 完整性测试、PR 证据表、性能预算 | `DESIGN.md`、`PRODUCT.md`、`AGENTS.md`、`textCatalog.test`、`perf/budgets.json` | token、i18n 测试、`rgitui_perf` 已有；PR 视觉证据表未成文 | **观察（流程）** | — |
| OM-24 | 回归场景清单：partial clone、volume loss、log lock、case rename、many repositories、patch user config 等 | `crates/ide-vcs/tests/integration/*` | 现有测试较广；按相关项补对应用例 | **随项补测试** | — |

### 5.2 处置说明

- **OM-03 观察**：open-merge 的主要动机是 `git diff` 读工作区时 `diff.autoRefreshIndex` 会写回 index；rgitui 的 diff/status 主要走 libgit2，目前无该调用路径。OM-01 的只读配置已带 `-c diff.autoRefreshIndex=false`，若后续新增 CLI diff 再补写回识别。
- **OM-06 暂缓**：需要自管 stash 创建、恢复与失败回滚，改动面大；先由 OM-12 解决部分储藏，再单独评估是否替换现有 autostash 收尾。
- **OM-07 / OM-08 并入**：`prd/gitcomet-integration/integration-plan.md` 已有同源依赖与 LFS 条目，不重复立项。
- **OM-17 / OM-18 已具备**：不改造现有冲突视图与进行中 banner；OM-04 只补“撤销已解决”缺口。
- **OM-19 暂缓**：merge 目前要求工作区完全干净；改为可带本地修改合并需要先有 OM-06 的可靠暂存恢复，否则风险过高。
- **OM-20 暂缓**：工具栏已有 ahead/behind 数字；独立提交列表弹窗属体验增强，不是当前痛点。
- **OM-22 不做**：IDE 的多仓库模型、目录对比和插件体系与 rgitui 定位不符，不纳入。

## 6. 功能需求（P1）

### OM-01 Git CLI 调用基础加固

| 编号 | 需求 |
|---|---|
| FR-01-1 | `git_command()` 创建的每个 `git` 进程不继承调用方的 `GIT_DIR`、`GIT_WORK_TREE`、`GIT_INDEX_FILE`、`GIT_OBJECT_DIRECTORY`、`GIT_ALTERNATE_OBJECT_DIRECTORIES`、`GIT_COMMON_DIR`、`GIT_PREFIX`、`GIT_EXTERNAL_DIFF`、`GIT_DIFF_OPTS`；调用点需要时在构造命令后显式设置（如临时 index）仍生效。 |
| FR-01-2 | `git_command()` 统一设置非交互默认值：`GIT_TERMINAL_PROMPT=0`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_SEQUENCE_EDITOR=true`；调用点显式 `.env(...)` 覆盖优先。保留现有英文消息环境处理。 |
| FR-01-3 | 新增只读命令入口 `git_read_command()`：附加 `-c core.fsmonitor=false`、`core.hooksPath=`、`diff.autoRefreshIndex=false`、`hook.post-index-change.enabled=false`、`diff.external=`、`core.attributesFile=`、`submodule.recurse=false`、`log.showSignature=false`、`safe.bareRepository=explicit`，并设 `GIT_OPTIONAL_LOCKS=0`；不默认关闭 lazy fetch（避免 partial clone 读内容回归）。 |
| FR-01-4 | 只读命令入口可附加 `-c core.quotepath=off`、`-c color.ui=false`；通过 `git` 读取提交日志的路径（`refresh.rs` 日志、`file_history.rs`）附加 `-c i18n.logOutputEncoding=UTF-8`。 |
| FR-01-5 | 逐项审计现有 `git_command()` 调用点：只读查询改用 `git_read_command()`；写操作与网络操作保持 `git_command()`，不改变代理、凭据、askpass、hooks 行为。 |
| FR-01-6 | 不新增依赖；纯逻辑（环境变更计划、只读配置参数）可单测。 |

验收：

1. 外部进程环境里设置指向另一个仓库的 `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` 时，rgitui 的 git 查询仍作用于当前打开的仓库。
2. 工作区模块的只读命令（日志、文件历史、后续 `log -L`）不触发 fsmonitor、hooks、external diff。
3. 现有 network / auth / hooks / worktree / sparse / rebase / cherry-pick / conflict 测试全部通过。
4. 只读命令对 partial clone（如已安装 git 场景）不因 `GIT_NO_LAZY_FETCH` 或禁用协议出现回退（本期明确不设置这两项）。

### OM-02 路径传参与 Windows 兼容

| 编号 | 需求 |
|---|---|
| FR-02-1 | 新增路径命令辅助：对支持 `--pathspec-from-file` 的子命令（`add`、`reset`、`rm`、`checkout`、`restore`、`stash` 等）使用 `--literal-pathspecs` + `--pathspec-from-file=- --pathspec-file-nul`，NUL 分隔路径经 stdin 传入，不受命令行长度限制。 |
| FR-02-2 | 对不支持 `--pathspec-from-file` 或需要分批的场景，提供按平台命令行长度上限分批的纯函数；第一处失败即停止并返回该批错误。 |
| FR-02-3 | Windows 上，当 git 参数包含 MSYS2/Cygwin glob 会改写的字符（`~` 开头或含 `? * [ " ' ( ) { }`）时，参数按 Windows 命令行规则加双引号后以 `raw_arg` 传入；其他参数保持原样。 |
| FR-02-4 | 新增的路径辅助先用于 OM-04、OM-12；现有 `run_git` / `run_git_commands` 迁移到同一参数传递函数，保证既有调用同样获得 Windows 引号保护。 |
| FR-02-5 | 老版本 git 不支持 `--pathspec-from-file` 时自动回退到 `-- <paths>` 分批传参（通过错误输出识别并重试一次）。 |

验收：

1. 路径含空格、中文、`*`、`[`、`]`、引号，在 `add` / `reset` / `rm` / `checkout` / `stash` 场景结果正确。
2. 超过 Windows 命令行上限的大量路径操作不再报 `os error 206` 或 missing argument。
3. Windows 上 Git for Windows 与 MSYS2/Cygwin 的 git.exe 均能正确接收 `rev`、路径与带通配符的参数。
4. `cargo test --workspace` 通过，新增纯函数单测覆盖分批边界与引号判定。

### OM-04 冲突“撤销已解决”

| 编号 | 需求 |
|---|---|
| FR-04-1 | 当仓库处于冲突可发生的进行中操作（merge、rebase、revert、cherry-pick、am）时，列出“已解决但可撤销”的冲突路径：读取 `git ls-files --resolve-undo -z` 的历史 stage，过滤掉当前仍有未合并项的路径。 |
| FR-04-2 | 对双方都存在的文件（modify/modify、add/add 等）：执行 `git checkout --merge`（必要时加 `--no-recurse-submodules --ignore-skip-worktree-bits`）恢复 index stage 1–3 与工作区冲突标记。 |
| FR-04-3 | 对仅一方存在的文件（modify/delete 或 delete/modify）：先用 `git update-index -z --index-info` 写回保存的 stage 条目，再按存在的一侧 `git checkout --ours` / `--theirs` 恢复工作区文件。 |
| FR-04-4 | 执行前校验当前 index 仍处于“已解决”状态且记录存在；若冲突状态已被外部改写，拒绝操作并提示刷新。 |
| FR-04-5 | 该操作只在操作进行中可用；操作结束（提交/继续/中止）后不再显示。 |
| FR-04-6 | UI：侧边栏文件右键菜单（或等价入口）在文件可撤销解决时显示「还原冲突解决」，点击后刷新、提示成功；失败通过现有错误提示上报。 |

验收：

1. merge 冲突 → 接受 ours 解决 → 可列出并撤销该路径，工作区恢复冲突标记、index 恢复 stage 1–3，可重新选择冲突方案。
2. modify/delete 冲突解决后撤销，index 与工作区都恢复为冲突状态。
3. 外部修改了该文件或操作已结束后执行撤销，给出错误且不破坏 index。
4. rebase / cherry-pick 冲突场景同样可用；普通无操作状态下不暴露该能力。
5. 中英文菜单与提示完整；`cargo test -p rgitui_i18n` 通过。

### OM-05 重命名/移动保留 index 状态

| 编号 | 需求 |
|---|---|
| FR-05-1 | `rename_worktree_file`（或其后继）在磁盘改名成功后，若旧路径在 index 中存在 stage-0 普通条目、旧路径无冲突、新路径在 index 中不存在、且该条目不是 skip-worktree / assume-unchanged / intent-to-add，则把同一 `(mode, oid)` 条目从旧路径移到新路径，保留已暂存内容与大小写拼写。 |
| FR-05-2 | 不满足条件时保持现有行为：只重命名磁盘文件，不动 index；不破坏已有 index 条目，不产生新的冲突。 |
| FR-05-3 | 仅大小写重命名（`core.ignoreCase`）在磁盘改名的同时更新 index 中的路径拼写。 |
| FR-05-4 | 撤销重命名（`UndoAction::RenameFileBack`）反向重命名时同样迁回 index 条目；失败按现有撤销错误路径提示。 |
| FR-05-5 | 不新增依赖；使用 libgit2 的 index 读写能力完成，不依赖外部 `git` 进程（如实现受阻可退回 `git update-index -z --index-info`，需在提交说明中注明）。 |

验收：

1. 有已暂存修改的已跟踪文件改名后：旧路径不在 index，新路径在 index 且 blob 等于暂存版本（不是工作区版本），`git status` 显示 staged rename + unstaged modification（如有）。
2. 仅工作区修改但未暂存的已跟踪文件改名后，index 条目迁移，旧改动仍可提交/恢复。
3. 未跟踪文件改名：index 不变（行为与现在一致）。
4. 冲突文件、skip-worktree 文件、目标路径已在 index 的情况下：不移动 index，行为与现在一致。
5. 仅大小写重命名后，index 路径拼写为新名称，撤销后恢复旧名称。
6. 现有 `file_ops` 测试更新并通过。

## 7. 功能需求（P2）

### OM-09 批量 cherry-pick 与断点续作

| 编号 | 需求 |
|---|---|
| FR-09-1 | 提交图多选 ≥2 个提交时，右键菜单显示「拣选所选提交」，命令面板提供同一命令；单选仍走现有单提交路径与文案。 |
| FR-09-2 | 所选提交按「旧提交先应用」顺序执行；选择中含合并提交（父提交数 >1）时在开始前拒绝并说明不支持。 |
| FR-09-3 | 全部成功：刷新仓库，记录与现有单提交一致的撤销动作（回到操作前 HEAD）。 |
| FR-09-4 | 遇到冲突：保留 Git 的 sequencer 状态并暂停，提示冲突与剩余提交数；用户解决冲突后点 continue，剩余提交自动继续应用，无需重新选择。 |
| FR-09-5 | 中止：恢复操作前 HEAD 与工作区，清理 sequencer 状态。 |
| FR-09-6 | 不新增依赖；批量执行逻辑可独立测试；不破坏现有单提交 cherry-pick 与 undo。 |

验收：

1. 在临时仓库上把 3 个线性提交批量拣选到另一分支，按旧→新顺序生成 3 个提交。
2. 中间提交冲突时暂停；解决并继续后，后续提交自动应用；中止则完全回到操作前状态。
3. 多选包含合并提交时拒绝且不改变仓库状态。
4. 中英文文案完整，命令面板入口与菜单项可用性正确。

### OM-10 Push 预检

| 编号 | 需求 |
|---|---|
| FR-10-1 | 点击推送（工具栏或命令）时，先对实际推送目标做只读预检：读取当前推送 URL 与目标分支，执行 `git ls-remote` 获取远端 tip，并与本地 tip 比较。 |
| FR-10-2 | 状态分类：远端无该分支或本地领先且不落后 → `Ready`；本地与远端分叉（各有独占提交）→ `Diverged`；远端 tip 在本地不存在，或本地落后于远端 → `FetchRequired`。 |
| FR-10-3 | `Ready`：不增加确认步骤，直接执行现有推送流程（行为与现在一致）。 |
| FR-10-4 | `Diverged`：弹出确认框，显示本地领先 / 远端领先提交数；确认后走现有 `--force-with-lease` 推送，取消则不推送。 |
| FR-10-5 | `FetchRequired`：弹出提示，说明远端有新提交需先获取；可确认触发现有 fetch，不直接推送。 |
| FR-10-6 | 预检自身失败（网络不可达、认证失败、非单推送 URL、分离 HEAD、目标解析失败等）时，不新增阻断：回退到现有直接推送流程（认证/网络错误仍由原流程上报）。 |
| FR-10-7 | 预检与推送一律直连，不接入代理配置（`AGENTS.md` 第 11 节）；凭据复用现有网络命令的 askpass/SSH 逻辑。 |
| FR-10-8 | 不新增配置项、不修改 remote 配置、不写入 fetch 结果（不改变本地 remote-tracking ref）。 |

验收：

1. 本地领先且远端无新提交：点击推送直接成功，无额外弹窗。
2. 本地与远端分叉：出现确认框并显示领先/落后数量；确认后 `--force-with-lease` 成功，取消后远端不变。
3. 远端有新提交且本地未获取：提示需先获取，确认后只执行 fetch；获取后再推送按新状态判断。
4. 预检失败时仍按原流程尝试推送。
5. 代理关闭/开启状态下推送均直连；不改变现有 proxy 测试。

### OM-11 History for Selection（`git log -L`）

| 编号 | 需求 |
|---|---|
| FR-11-1 | diff 视图（工作区文件）存在文本/行选择且选区至少包含一行时，提供「查看所选行历史」入口（右键菜单或命令面板）。 |
| FR-11-2 | 将工作区行范围通过 HEAD 与工作区的差异映射到 HEAD 行范围；选区全为本地新增行（HEAD 中不存在）时给出友好提示，不执行历史查询。 |
| FR-11-3 | 执行 `git log -L<start>,<end>:<path> HEAD`（关闭 color/ext-diff/textconv，提交头与块 diff 可解析），返回按新→旧排序的修订列表：提交元数据 + 该修订前后的代码块文本。 |
| FR-11-4 | 限制返回修订数（默认 100）与总输出大小，超出时截断并提示；支持取消，切仓库/关闭视图后丢弃过期结果。 |
| FR-11-5 | UI 面板列出修订；选中修订显示提交信息与该块 before/after 文本；提供操作选中对应提交（进入现有详情/diff 流程）。 |
| FR-11-6 | 不新增依赖；后端纯解析逻辑可单测；后端错误不影响 diff 视图。 |

验收：

1. 对跨 3 个提交修改过的行范围执行查询，返回 3 条修订且 before/after 文本正确。
2. 选区包含本地未提交修改时，仍以 HEAD 行范围为锚点；全为新增行时提示无历史。
3. 路径含空格/中文、文件被重命名（按 `git log -L` 本身行为）、大历史截断均不 panic。
4. 切换文件或重新选择后结果正确更新；取消后不落地过期结果。

### OM-12 按文件部分储藏

| 编号 | 需求 |
|---|---|
| FR-12-1 | 侧边栏文件行右键菜单（已暂存或未暂存、非冲突）显示「储藏此文件的更改」。 |
| FR-12-2 | 已跟踪文件：执行 `git stash push` 仅包含该路径（含其暂存的已修改/删除内容）；未跟踪文件：附带 `--include-untracked`；其他路径的工作区与暂存状态不变。 |
| FR-12-3 | 使用自动生成的 stash 消息（与现有 `git stash` 一致）；不新增输入对话框。 |
| FR-12-4 | 在 linked worktree 中作用于该 worktree；sparse checkout 中被跳过的路径不受影响；冲突文件不提供该操作。 |
| FR-12-5 | 完成后刷新 stash 列表与状态并提示；没有可储藏更改时给出提示而不是静默成功。 |
| FR-12-6 | 不新增依赖；路径通过 OM-02 辅助传入；兼容没有 `--pathspec-from-file` 的旧 git（回退分批）。 |

验收：

1. 两个文件都有修改，对其中一个执行按文件储藏后：该文件恢复为 HEAD（或移除未跟踪文件），另一个文件修改保留，stash 列表新增一条。
2. 未跟踪文件执行后进入 stash，工作区文件移除；pop 后恢复。
3. 已暂存修改的文件执行后，stash 中包含该改动，其他暂存文件仍保持暂存。
4. sparse checkout 下被排除文件不变；冲突文件无菜单项。

## 8. 暂缓项（P3）需求摘要

仅记录目标，详细实现不在本轮：

| 编号 | 需求摘要 |
|---|---|
| OM-06 | 在 checkout/merge/rebase/pull 等操作前后自动保存本地修改，恢复时保留 staged 与 unstaged 的区分；在 `.git` 写标记以支持中断或异常退出后的恢复；记录删除文件/目录以便恢复。 |
| OM-13 | 独立于 stash 的 Shelf：命名 patch 条目，支持勾选路径搁置、按单文件 unshelve、导入/导出 patch、逐文件 diff；存储放应用数据目录。 |
| OM-14 | 变更列表：本地修改按命名列表分组、活动列表概念、提交时按列表/勾选文件提交；通过复制 index 到临时 `GIT_INDEX_FILE` 完成，不扰动未选中的暂存内容。 |
| OM-15 | 只读三版本对比（HEAD / index / working）及后续的 staged blob 编辑（需可写文本编辑器基础，后者暂不排期）。 |
| OM-16 | Local History：按仓库保存文件快照与标签、系统事件标记，支持单文件/目录历史浏览与回滚；需设置保留量与容量上限。 |
| OM-19 | Smart Checkout/Merge：本地修改阻塞时列出受影响文件，提供「储藏并重试」；依赖 OM-06 的可靠恢复。 |
| OM-20 | 分支同步标记可点击展开 incoming/outgoing 提交列表，并支持从列表发起 pull/push。 |

## 9. 非功能需求

- **依赖**：不新增第三方依赖；全部使用标准库、现有 `git2`/GPUI 组件与系统 `git`。
- **CI 门禁**：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全部通过。
- **i18n**：新增用户可见文案先在 `crates/rgitui_i18n/src/en.rs` 登记，同提交补 `assets/locales/zh-CN.json`；占位符一致；中文用 `other_only`；key 按字节序排列；`cargo test -p rgitui_i18n` 通过。
- **UI**：只用 `rgitui_ui` 组件与主题 token，不写字面量颜色/字号；新菜单项与提示沿用现有右键菜单、确认框与 toast 样式。
- **Windows 优先**：涉及文件系统/路径/引号/行尾的改动需在 Windows 上手工冒烟；测试夹具匿名、临时目录创建。
- **安全**：遵守代理与直连边界；新增网络命令（push 预检）不接入代理、不转发凭据给代理；不输出/保存凭证。
- **性能**：`git log -L` 只在用户显式触发时运行；有界输出与取消；push 预检增加一次只读网络往返，失败即回退；不阻塞 UI 线程。
- **提交粒度**：每项独立提交（如 `fix(git): sanitize git CLI environment`、`feat(git): revert resolved conflicts`），不夹带无关改动；PRD 文档单独提交或按用户要求处理。

## 10. 计划中的 i18n key（实施时按现有命名最终定稿）

- OM-04：`sidebar.file_revert_conflict_resolution`、`git.revert_resolved.running`、`git.revert_resolved.done`、`git.revert_resolved.failed`（已实现；过期/非法状态错误沿用后端英文诊断，不单独落地文案）
- OM-09：`graph.menu.cherry_pick_selected`、`git.cherry_pick_batch.running`、`git.cherry_pick_batch.done`、`git.cherry_pick_batch.conflict`、`git.cherry_pick_batch.conflict_detail`、`git.cherry_pick_batch.merge_unsupported`、`palette.command.cherry_pick_selected`、`palette.description.cherry_pick_selected`
- OM-10：`confirm.push_needs_fetch`、`confirm.push_diverged`、`push.preflight.running`、`push.preflight.failed`（预检失败可静默回退，若记录日志则不落地 UI 文案）
- OM-11：`selection_history.title`、`selection_history.empty`、`selection_history.local_only`、`selection_history.truncated`、`selection_history.before`、`selection_history.after`、`selection_history.open_commit`、`diff.menu.history_for_selection`、`palette.command.history_for_selection`、`palette.description.history_for_selection`
- OM-12：`sidebar.file_stash`、`git.stash_file.running`、`git.stash_file.done`、`git.stash_file.nothing`、`git.stash_file.failed`

## 11. 总体验收

1. 文档中「做 P1」四项与「做 P2」四项均有独立测试与手工冒烟记录，全部通过仓库门禁命令。
2. `wait` 分支上每项为独立提交，提交正文写明参考 open-merge 的行为契约（不复制代码）。
3. 不改变既有快捷键、菜单行为（OM-09/10 仅新增多选菜单与异常确认；OM-04/12 仅新增右键菜单项）。
4. 不引入任何 open-merge 源码或 Apache-2.0 代码片段；依赖清单不变。
5. P3 项未混入本轮代码。
