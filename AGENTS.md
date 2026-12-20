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
| 发布产物（`CHANGELOG.md`、`CHANGELOG.zh-CN.md`、`crates/rgitui/resources/linux/com.rgitui.app.metainfo.xml`） | 按版本段合并，两边条目都保留；合并时同一版本号出现两段则合成一段（日期取本 fork 的发布日），历史里已有的重复段不动；已发布的 tag 不移动 |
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

## 10. 版本发布流程（用户说「发版」时执行）

用户说「发版 / 发布新版本 / 打 tag / 升版本到 X.Y.Z」时按本节**完整执行**，不是只改版本号。产出：把上一版本到现在的用户可见改动写进 `CHANGELOG.md` 顶部版本段，同步版本号、AppStream 元数据与日期，提交、打 tag、推送——**推送 tag 就是发版**：`release.yml` 在 `v*` tag 上做版本审计、三平台构建，全部通过后创建 GitHub Release。

### 10.1 单一事实来源

- **更新日志是 `CHANGELOG.md` 加 `CHANGELOG.zh-CN.md` 两份**：英文 `CHANGELOG.md` 由 `release.yml` 取 `## [X.Y.Z]` 段当 GitHub Release 正文，取不到时退回 GitHub 自动生成的 notes（不会失败，所以漏写没有 CI 兜底）；中文 `CHANGELOG.zh-CN.md` 是应用内「关于 → 更新日志」的中文版本，两份的版本段、日期、分类与条目一一对应。文件顶部始终保留 `## [Unreleased]`，新版本段插在它下面，格式 `## [X.Y.Z] - YYYY-MM-DD`；分类沿用 `### Added` / `### Changed` / `### Fixed`（性能改动可用 `### Performance`），条目写成 `- **短标题** — 用户能感知的变化`，沿用相邻版本段的风格，不写提交流水账。应用内按设置语言选择：中文界面读 `CHANGELOG.zh-CN.md`，其他语言读 `CHANGELOG.md`。
- **版本号真值**在 `crates/rgitui/Cargo.toml` 的 `[package] version`；应用内只读 `env!("CARGO_PKG_VERSION")`（`update_checker.rs`），**禁止新增版本字面量**；注释里的举例写 `vX.Y.Z` 占位。
- **版本号不是只有一处，是「一处真值 + 若干必须同步的副本」**：

  | 位置 | 关系 | 漏改后果 |
  |---|---|---|
  | `crates/rgitui/Cargo.toml` `[package] version` | 真值 | — |
  | 其余 11 个 `crates/*/Cargo.toml` | 手工副本（本 workspace 不做版本继承） | 各 crate 版本不一致，`Cargo.lock` 混版本 |
  | `Cargo.lock` | 派生 | 不用手改，`cargo check` 自动重写 |
  | `CHANGELOG.md` 的 `## [X.Y.Z] - YYYY-MM-DD` | 手工副本 | Release 正文退回自动 notes |
  | `CHANGELOG.zh-CN.md` 的同号版本段 | 手工副本 | 中文界面的更新日志缺这一段（`about_section` 测试会拦下） |
  | `crates/rgitui/resources/linux/com.rgitui.app.metainfo.xml` 顶部 `<release>` | 手工副本 | `cargo test` 失败（`linux_metadata.rs`） |
  | git tag `vX.Y.Z` | 手工 | `release.yml` preflight 失败（tag ≠ crate 版本） |
  | 安装包文件名、`.deb`、DMG 版本 | 参数注入（`RGITUI_VERSION`、`-DMyAppVersion`） | 无副本，不用手改 |

