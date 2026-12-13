# 文件管理 · 需求文档

## 1. 背景

rgitui 的 Staged / Unstaged 文件列表目前只能暂存、取消暂存和丢弃改动，不能在应用内重命名或删除工作区文件，用户需要切到资源管理器。GitComet 的文件管理提供了重命名、删除到回收站与撤销。本需求只借鉴其行为目标与安全边界，不复制其代码；实现独立，保持 MIT。

## 2. 目标

1. 在侧边栏文件行上重命名未暂存 / 未跟踪的单文件，不改索引。
2. 删除单文件时先移入应用回滚目录，60 秒内可撤销。
3. 撤销期结束后（或应用退出 / 下次启动）把回滚文件送入系统回收站，避免永久删除。
4. 危险路径（仓库根、`.git`、子模块、工作区外、目录、符号链接、冲突文件）一律拒绝并给出原因。
5. 复用现有 `UndoStack`（20 条 / 60 秒）与 toast，不新建撤销体系。

## 3. 范围

### 做

- 未暂存 / 未跟踪单文件重命名（同目录改名，不动索引）。
- 单文件删除到回滚目录，可撤销，最终进系统回收站。
- Staged / Unstaged 两个列表的文件行右键菜单。
- 键盘与鼠标两条路径。
- 英文与简体中文文案。

### 不做

- 目录重命名 / 删除。
- 批量重命名 / 批量删除。
- 已暂存文件重命名（避免改索引，等于自动暂存）。
- `git mv`、`git rm`。
- 永久删除（不提供绕过回收站的入口）。
- 从系统回收站反向恢复（撤销只在应用内 60 秒窗口）。

## 4. 功能需求

| 编号 | 需求 |
|---|---|
| FR-1 | 文件行右键菜单包含「重命名」「删除到回收站」；冲突文件两项禁用并显示原因。 |
| FR-2 | 焦点在侧边栏文件行时，`F2` 打开重命名，`Shift+Delete` 删除；冲突文件与不可用项给出一行错误 toast。 |
| FR-3 | 重命名只允许同目录改文件名；弹窗预填当前文件名并全选；实时校验空名、路径分隔符、`.`/`..`、Windows 保留名、目标已存在。 |
| FR-4 | 重命名用文件系统操作，不修改索引；成功后刷新文件列表，并推送 `RenameFileBack` 撤销项。 |
| FR-5 | 删除把文件移动到回滚目录并写 journal；成功后刷新文件列表，并推送 `RestoreDeletedFile` 撤销项。 |
| FR-6 | 删除 / 重命名的成功 toast 带「撤销」按钮，点击撤销对应条目（不是撤销栈顶的其他操作）。 |
| FR-7 | 撤销删除把回滚文件移回原路径；若原路径已被占用则拒绝并提示；撤销重命名把新路径改回旧路径。 |
| FR-8 | 撤销期结束后把回滚文件送入系统回收站；应用退出时尽力清理，未完成的在下次启动继续。 |
| FR-9 | journal 与控制文件放在 `cache_dir()` 下；回滚目录中的路径必须校验在回滚根内，禁止清理任意路径。 |
| FR-10 | 删除或重命名当前 diff 打开的文件后，diff 面板清空或切换到相邻文件，不显示失效内容。 |
| FR-11 | 所有文件系统操作在后台执行；失败以 toast 报错，不 panic、不阻塞 UI。 |

## 5. 交互与快捷键

| 操作 | 键盘 | 鼠标 |
|---|---|---|
| 重命名 | `F2`（侧边栏文件行） | 右键 →「重命名」 |
| 删除到回收站 | `Shift+Delete`（侧边栏文件行） | 右键 →「删除到回收站」 |
| 丢弃改动（现有） | `Delete` | 行内撤销按钮 |
| 撤销 | `Ctrl+Z`（现有撤销） | toast「撤销」按钮 |
| 取消重命名 | `Esc` | 弹窗取消 |

键位登记到 keymap registry，并更新 `docs/KEYBINDINGS.md`。

## 6. 回收站与撤销语义

