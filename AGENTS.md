@CLAUDE.md

# 本 fork 的分支与合并规则

本节是本仓库本地维护的约定，上游没有对应内容；合并上游时保留本节，不要删除。
核心：**本地开发在 `wait` 分支进行，合并时以 `wait` 为准**；UI 改动是本 fork 的主要方向，功能语义冲突必须停下来问用户。

## 1. 仓库与分支

| 名称 | 地址 | 用途 |
|---|---|---|
| `origin` | `git@github.com:mecoren/rgitui.git` | 本 fork，可推送 |
| `upstream` | `git@github.com:noahbclarkson/rgitui.git` | 上游原始仓库，只读（push URL 已禁用） |

- `wait`：**本 fork 的主开发分支**。所有本地提交落在这里；`feat/*`、`fix/*` 从这里拉出、合回这里；向本 fork 提 PR 时基线选 `wait`；推送 `wait` 与向 `wait` 开 PR 都触发 CI。
- `main`：**只作为上游镜像**，内容与 `upstream/main` 一致。不接受本地提交、不作为开发或合并目标，只允许 `git merge --ff-only upstream/main` 向前移动。
- `feat/*`、`fix/*`：短期分支，从 `wait` 拉出，合回前 rebase 到最新 `wait`。

分支关系是单向的：`upstream/main` → `origin/main`（镜像）→ `wait`（开发）。`main` 不向 `wait` 之外合并，`wait` 不直接依赖 `main`，只通过第 3 节合并 `main`。

## 2. 核心优先级（冲突时按序取舍，不得颠倒）

1. **P0**：`wait` 上已有的行为、UI 结构、用户可见交互不被破坏。视觉与交互以 `wait` 为准。
2. **P1**：上游的缺陷修复、安全修复、崩溃修复、性能修复不能被丢弃。
3. **P2**：合并结果尽量小，不顺手重构无关代码。

「以 `wait` 为准」是逻辑、接口、UI 结构以 `wait` 为准，不是把上游改动整块丢掉；上游修复必须逐块手工叠加。

## 3. 同步上游流程

```bash
git fetch upstream --prune

# 第一步：main 镜像上游，不跑测试、不做本地改动
git checkout main
git merge --ff-only upstream/main
git push origin main

# 第二步：合到 wait，这里才做冲突处理与校验
git checkout wait
git merge main
git push origin wait
```

- 无冲突也要完成第 6 节的校验再推送。
- 有冲突按第 4 节处理；功能语义冲突按第 7 节停下来问用户。
- 禁止对 `wait` / `main` 使用 `git rebase`（已推送），禁止 `git push --force`，禁止向 `upstream` 推送。
- 不要用 GitHub 网页的「Sync fork」：它按同名分支同步，而 `wait` 在上游不存在。
- 合并频率尽量高、单次规模尽量小，不要攒大量上游改动一次合并。
- 自检：`git ls-remote --symref origin HEAD` 应返回 `ref: refs/heads/wait`；若仍是 `main`，先在 GitHub 仓库设置里把默认分支改为 `wait`。

## 4. 冲突处理决策表

合并方向是 `upstream/main` → `wait`，在 `wait` 上执行 `git merge main` 时：`--ours` = 本 fork（`wait`），`--theirs` = 上游。

| 冲突情形 | 处理方式 |
|---|---|
| 上游新增文件，本 fork 未碰过 | 直接采用上游版本 |
| 上游删除/重构的文件本 fork 仍在用 | 保留本 fork 版本，必要时迁到本地独立模块 |
| 双方都改了同一文件 | 逐块合并：UI 结构与交互以 `wait` 为准；上游的 bugfix、安全、崩溃、性能修复逐块叠加 |
| 双方新增同名文件/模块 | 保留本 fork 实现；上游实现确有价值时改为独立模块接入，不平铺直搬 |
| `Cargo.toml` / `Cargo.lock` | 以上游为基线，重新叠加本 fork 的依赖，`cargo check` 重新生成锁文件 |
| `.github/workflows/ci.yml` | 保留本 fork 的触发分支（`wait`），叠加上游的构建修复 |
| 纯 UI 冲突（布局、样式、主题、排版） | **以 `wait` 为准**，只吸收上游与功能/缺陷相关的部分；判断不了就停下来问用户 |
| i18n（`crates/rgitui_i18n/src/en.rs`、`assets/locales/*.json`） | 按 key 合并，保留本 fork 的文案与 key；上游新增的 key 直接加入 |
| 上游新增功能，本 fork 没有 | 不用 `git checkout --theirs` 整段搬，按第 5 节移植 |

补充：

- 禁止 `-X ours` / `-X theirs` 作为全局合并策略。
- 每个冲突文件解决后用 `git diff --staged <file>` 复核，确认没有整段回退、没有残留 `<<<<<<<` / `>>>>>>>`。
- 若发现上游把本 fork 的某个改动做成了官方实现，记录到提交正文，后续可删除本地重复实现。

## 5. 上游功能的移植规范

上游有、本 fork 无、且直接合并会冲突的功能，按本 fork 规则重写，不整段复制。