- **版本与日期由测试互相约束**：`crates/rgitui/tests/linux_metadata.rs` 要求 metainfo 最新 `<release>` 的版本等于 crate 版本、`CHANGELOG.md` 每个已发布段的 `(版本, 日期)` 都出现在 metainfo、metainfo 严格降序。CHANGELOG 与 metainfo 的日期必须一致，两处都要手改；`about_section` 的测试要求中英文日志的版本、日期、分类与条目数一致，并确认中文段有实际中文内容。
- **tag 必须等于 `v` + crate 版本**，否则 preflight 在构建前失败；tag 带 `-`（如 `v0.8.0-rc.1`）会被标成 prerelease，`/releases/latest` 不返回它。
- **应用内更新检查读本 fork 的 Release**：`update_checker.rs` 读 `CARGO_PKG_REPOSITORY` 的 `/releases/latest`，根 `Cargo.toml` 的 `repository` 固定为 `https://github.com/mecoren/rgitui`。不要把它改回上游；否则「关于 → 检查更新」会去查上游的版本。

### 10.2 执行顺序

1. **定基线**：`git fetch origin --prune`、`git fetch upstream --prune`，`git tag --sort=-v:refname | head -1` 取最新 tag。基线只看 tag，不看 `Cargo.toml`（`wait` 上可能已预置了版本号）。发版只发布 `wait` 当前内容；要带上游新提交，先按第 3 节单独完成同步再发版，不把同步混进发布提交。
2. **收集提交**：`git log --oneline --no-merges <上一版本 tag>..HEAD`。纳入 `wait` 上的用户可见功能与修复、以及同步上游带进来的用户可见改动（`## [Unreleased]` 里通常已有上游条目，逐条核对）。排除 `docs:` / `chore:` / `ci:` / `style:` / `test:`、纯内部重构、发布提交自身与 bot 贡献墙；一个功能的多条提交合并成一条。
3. **定版本号**：用户点名就用；没点名按语义化版本升位（有用户可见新功能升次版本号，只有修复升补丁号）。**必须高于本 fork 与上游已有的全部 tag**（`git ls-remote --tags origin`、`git ls-remote --tags upstream` 核对），否则推 tag 会被拒收，或与上游同名 tag 指向不同提交。**已打过 tag 的版本段永不改写**；用户要求重写已发布版本的日志时先按第 7 节确认，只动文案，不动版本号与 tag。
4. **写日志**：在 `## [Unreleased]` 下插入 `## [X.Y.Z] - YYYY-MM-DD`（日期取发版当天），原有的未发布条目即归入新段，`## [Unreleased]` 保持空段；再补 fork 自己的条目。英文写 `CHANGELOG.md`，中文写 `CHANGELOG.zh-CN.md`，两份的版本、日期、分类与条目一一对应；不写未实测的平台结论，没有内容的分类整节省略。
5. **同步版本与元数据**：按 10.1 清单逐个对齐——12 个 `crates/*/Cargo.toml`、`CHANGELOG.md`、`CHANGELOG.zh-CN.md`、metainfo 顶部 `<release version="X.Y.Z" date="YYYY-MM-DD">`（`url` 指向本 fork 的 `https://github.com/mecoren/rgitui/releases/tag/vX.Y.Z`），再跑 `cargo check` 重写 `Cargo.lock`。
6. **校验**：第 6 节全套零失败（`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`）。`cargo test --workspace` 会跑 `linux_metadata`，版本或日期漏一处就红；`about_section` 的测试要求中英文日志的版本与日期列表一致，并确认中文段有实际中文内容。再确认两份日志的 `## [X.Y.Z]` 段非空，`git status --short` 只有版本号、两份 CHANGELOG、metainfo、Cargo.lock。
7. **提交**：`chore(release): X.Y.Z`，一个提交只含第 5 步的文件，不夹带功能改动。
8. **打 tag**：`git tag -a vX.Y.Z -m "rgitui X.Y.Z"`（沿用既有 annotated tag 形态）。tag 名必须等于 `v` + crate 版本。
9. **推送**：`git push origin wait`，再 `git push origin vX.Y.Z`；不要 `git push --tags` 盲推历史 tag。tag 推上去即公开 Release：`release.yml` 的 preflight（tag 对 crate 版本、工具链 pin）通过后，verify（fmt / clippy / test）与 Windows（zip + Inno Setup 安装包）、Linux（AppImage + tar.gz + deb）、macOS（aarch64 + x86_64 DMG）构建并行跑，全部通过才创建 Release（正文取 CHANGELOG 版本段，附件附 `SHA256SUMS.txt`，含 `-` 的 tag 标 prerelease）。同时 `wait` 上的 CI 也要绿。
10. **发完自检**：等 `release.yml` 全绿，在 Release 页确认正文是该版本段、各平台产物与 `SHA256SUMS.txt` 齐全、文件名里的版本正确；装一次 Windows 安装包，确认「应用和功能」里的版本、启动无 panic、能正常打开仓库；「关于 → 检查更新」应能识别本 fork 刚发布的 Release（`repository` 指向本 fork），中文界面下「更新日志」应显示中文条目。