- 删除不是永久删除：文件先移动到 `cache_dir()/file-trash/<repo-key>/<id>/<file-name>`。
- journal 记录 `original_path`、`rollback_path`、`repo_path`、`deleted_at`、`expires_at`。
- 60 秒内撤销：移回原路径，删除 journal 条目，不进入系统回收站。
- 超过 60 秒：由后台清理任务调用系统回收站（`trash` crate，MIT），删除 journal 条目。
- 应用退出 / 崩溃：下次启动扫描 journal，把仍存在的回滚文件送入系统回收站。
- 跨盘符：`fs::rename` 失败时退化为复制 + 删除，并记录耗时；大文件可能较慢，给出进行中状态。
- 过期清理比撤销窗口多 1 秒宽限，避免撤销与清理竞争。

## 7. 安全与保护路径

拒绝以下目标（菜单禁用 + toast 原因）：

- 仓库根目录、工作区外路径、包含 `..` 的相对路径。
- `.git` 目录内任何路径（包括 worktree 的 git dir）。
- 子模块内的路径（父仓库视角）。
- 目录、符号链接、非常规文件。
- 冲突文件（`FileChangeKind::Conflicted`）。
- 已暂存文件的重命名；删除允许，但索引不变。
- 目标文件名非法：空、含 `/` 或 `\`、`.`、`..`、Windows 保留设备名、结尾空格或句点。
- 目标已存在（大小写不敏感文件系统上按同一文件处理）。

## 8. 非功能需求

- 新增的唯一第三方依赖是 `trash = "5.4"`（MIT，rust-version 1.87），只加在 `rgitui_workspace`；提交正文说明理由。`uuid` 已是 workspace 已有依赖，只是 `rgitui_workspace` 之前未引用。
- 不修改现有持久化格式（`settings.json`、工作区快照、`history_cache.rs` 的 `SCHEMA_VERSION`）。
- 不阻塞 UI 线程；同一工作区的文件操作按提交顺序执行。
- UI 只用主题 token 与 `rgitui_ui` 组件；菜单/弹窗走现有 `ContextMenu` 与 `dialog_frame` 风格。
- 新文案中英文同步；`cargo test -p rgitui_i18n` 通过。

## 9. 边界与错误

- 文件被其他程序占用：操作失败，提示系统错误，不破坏原文件。
- 目标在操作期间被创建：重命名失败，提示「目标已存在」。
- 大小写重命名：Windows 上先改临时名再改目标名。
- 撤销时原路径被新建文件占用：拒绝并提示，回滚文件仍保留在回滚目录。
- journal 损坏：忽略损坏条目并记录日志；不删除未知路径。
- 多标签 / 多窗口操作同一仓库：按操作时间排序；journal 原子写入，最后一个写入者生效。
- 应用在删除后、清理前崩溃：下次启动完成清理。
- 删除的文件正好是当前 diff 文件：刷新后清空 diff 或切到相邻文件。

## 10. 验收标准

1. 未跟踪文件与已修改的已跟踪文件都能重命名；Git 状态显示为重命名或删除 + 新增，索引未被修改。
2. 删除后文件立即从列表消失；60 秒内 `Ctrl+Z` 或 toast「撤销」能恢复内容与路径。
3. 60 秒后文件出现在系统回收站，回滚目录与 journal 条目被清理。
4. 冲突文件、目录、子模块、`.git` 内路径、工作区外路径均被拒绝并给出原因。
5. 大小写重命名、目标已存在、文件被占用、原路径被占用均有明确提示且不 panic。
6. 中英文文案完整；`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 通过。
7. Windows 手工冒烟：右键菜单、F2 / Delete、撤销、回收站、退出后重启清理均验证。

## 11. i18n

新增 key（先 `en.rs`，后 `zh-CN.json`）：

- `sidebar.file_rename`
- `sidebar.file_delete`
- `sidebar.file_rename.disabled`
- `sidebar.file_delete.disabled`
- `file_rename.title`
- `file_rename.placeholder`
- `file_rename.error.empty`
- `file_rename.error.separator`
- `file_rename.error.reserved`
- `file_rename.error.exists`
- `file_ops.renamed`
- `file_ops.deleted`
- `file_ops.rename_failed`
- `file_ops.delete_failed`
- `file_ops.restore_failed`

中文使用 `other_only` 规则，占位符与英文一致，key 按字节序排列。