1. 先读懂意图：`git log --oneline upstream/main ^wait` 找到相关提交，`git show <sha>` 弄清行为契约（输入、输出、边界、副作用），不照抄实现。
2. 落到本项目的 crate 分层，不新增层级：`rgitui`（二进制）→ `rgitui_workspace` → `rgitui_git` / `rgitui_diff` / `rgitui_graph` / `rgitui_ai` / `rgitui_ui` → `rgitui_settings` / `rgitui_theme` / `rgitui_i18n`。
3. 沿用本项目的命名、错误处理与 i18n 方案；用户可见字符串先登记 `crates/rgitui_i18n/src/en.rs`，再加 `assets/locales/` 译文。
4. UI 一律使用主题 token 与 `rgitui_ui` 组件，不引入字面量颜色/字号/圆角；不引入上游的辅助宏、工具函数或新依赖，确需新增依赖时在提交正文说明理由。
5. 配置字段、持久化 key、默认值、i18n 文案沿用本 fork 方案，禁止直接搬上游字面量。
6. 上游功能与本 fork 已有实现重复时：合并成一份，保留本 fork 的对外接口，内部吸收上游更优的实现。
7. 提交正文写明来源，例如：`port upstream@1a2b3c4: ...`。

## 6. 提交与校验

- 合并上游：`merge: sync upstream/main <起..止 sha>`，正文列出冲突文件与每处取舍结论。
- 本地功能：沿用现有 conventional commit 风格，例如 `feat(ui): ...`、`fix(commit): ...`；一个提交只做一件事，合并提交里不夹带新功能。
- 提交前全部通过：

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- 合并后执行 `git diff --stat wait@{1} wait`，确认改动规模与预期一致，没有意外的大面积回退。
- 涉及 UI 的改动（本 fork 的主要工作）合并后人工冒烟：启动无 panic、主窗口与各面板正常渲染、主题与字号切换正常、中英文切换无残留、diff 与 commit graph 的滚动/绘制正常，改动过的界面在 Windows 上过一遍。

## 7. 必须停下来询问用户的情况

遇到以下情况不要自行决定，先向用户提出问题并等待答复：

- **功能语义冲突**：上游与本 fork 对同一功能的行为或数据流定义不同，无法同时满足，必须放弃一侧。
- 需要删除或改变本 fork 已有的功能、配置项、数据存储格式。
- 上游修复与本 fork 的 UI 方向冲突，套用修复意味着回退或重做大量界面改动。
- 冲突范围超出预期（例如超过 20 个文件）或涉及核心数据结构。
- 需要新增依赖、升级 GPUI/Zed rev 或 Rust 工具链。
- 需要改变 `wait` / `main` 的分工、默认分支，或把 `main` 当开发分支使用。

## 8. 本地文件与隐私数据（禁止提交）

测试截图、运行日志和本机数据一律不进版本库；这些内容可能暴露仓库名、文件路径、分支/提交信息、账号、令牌或本机环境。本节同样是本 fork 本地约定，合并上游时保留。

- **禁止提交**：`test_output/`、`.screenshots/` 及任何本地截图；`*.log`；性能/调试转储（`*.dhat`、`perf.data*`、`flamegraph*.svg`）；覆盖率产物；`.env*`（`.env.example` 除外）、私钥/证书（`*.pem`、`*.key`、`*.p12`、`*.pfx`）、`.netrc`、`.git-credentials`。
- 上述路径已在 `.gitignore` 中，不要用 `git add -f` 绕过；新增本地产物目录时同步补 `.gitignore`。
- 提交前检查 `git status --short` 与暂存区；误暂存用 `git restore --staged <file>` 撤回，确认未进入历史再提交。
- 截图只用于本地视觉核对（见 `README_TESTING.md`），需要分享时先脱敏（抹掉路径、仓库名、令牌、个人信息），不要直接贴原始截图或原始日志。
- 测试夹具、场景文件和文档示例只用匿名数据；不要写入真实仓库路径、真实远程地址或任何凭证。
- 例外：面向用户的文档资产（如 `assets/screenshots/main.png`）允许提交，但必须是脱敏后的成品图，且新增时在提交正文说明用途。

## 9. 简体中文翻译（新功能必须同步）

本 fork 以简体中文为主要界面语言。任何新增或修改的用户可见文案，必须在同一个提交里补齐简体中文，不允许只加英文。

- 新文案先在 `crates/rgitui_i18n/src/en.rs` 登记 key，再在 `assets/locales/zh-CN.json` 添加对应译文；不要在 UI 代码里硬编码用户可见字符串。
- 遵循 i18n 现有规则：占位符与英文完全一致；中文使用 `other_only` 复数规则，只写 `.other`，不写 `.one`；key 按字节序排列。
- 术语沿用现有中文目录：提交、暂存、储藏、变基、拣选、还原、追溯、工作树、议题、拉取请求、提交图、引用日志等。
- 合并上游时，上游新增的 `en.rs` key 必须在同一次合并中补上 `zh-CN.json` 译文，不允许把界面留成中英混杂。
- 提交前运行 `cargo test -p rgitui_i18n`；设置 → 外观 的语言列表应显示简体中文「已完整翻译」（无「X 条尚未翻译」）。
- 拿不准的译文先用英文原文占位，并在提交正文标注待定；不允许留下空字符串冒充已翻译。