### 10.3 不要顺手改的

- `release.yml`、`ci.yml`、`script/bundle-*`、`rust-toolchain.toml`：发布链路与校验门禁。`RUST_TOOLCHAIN` 在 `ci.yml`、`release.yml` 各写一份，preflight 与 `rust-toolchain.toml` 比对；发版不升级工具链、不改触发分支。
- `[profile.release]` / `[profile.perf]` 等构建配置。
- `README.md`：徽章与下载链接指向上游，不含应用版本号，发版不需要动。
- 本地 `cargo build --release` 产出的是 dev 渠道（`cn.wait.rgitui.dev`、`rgitui.dev` keyring），不是发布包；本地预演分发内容用 `script/bundle-*`（会设 `RGITUI_RELEASE=1`）。CI 构建因 `GITHUB_ACTIONS=true` 自动是 release 渠道。
- `workflow_dispatch` 不是预演：它同样会创建正式 Release，只在需要重跑同一 tag 时用。

### 10.4 例外

- **tag 撞号/漂移**：远端已有同名 tag 却指向别的提交（并行会话先推过，或上游发布了同号版本）。删远端 tag 属公开动作，先按第 7 节问用户，再 `git push origin :refs/tags/vX.Y.Z` → `git tag -f vX.Y.Z <commit>` → `git push origin refs/tags/vX.Y.Z`；更省事的做法是换一个更高的版本号重发。上游发布了同号 tag 时不要移动任何 tag，把 CHANGELOG 的两段合并，下一个 fork 版本继续高于上游；此后 `git fetch upstream` 会在该 tag 上报 `would clobber existing tag`，属预期，不要强制覆盖本 fork 的 tag。
- **构建失败**：修完走正常提交；优先用同一 tag 的 `workflow_dispatch` 重跑。`wait` 上的 CI 红了就是没完成，不要删 tag 掩盖。
- 禁止对 `wait` / `main` rebase 或 force push；tag 只向前新增。

## 11. 网络代理安全边界（强制，合并上游时保留）

本节是本 fork 本地维护的安全红线，不属于上游约定；合并上游时原样保留，任何情况下不得放宽。

- **推送类操作永远不走代理**：`git push`（含强推、`--set-upstream`）、删除远程分支、恢复远程分支、重命名远程分支（底层为 `git push`），以及今后新增的任何远端写操作、需要凭证的操作，一律直连，禁止接入代理前缀或代理配置。无论设置总开关、工作区开关、仓库开关如何设置，这一条都不可被覆盖。
- **代理仅用于只读网络操作**：仅克隆（clone）、获取（fetch）、拉取（pull）可以在用户显式开启「开启代理」后尝试代理；代理失败必须自动回退直连。
- **代理尝试必须匿名**：不得向代理转发账号令牌、HTTPS 凭据、SSH 私钥、askpass 助手或凭据助手；代理专用配置必须包含清空 `credential.helper` 与 `anonymous` 模式。
- **代理受总开关与范围开关双重约束**：设置中的代理开关是总开关，关闭时任何操作都不得走代理；总开关开启后，只有工作区/仓库/克隆对话框里显式点击「开启代理」的范围才使用代理，不得默认全局走代理。
- **不得改写仓库配置**：代理只能用本次命令的参数级配置（如 `-c url.<代理>.insteadOf=...`），禁止写入 `.git/config`、全局 git 配置或修改 `origin`。
- 修改网络层、克隆、拉取、推送、远程管理相关代码时必须复核本节；新增任何网络操作前先明确其是否属于只读操作，写操作一律直连。
