# GitComet → rgitui 功能整合方案（MIT 保全版）

> 版本：v3（2026-12-13）。v2 按「可搬 AGPL 代码」写；用户明确要求**保住 MIT**，全文改为「同源宽松依赖 + 契约重写 + 思路借鉴」路线。
> 参考项目：`D:\DevTools\project\GitComet` —— **AGPL-3.0-only，不是 MIT**（第 1 节给证据）
> 目标项目：`D:\DevTools\project\rgitui` —— `license = "MIT"`，v0.6.3，fork 主开发分支 `wait`
> 调研方式：只读源码、依赖清单与文档。**未编译、未运行任一项目**；行数为 `*.rs` 物理行统计，依赖与许可结论来自 `Cargo.toml`、`Cargo.lock`、`NOTICE`、`assets/open_source_licenses.tsv` 实读。

---

## 0. 结论摘要

1. **GitComet 是 AGPL-3.0-only，全仓无一处 MIT。** 根 `Cargo.toml:107` 写死 `license = "AGPL-3.0-only"`；26 个子 crate 全部 `license.workspace = true`（继承），其中 `win32-window-utils`、`gitcomet-filesystem-native` 还各自显式写了 `AGPL-3.0-only`；`LICENSE` 是 AGPL-3.0 原文；`NOTICE` 同样声明 AGPL-3.0-only。仓库里能搜到的 `MIT` 字样**全部来自 `crates/gitcomet-ui-gpui/assets/open_source_licenses.tsv`**——那是它的**第三方依赖**许可清单，不是它自己的许可。
2. **保住 MIT 就必须放弃「搬它的源码」。** AGPL 代码一旦链进二进制，整个产物即受 AGPL 约束，MIT 保不住（v2 §3.2 已论证）。所以「参考代码」只能到「读契约」为止，不能到「复制实现」。
3. **但有一条合法且高效的捷径被忽略了：用同一批第三方依赖。** GitComet 的能力有很大一部分来自宽松许可的上游库，rgitui 可以直接用同一批：`difftastic 0.72.0 (MIT)`、`mermaid-rs-renderer 0.3.1 (MIT)`、`pulldown-cmark 0.13.6 (MIT)`、`alacritty_terminal 0.26.0 (Apache-2.0)`、`resvg 0.51 (Apache-2.0 OR MIT)`、`fast_image_resize`、`process-wrap`、`chardetng`、`jiff`、`lru`、`tree-sitter 0.27.2 (MIT)`。**同样的能力，不碰 AGPL 一行。** 它的 `open_source_licenses.tsv` 等于一份已审计的白名单。
4. **「参考代码后重写」要设边界，否则等于没设。** 逐行对照改写、照抄常量表/注释/错误文案/测试夹具，仍构成衍生作品。可执行的做法见 §2 的清洁室规则。
5. **真正无法用依赖替代、必须自己写的部分**是 Git 业务逻辑与 GPUI 界面：`gitcomet-git-gix`（108k 行，gix 绑定）与 `gitcomet-ui-gpui`（502k 行，gpui-ce 绑定）都只能读契约后重写。幸好 rgitui 已有等价骨架，是增强而非从零。
6. **优先级不变**：工程护栏（CI 门禁）→ 同源依赖接入 → Git 能力增强 → UI 交互 → 重投入项。

---

## 1. 许可核验（逐项实读）

| 证据位置 | 内容 | 结论 |
|---|---|---|
| `GitComet/Cargo.toml:107` | `license = "AGPL-3.0-only"` | 工作区真值 |
| `GitComet/crates/*/Cargo.toml`（24 个） | `license.workspace = true` | 全部继承 AGPL |
| `GitComet/crates/win32-window-utils/Cargo.toml:6` | `license = "AGPL-3.0-only"` | 显式 AGPL |
| `GitComet/crates/gitcomet-filesystem-native/Cargo.toml:5` | `license = "AGPL-3.0-only"` | 显式 AGPL |
| `GitComet/LICENSE` 第 1–5 行 | `GNU AFFERO GENERAL PUBLIC LICENSE Version 3` | AGPL-3.0 原文 |
| `GitComet/NOTICE` 第 4–5 行 | `licensed under the GNU Affero General Public License Version 3 (AGPL-3.0-only)` | 再次确认为 only，非 or-later |
| `GitComet/crates/gitcomet-ui-gpui/assets/open_source_licenses.tsv` | 上千行 `MIT OR Apache-2.0` | **这是依赖清单，不是项目许可** |
| `GitComet/AI_POLICY.md` | 「让 AI 改写受版权保护的代码不会消除版权」 | 明确排除「AI 洗一遍」的规避思路 |
| `GitComet/CONTRIBUTING.md` + `CLA.md` | 贡献者授予 AutoExplore Oy 可再许可的版权与专利许可 | **只有他们能改许可**；rgbitui 无权单方面改用 MIT |

> 补充：`gitcomet-git-gix` 依赖的 `gix 0.91.0` 本身是 `MIT OR Apache-2.0`，`difftastic 0.72.0` 是 `MIT`。也就是说**技术栈是宽松的，卡住的只有 GitComet 自己的那层实现**。这正好划出了可复用的边界。

---

## 2. 保住 MIT 的三条杠杆

### 杠杆 A：同源第三方依赖（合法、无需谈判、见效最快）

GitComet 把不少能力外包给了上游 crate。rgitui 用同一批，就等于用同一份实现得到同样能力，且许可干净。

| 能力 | 同源依赖 | 许可 | 参考项目用法 | rgitui 落点 |
|---|---|---|---|---|
| 结构化 diff（Difftastic） | `difftastic 0.72.0` | **MIT** | `crates/gitcomet-difftastic/` 直接以库依赖接入 | `rgitui_diff` 新增 diff 引擎选项 |
| Mermaid 图表渲染 | `mermaid-rs-renderer 0.3.1` | **MIT** | `crates/gitcomet-diagrams/` + `vendor/` 补丁 | 新 crate `rgitui_diagrams` |
| SVG 光栅化 | `resvg 0.51` | Apache-2.0 OR MIT | `ui-media` / `diagrams` | `rgitui_diff/image_view.rs` |
| Markdown 解析 | `pulldown-cmark 0.13.6` | **MIT** | `crates/gitcomet-markdown/` | `rgitui_diff/prose.rs` |
| 内嵌终端后端 | `alacritty_terminal 0.26.0` | Apache-2.0 | `crates/gitcomet-ui-terminal/` | 新 crate `rgitui_terminal` |
| 图片重采样 | `fast_image_resize 6.2` | MIT OR Apache-2.0 | `ui-media` | `rgitui_diff/image_view.rs` |
| 子进程管理（进程组/Job Object） | `process-wrap 11.0` | Apache-2.0 OR MIT | `core`、`git-gix` | `rgitui_git/project/auth.rs` |
| 编码探测与转换 | `chardetng 1.0` + `encoding_rs 0.8` | Apache-2.0 OR MIT | `core/text_format` | `rgitui_git` 文本读取 |
| 时间格式化 | `jiff 1.1` | Unlicense OR MIT | `core`、`text` | 可按需 |
| LRU | `lru 0.19` | **MIT** | `text`、`ui-kit` | 已有等价实现，按需 |
| 语法高亮引擎 | `tree-sitter 0.27.2` + grammars | MIT（**个别例外需逐个核**） | `crates/gitcomet-syntax/` | `rgitui_diff/highlight.rs` 可选替换 |
| 文件监听 | `notify 9.0` | CC0-1.0 | `state` | rgitui 现用 `notify 8`，可升 |

**这条杠杆的价值**：Difftastic、Mermaid、内嵌终端、图片增强这四项在 v1/v2 里被判为「高成本」，现在降为「中等」——因为不需要自己实现算法，只需要接线与 UI。

### 杠杆 B：契约重写（读行为，写实现）

适用于没有上游库可用、必须自己写的部分。操作规范：

1. 只读**接口签名、文档、用户可见行为、测试用例的断言意图**；读过实现后，**离开源码再动手写**。
2. **不复制**：常量表、阈值、错误文案、注释、测试夹具、函数拆分方式、变量命名风格。
3. 每处移植在提交正文记一行：`behavior: <功能>，参照 GitComet 的 <行为描述>，实现独立`。
4. 涉及同一功能时优先复用 rgitui 已有实现，把上游更优的**结论**（如「暂存前必须校验快照」）吸收进来，而不是搬代码。
5. 拿不准的边界先问用户，不要「先搬后改」。

### 杠杆 C：思路与工程借鉴（思想不受版权保护）

可借鉴：crate 分层与依赖边界、MVU 之外的机制设计（资源预算、过期协议、执行池划分）、迁移/取消协议、CI 门禁的**检查项设计**、文档组织方式、风险清单。

**必须重写**：脚本、配置、模板、文档正文。`scripts/ci/*.py` 只能照「要检查什么」重写，不能照抄代码。

---

## 3. 基线对比

| 维度 | GitComet | rgitui | 对本方案的含义 |
|---|---|---|---|
| 许可 | AGPL-3.0-only（+CLA） | MIT | 走杠杆 A/B/C，不搬源码 |
| UI 框架 | `gpui-ce` rev `cfa0b82e…` | GPUI zed rev `985bbf42…` | UI 一律重写 |
| Git 读 | gix 0.91 | git2 0.21 | 后端各自实现，契约可对齐 |
| Git 写/网络 | git 子进程 | git 子进程 | 一致 |
| 状态 | MVU（`AppStore` + reducer/effect/scheduler） | entity + `EventEmitter`（`events.rs` 191 KB） | 不换形态，只吸收机制 |
| 语法高亮 | tree-sitter + ~100 grammar | syntect + two-face | 可选替换（lever A） |
| 列表 | `variable_height_list` | `uniform_list` 为主 | 自研变高组件 |
| CI | fmt/clippy/test + 名称一致性 + 边界 + 分卡 + 许可证 + 覆盖率 | fmt/clippy/test | 差距最大，优先补 |
| 规模 | 候选面约 282k 行（含测试） | 全仓约 188k 行 | 只做增量，不搬全量 |

---

## 4. 可融合功能清单

> `【依赖】` = 用同源宽松库实现（lever A）；`【契约】` = 读行为后独立重写（lever B）；`【自研】` = 无上游可依，按 rgitui 架构自建。
> **UI** 指 rgitui 中的界面落点。**复杂度**：低 = 无界面或极小改动；中 = 1–2 个 crate；高 = 跨多层 / 新 crate / 新依赖。

### A 组：工程护栏（P0）

| 功能名称 | 功能描述 | UI | 参考项目实现方式 | 适配当前项目的改造要点 | 预期收益 | 实现复杂度 |
|---|---|---|---|---|---|---|
| A1 依赖边界门禁 | 校验 crate 分层，禁止越层依赖 | 无 | 【契约】`scripts/ci/boundaries.py`：规则表 + `cargo tree --edges normal,build` 可达集，dev-dep 豁免 | 按 rgitui 分层重写规则：`rgitui → workspace → {git,diff,graph,ai,ui} → {settings,theme,i18n}`；`rgitui_perf` 垫底；`rgitui_i18n` 不得依赖 `rgitui_settings` | 新 crate 落位后仍守住分层 | 低 |
| A2 结构分卡 | 结构性计数超阈值必须解释 | 无 | 【契约】`scorecard.py` + baseline 文件；`fn-lines`(≥150)、glob import、时钟调用等；只降不升 | 选 4–6 个指标：长函数、glob import、时钟调用、`events.rs` 订阅函数数、`Workspace` 字段数 | 遏制 74k 行 `rgitui_workspace` 膨胀 | 低 |
| A3 测试清单一致性 + nextest | 校验「实际运行测试名 = 编译清单」 | 无 | 【契约】`run.py`：JUnit 校验 + libtest `successes:` 比对 + 必需前置缺失即失败 | 先接 nextest，GPUI 测试保持单进程；再加名称一致性 | 防止漏测假绿 | 中 |
| A4 一键 preflight | 全部门禁一次跑完并汇总 | 无 | 【契约】`preflight.py`：7 项检查，失败不中断，打印各自耗时 | 串联 fmt/clippy/test + A1/A2/A5 + 文档链接检查 | 减少 push 试错 | 低 |
| A5 许可证清单 | 由 `Cargo.lock` 生成依赖许可清单并 `--check` | 「关于」页 | 【契约】`generate-open-source-licenses.sh`：`cargo metadata --locked` + 捆绑资产 + 无 SPDX 的显式 override | rgitui 目前无此清单；接入后能在 CI 挡住 AGPL/GPL 依赖混入——**正是保住 MIT 的技术保障** | 许可可审计、可回归 | 低 |
| A6 性能预算门禁 | 把 perf 结果变成 CI 阈值 | 无 | 【契约】sidecar 四类测量 + Criterion 置信上界对比 + 共享 runner 只 alert | rgitui 已有 corpus/scenario/report/compare；补 sidecar 记录与预算常量，按自有语料校准 | 挡住 UI/后端改造回退 | 中 |
| A7 崩溃上报 | 崩溃后下次启动提示并可预填 issue | 启动横幅 | 【契约】panic hook 落盘、`session-in-progress` marker + lease、OS 证据匹配、issue URL 生成 | rgitui 已有 `clean_exit` + `mark_startup()` + 恢复 toast；叠加 marker、panic 落盘、预填 issue（指向 `mecoren/rgitui`）；Windows 优先 | 崩溃可诊断 | 中 |
| A8 Linux 依赖漂移校验 | 校验 `DT_NEEDED` / dlopen 库 / glibc 基线 | 无 | 【契约】`readelf -d` / `.dynstr` / `readelf -V` 三段校验 | 白名单改成 rgitui 的 AppImage + deb 实况 | 避免装完启动不了 | 低 |

### B 组：Git 能力（P1）

| 功能名称 | 功能描述 | UI | 参考项目实现方式 | 适配当前项目的改造要点 | 预期收益 | 实现复杂度 |
|---|---|---|---|---|---|---|
| B1 提交签名校验 | Verified / Bad / Expired 徽章 | 图行、详情 | 【契约】先读 `gpgsig` 头过滤未签名提交，签名提交走 `git log --format=%H %G? %GS %GK %GG` 批量、16 条/批、10 s 超时；另探测 gpg/gpgsm/ssh-keygen | rgitui 现有 `is_signed` 只读头**无验签**；新增状态枚举 + 设置开关（默认关）+ 仅校验可见提交 | 供应链可信 | 中 |
| B2 textconv 过滤文件 | git-crypt/transcrypt 文件可读 diff | diff 提示 + 禁用行级 | 【契约】跑 `.gitattributes` 指定的 textconv 命令，结果写私有临时文件、关闭即删 | rgitui **全仓无 textconv（已核实）**；diff 入口改走 `git diff --textconv`；该文件禁用行级暂存与 blame；临时文件落 `cache_dir()` | 加密仓库可用 | 中 |
| B3 隐藏引用过滤 | 排除 `refs/worktree`/`refs/bisect`/`refs/rewritten` | 分支列表 | 【契约】按命名空间硬排除 + worktree 归属判定 | 纯过滤逻辑，列举仍用 git2；提供「显示隐藏引用」开关（默认关） | 避免伪引用误操作 | 低 |
| B4 自动 fetch 退避与指示器 | 失败分级退避、同 common dir 共享、↓N 陈旧态 | 仓库标签、Pull 菜单 | 【契约】host 级封禁 5/15 分钟翻倍至 1 小时；仓库级退避至 8 倍间隔、上限 6 小时；启动宽限 60 s | rgitui 已有 `auto_fetch_interval` + `auto_fetch_decision()`；补分级退避、common dir 去重、behind 指示器、陈旧置灰 | 多仓库网络噪音下降 | 中 |
| B5 分支级 pull 语义 | upstream 校验、fetch-every-branch、超时/取消 | Pull 下拉、进度卡 | 【契约】读 `branch.<n>.remote/merge` 校验唯一 tracking；300 s 无输出超时；进程组取消 | 杠杆 A 可直接用 `process-wrap` 做进程组管理；rgitui 已有 `pull_from_at`，补校验与不可用原因 | 减少「不知为何失败」 | 中 |
| B6 暂存快照校验 | 暂存前校验 diff 快照未过期 | 失败 toast | 【契约】快照 → 校验 → 应用 unified patch（`git apply --cached --recount [--reverse]`） | rgitui 已有 `verify_conflict_snapshot()`；统一为流水线，错误走类型值 | 降低误暂存 | 中 |
| B7 文件管理 | 重命名 / 删除到回收站 / 撤销 | 文件右键 | 【契约】session journal + 回滚目录 + 拒绝受保护路径（仓库根/Git 元数据/子模块边界）+ 单线程保序队列 | 接入 rgitui `UndoStack`（20 条/60s）；不自动暂存 | 免切资源管理器 | 中 |
| B8 冲突解决器增强 | 2-way 投影、块拆分、autosolve、导航 | 冲突工具栏 | 【契约】规则 + 置信度 + 统计的 autosolve；块拆分与手动对齐；minimap | rgitui 已有 `ThreeWayRow`/`Use Ours·Theirs`/`Stage Working Copy`；补 2-way、autosolve、导航、外部 mergetool | 冲突处理效率 | 高 |
| B9 blame 三来源 | 提交版/工作区/暂存区 + 父版本跳转 | blame 视图 | 【契约】`git blame --porcelain` + stage 0→2→3 回退 | 补来源切换与父版本跳转；textconv/LFS 文件禁用 | 追溯更完整 | 中 |
| B10 裸仓库浏览 | bare 打开读历史/diff/blame，写操作置灰 | 「Bare」徽章 | 【契约】`git rev-parse --is-bare-repository` + 「需要仓库/需要工作树」需求分类 | 把需求分类落到 UI 可用性、排队执行、后端方法三处一致；转换功能二期 | 覆盖镜像仓库 | 中 |
| B11 Git LFS | 指针识别、内容下载、锁、tracking | 文件 chip | 【契约】`git lfs` 子进程 + 属性/指针识别 + 错误细分（未安装/对象缺失/已锁定/上传失败） | 一期识别 + 下载 + 错误分类；锁与 tracking 二期 | 大文件仓库 | 中 |
| D2 过期结果协议 | epoch/seq/request-id 判定过期 | 无 | 【契约】每类加载独立标识 + 完成消息必须匹配才接受 | rgitui 已有 `refresh_generation` + `begin_operation`；补「每类独立标识」登记表 | 减少快速切换错乱 | 中 |
| D1 资源预算 | 活跃 + 最近 2 标签，其余停放；pins 保护进行中操作 | 标签保持打开 | 【契约】`WARM_INACTIVE_REPOSITORIES = 2`、pins 清单、fd 耗尽恢复、启动抬 NOFILE | rgitui 有 workspace 级 `ParkedWorkspace`；扩展到**标签级**；Windows 无 RLIMIT 需降级 | 多标签内存/句柄可控 | 中 |
| D3 历史查找外部缓存 | 提交文本不常驻内存 | 查找栏 | 【契约】文本写私有临时文件，内存只留 offsets | 落 `cache_dir()` | 大仓库搜索内存 | 中 |
| D5 历史索引 | 块索引 + 视口优先读取 + 增量生长 | 历史列表 | 【契约】256 块 / 8192 行 LRU / 缺失父标记 / 增量生长条件 | 结构可重写；数据供给用 git2 revwalk 或 `git commit-graph` | 巨型仓库历史 | 高 |

### C 组：UI 与交互（P1，全部【自研】）

| 功能名称 | 功能描述 | UI | 参考项目实现方式 | 适配当前项目的改造要点 | 预期收益 | 实现复杂度 |
|---|---|---|---|---|---|---|
| C1 diff 内查找 | 大小写/整词/正则查找与跳转 | diff 工具栏 | 搜索框 + 文件列表过滤 + 行内高亮 | rgitui diff **无查找（已核实）**；复用 `rgitui_ui` 输入框与 `fuzzy.rs`；高亮走现有 styled runs | 高频刚需 | 中 |
| C2 导航时间线 | 跨仓库/视图/History 的 Back-Forward | 工具栏 + 历史菜单 | 每窗口一条时间线，≤64 条，步骤改写时访问跟随 | 按 rgitui 的 `ProjectTab` 模型自建；不改现有事件流 | 深度浏览不迷路 | 中 |
| C3 变高虚拟列表 | 只建视口内行，支持 1/2/3 行 | 侧边栏、文件列表 | `variable_height_list`（tops + scroll_handle + render_rows） | 在 `rgitui_ui` 新增组件；行高守 `row_height` 与字号缩放规则 | 侧栏信息密度 | 中 |
| C4 焦点顺序 | Tab/Shift-Tab 顺序 + modal 作用域 | 全表单 | `focus_order`（tab index、TabScope、CAPTURES_TAB） | 与 rgitui keymap 冲突检测协同；对话框焦点陷阱 | 键盘可达性 | 中 |
| C5 侧边栏分段与折叠轨道 | 分段控件、图标轨道、sticky header | 侧边栏 | 共享 segmented control，同一测量决定最小宽度 | rgitui 已有 `SidebarSection` 折叠持久化；补分段与轨道 | 窄屏可用性 | 中 |
| C6 文件历史侧栏 | 单文件侧栏历史驱动主 diff | 侧栏 tab | 通过既有消息驱动主 diff 并跟随目标变化 | 现为底部面板，改挂载位置或允许两处挂载 | 历史与 diff 并排 | 中 |
| C7 Git activity | 命令与输出回看、脱敏 | 状态栏 → 面板 | trace2 追踪 hook + 输出保留与截断 | 补 URL 凭据掩码、认证环境变量排除 | 排查失败 | 中 |
| C8 Markdown 增强 | 表格、锚点、围栏、行包装 | 预览面板 | 【依赖】`pulldown-cmark` + 行模型 | 接入同源解析库；渲染层重写走主题 token | 文档仓库体验 | 中 |
| C9 图片/SVG 增强 | 设备像素检查、瓦片重采样 | diff 图片工具栏 | 【依赖】`fast_image_resize` + `resvg` | 大图不卡；不引入其字体资产 | 设计稿 diff | 中 |
| C10 主题 schema 文档 | 主题 JSON schema、示例、错误提示 | 设置 → 外观 | 主题目录 + JSON bundle + 覆盖规则 | rgitui 已有 `json_theme.rs`；补文档与校验 | 自制主题门槛 | 低 |
| C11 命令面板增强 | 不可用原因、模态焦点 | 命令面板 | 上下文谓词 + 不可用说明 | rgitui 已有面板；补原因与 C4 | 可发现性 | 低 |
| C12 内嵌终端 | 底部面板终端 | 底部面板 tab | 【依赖】`alacritty_terminal` + GPUI 视口 | 新 crate；Windows 走 ConPTY；跨平台优先级需用户定 | 不离开应用 | 高 |
| C13 Mermaid 图表预览 | Markdown 中的图表渲染 | 预览面板 | 【依赖】`mermaid-rs-renderer` + `resvg` | 新 crate；离线渲染；许可 MIT 可直接用 | 文档/设计仓库 | 中 |
| C14 Difftastic 结构化 diff | 按语法结构对比 | diff 引擎选项 | 【依赖】`difftastic 0.72.0` 以库接入 | rgitui 新增 diff 引擎枚举 + 设置项；与现有 syntect 高亮并存 | 结构性改动更易读 | 中 |

### E 组：CLI、进程与分发（P2）

| 功能名称 | 功能描述 | UI | 参考项目实现方式 | 适配当前项目的改造要点 | 预期收益 | 实现复杂度 |
|---|---|---|---|---|---|---|
| E1 difftool/mergetool | 兼容 KDiff3/Meld，幂等 setup/uninstall | 独立窗口 | 【契约】`--L1/--L2/--L3`、`-o/--output`、`--base`、位置参数歧义判定、退出码 0/1/2、`*.backup.*` 备份 | 前缀改 `rgitui.*`；Windows 优先 | 进入 git 工具链 | 中 |
| E2 单实例 broker | 二次启动转发到已有窗口 | 无 | 【契约】claim 与 bind 分离、token 校验、IO 上限 | Windows 用命名管道或本地 socket；失败回落前台启动 | 避免多实例分裂 | 中 |
| E3 发布签名与符号 | Windows 签名、macOS 公证、符号上传 | 无 | 【契约】codesign/notary/staple + Breakpad 符号发布 | 需证书与 CI secret；先做 Windows | 安装信任 | 中 |

### F 组：不建议

| 项 | 理由 |
|---|---|
| 搬任何 GitComet 源码 | 破坏 MIT；见 §1、§2 |
| 整体替换为 MVU 状态层 | 153k 行与 `Workspace`+`EventEmitter` 正面冲突，等于重写 UI 接线 |
| 换 gix 后端 | `git2::Oid` 已渗透 diff/graph/workspace/undo/census；且收益不足 |
| 扩展 API | 无插件需求；贡献点近 20 类 |
| git-annex / reftable 自研解析 | 用户群极小 / 无需求 |
| 切换到 gpui-ce | 违背 pin 策略，风险扩散到全 UI |
| GitComet Pro 功能 | 不在开源仓，无来源 |

---

## 5. 分阶段执行方案

### 阶段 0：许可护栏与基线（T+0 ~ T+1）

| 项 | 内容 |
|---|---|
| 目标 | 把「守住 MIT」变成机器可执行的约束，并冻结基线 |
| 负责模块 | `scripts/ci/`（A5 许可证清单先行）、`crates/rgitui_perf`、`prd/` |
| 前置依赖 | 无 |
| 工作内容 | ① 先做 A5：生成 `Cargo.lock` 全量许可清单，加 `--check` 与「禁止 AGPL/GPL 进入依赖树」规则；② 基线采集：`gen-corpus` + 6 场景（`startup`/`graph-scroll`/`diff-browse`/`hover-sweep`/`idle`/`soak`）；③ 测试清单快照；④ 建立「参考台账」：每项写清「读了什么、得到什么契约结论、实现独立」 |
| 验收标准 | 许可清单生成并在 CI 生效；**故意加一个 AGPL 依赖时 CI 必须失败**（负向验证）；perf 基线两次 `compare` 无 regression；台账模板入库；**未改任何功能代码** |

### 阶段 1：工程护栏（T+1 ~ T+4）

| 负责模块 | `scripts/ci/`、`scripts/dev/`、`.github/workflows/ci.yml` |
|---|---|
| 前置依赖 | 阶段 0（A5 已能拦住 AGPL） |
| 工作内容 | A1 → A2 → A4 → A3 → A8 → A6（先 alert 不 fail） |
| 验收标准 | 每个门禁有负向验证记录；nextest 接入后 CI 墙钟不增；preflight 本地 < 2 分钟；`cargo fmt/clippy/test` 全绿 |

### 阶段 2：同源依赖接入（T+4 ~ T+8）

| 负责模块 | `rgitui_diff`、`rgitui_ui`、新增 `rgitui_diagrams`、`Cargo.toml` |
|---|---|
| 前置依赖 | 阶段 0（A5 可校验新依赖）、阶段 1（A1 边界） |
| 工作内容 | C14 Difftastic（MIT）→ C8 `pulldown-cmark` → C13 Mermaid（`mermaid-rs-renderer` + `resvg`）→ C9 图片（`fast_image_resize`）→ B5 引入 `process-wrap` → `notify` 8→9 |
| 验收标准 | ① 每个新依赖进 A5 清单且 `--check` 通过；② 全部 feature gate，默认关闭或按需开启；③ 二进制体积与构建时间变化有记录；④ 新增 UI 走主题 token 与 i18n；⑤ perf 无回退；⑥ Difftastic 与现有 syntect 高亮可共存切换 |

### 阶段 3：Git 能力契约重写（T+8 ~ T+16）

| 负责模块 | `rgitui_git`、`rgitui_workspace`、`rgitui_settings`、`rgitui_i18n` |
|---|---|
| 前置依赖 | 阶段 1、阶段 2（`process-wrap`） |
| 工作内容 | D2 过期协议 → B3 隐藏引用 → B1 签名校验 → B4 自动 fetch 退避 → B5 pull 语义 → B2 textconv → B6 暂存校验 → B9 blame → B10 裸仓库 → B11 LFS 一期 → D1 资源预算 |
| 验收标准 | ① 每项有 `TempRepo` 测试；② 错误以类型值传递，禁止匹配文本前缀；③ 新文案 `en.rs` + `zh-CN.json` 同步，`cargo test -p rgitui_i18n` 通过；④ 新设置默认关闭/保守；⑤ `medium`/`large` 语料无回退；⑥ 签名校验开启后首屏不阻塞；⑦ 自动 fetch 用假远端验证退避；⑧ 提交正文有「行为来源」一行 |

### 阶段 4：UI 与交互（T+16 ~ T+26）

| 负责模块 | `rgitui_ui`、`rgitui_diff`、`rgitui_workspace`、`rgitui_theme`、新增 `rgitui_terminal` |
|---|---|
| 前置依赖 | 阶段 1、2、3 |
| 工作内容 | C1 diff 查找 → C3 变高列表 → C4 焦点顺序 → C2 导航时间线 → C5 侧栏分段 → C6 文件历史侧栏 → C7 activity → C11 命令面板 → C10 主题文档 → C12 终端（若批准） |
| 验收标准 | ① 键鼠等价，每个新交互有 keymap 并重新生成 `docs/KEYBINDINGS.md`；② 主题/字号/中英文切换无残留；③ `graph-scroll`/`diff-browse`/`hover-sweep`/`idle` 无回退；④ 滚动容器一律 `scrollable()` + `Scrollbar`；⑤ Windows 手工冒烟通过 |

### 阶段 5：按需重投入（T+26 起）

B8 冲突解决器增强、E1–E3、D5 历史索引、D3 查找缓存。每项独立提交、独立验收；新增持久化路径走 `config_dir()`/`cache_dir()`；发版按 `AGENTS.md` 第 10 节。

---

## 6. 时间节点与风险

### 6.1 里程碑

| 里程碑 | 周期 | 交付物 | 通过判据 |
|---|---|---|---|
| M0 许可护栏与基线 | T+0 ~ T+1 | A5 许可证门禁、perf 基线、测试快照、参考台账 | 加 AGPL 依赖能被 CI 拦住；基线可复现 |
| M1 工程护栏 | T+1 ~ T+4 | A1–A6、A8 | 负向验证齐备；CI 墙钟不增 |
| M2 同源依赖 | T+4 ~ T+8 | Difftastic、Markdown、Mermaid、图片、process-wrap | 许可清单干净；feature gate；体积/构建有记录 |
| M3 Git 能力 | T+8 ~ T+16 | D2、B1–B6、B9、B10、B11 一期、D1 | 全方法有测试；i18n 完整；语料无回退 |
| M4 UI 与交互 | T+16 ~ T+26 | C1–C11（+C12、C13） | 键鼠等价；主题/字号/中英文无回归；Windows 冒烟通过 |
| M5 重投入 | T+26 起 | B8、E1–E3、D5、D3 | 每项独立验收 + 全量回归 |

### 6.2 关键路径

`A5 许可证门禁` → `A1 边界` → `同源依赖接入` → `Git 能力重写` → `UI 交互`。

不可压缩三点：**A5 必须最先**（否则「保住 MIT」只是口头承诺）；**A1 必须在新增 crate 之前**；**同源依赖必须在 UI 之前**（Difftastic/Mermaid 会牵动 diff 与预览面板结构）。

### 6.3 风险登记册

| 风险 | 触发信号 | 影响 | 应对措施 |
|---|---|---|---|
| **许可污染**（最严重） | 依赖树出现 AGPL/GPL；某文件被写成「参照 GitComet 实现」的逐行改写 | 失去 MIT，且已发布版本不可撤回 | A5 门禁 + 「禁止 AGPL/GPL」规则进 CI；代码评审检查逐行相似度；提交正文强制「行为来源」一行；疑点先停下问用户 |
| 「参考后重写」退化为抄写 | 变量改名、结构一致、常量表相同、注释雷同 | 仍属衍生作品 | 清洁室规则（§2 杠杆 B）：读契约→离开源码→独立实现；不复制常量/注释/夹具；关键模块可让「读的人」与「写的人」分开 |
| 上游合并冲突 | `wait` 合并上游时与本地改动冲突 | 合并成本上升 | 按 `AGENTS.md` 第 3–6 节小批量高频合并；合并提交不夹带功能 |
| 依赖版本冲突 | `notify` 8→9 升级破坏现有 watcher；新增依赖拉高 MSRV | 构建失败 | `notify` 升级单独提交并跑 watcher 测试；依赖升级不混在功能提交里 |
| 同源依赖名不符实 | Difftastic/Mermaid 的**语法 grammar 或内置字体**另有许可 | 发布受阻 | 逐个核对 grammar 与字体许可（参考项目用 override 登记过例外）；字体资产单独声明 |
| 二进制与构建时间膨胀 | 新增 tree-sitter 100 grammar / alacritty / resvg | 发布包变大、CI 变慢 | 全部 feature gate 默认关；记录体积与构建时间；超阈值裁剪 |
| 性能回退 | `compare` 报 regression；`idle` 有多余重绘 | 违背产品定位 | A6 门禁先行；每阶段跑语料；超预算必须解释 |
| i18n / 主题 / 渠道遗漏 | 只有英文；字面量颜色；`dirs::` 直调 | 界面混杂、主题破损、渠道串台 | i18n 测试 + 主题快照 + 反向扫描；路径一律 `config_dir()`/`cache_dir()`；渠道只用 `channel::is_release()` |
| 测试假绿 | 门禁绿但漏跑 | 缺陷逃逸 | A3 名称一致性 + 必需前置缺失即失败 |
| 重复实现 | rgitui 已有能力被又写一遍 | 维护成本翻倍 | 每阶段开头先盘点已有实现；「部分具备」的做增强不做重建 |
| 人力 / 排期 | M4 滞后 | 收益延后 | 阶段可独立发布；M4 按优先级裁剪，先交付 C1/C3/C4 |

---

## 7. 兼容性保障要求

### 7.1 架构不变量

1. **分层**：`rgitui → rgitui_workspace → {rgitui_git, rgitui_diff, rgitui_graph, rgitui_ai, rgitui_ui} → {rgitui_settings, rgitui_theme, rgitui_i18n}`。新增 `rgitui_diagrams`/`rgitui_terminal` 落在基础层，不得反向依赖 `rgitui_workspace`。由 A1 守护。
2. **线程**：git2 / FS / HTTP 不在 UI 线程；异步结果以 `Send` 快照回主线程；操作以 `begin_operation` 起、`operation_refresh` 收。
3. **过期丢弃**：任何异步完成先与 `refresh_generation` / 加载标识比对（阶段 3 起按 D2 统一）。
4. **非前台标签**：只留脏标记，由 `Workspace::set_active_tab` → `GitProject::set_active` 驱动；后台标签不启子进程。
5. **渠道隔离**：只用 `channel::is_release()`；新路径必须经 `config_dir()` / `cache_dir()`。
6. **autostash**：任何以 libgit2 结束/中止操作必须经 `autostash.rs`。

### 7.2 UI 不变量

只用主题 token 与排版基础（`.code_text(cx)`、`rems_from_px`/`scaled_px`、`Label` caption/body/title/heading、`ButtonStyle`、`rounded_*`）；滚动一律 `scrollable()` + `Scrollbar`；`uniform_list` 行高统一；新交互必须有键鼠双路径并登记 keymap。

### 7.3 i18n 不变量

先 `en.rs` 登记 → 再 `zh-CN.json`；占位符一致；中文只用 `.other`；key 字节序；在 `render` 中翻译；`cargo test -p rgitui_i18n` 通过；设置 → 外观显示「已完整翻译」。

### 7.4 数据与行为不变量

现有命令/快捷键/设置默认值不变；不改变持久化格式（`settings.json`、工作区快照、`history_cache.rs` 的 `SCHEMA_VERSION`）；撤销栈语义不变；版本号真值唯一。

### 7.5 许可不变量（本版核心）

1. **依赖树零 AGPL/GPL**，由 A5 在 CI 强制。
2. 新增依赖必须在清单中声明许可，`--check` 通过。
3. 捆绑资产（字体/图标/语料）单独声明许可。
4. 提交正文对「借鉴了外部行为」的改动记一行来源（不涉及版权声明，只作可追溯）。
5. 禁止把参考项目的文件名、注释、测试名原样写入本仓——既是版权边界，也让相似度审查无噪音。

---

## 8. 测试验证标准

| 层级 | 要求 |
|---|---|
| 单元测试 | 视图逻辑抽成 GPUI-free 纯函数；git 层新增逻辑必须有 `rgitui_test_support::TempRepo` 测试；错误以类型值断言 |
| 契约测试 | 每项重写的 Git 能力至少覆盖：正常路径、边界（空/超大/二进制/子模块）、失败路径（权限/锁/网络） |
| 集成测试 | 扩展 `crates/rgitui/tests/integration_test.rs`；`linux_metadata.rs` 与 `about_section` 保持绿 |
| 视图测试 | `rgitui_test_support::ViewTest`；GPUI 测试单进程隔离 |
| 门禁 | fmt / clippy `-D warnings` / `cargo test --workspace` + A1/A2/A3/A5/A6 |
| 许可门禁 | 依赖清单 `--check`；**故意注入 AGPL 依赖必须失败**（每次新增依赖时复跑） |
| 性能 | 6 场景跑 `medium`/`pathological`；`compare` 退出码 1 即失败；dhat 计时不作验收样本 |
| 手工冒烟（Windows 必做） | 启动无 panic；面板渲染正常；主题/字号切换；中英文切换；diff 与提交图滚动/绘制；改动界面逐项过 |

**阶段准入/准出**：准入 = 上阶段验收全满足 + 本阶段门禁上线 + 无未解释回退。准出 = 测试与门禁全绿 + i18n 完整 + 许可清单干净 + perf 无回退（或有书面解释）+ 负向验证记录 + 截图不入库。

---

## 9. 待确认问题

1. **同源依赖白名单是否照单接受**：Difftastic（MIT）、Mermaid（MIT）、`alacritty_terminal`（Apache-2.0）、`pulldown-cmark`、`resvg`、`fast_image_resize`、`process-wrap`、`notify` 8→9。这几项能显著降低「重投入」成本，但会带来二进制膨胀。
2. **C12 内嵌终端是否纳入**：`alacritty_terminal` 许可干净，但需要新 crate + ConPTY + 跨平台测试，是本方案里唯一的「高」成本 UI 项。
3. **tree-sitter 是否替换 syntect**：依赖许可干净，但要替换整个高亮管线（`highlight.rs`/`styled.rs`/`syntax_theme` 设置），并逐个核对约 100 个 grammar 的许可。
4. **「参考代码」的尺度**：是否接受 §2 杠杆 B 的清洁室规则（读契约、不复制实现与常量表），还是要求更严格（完全不读实现，只读文档与用户行为）？
5. **门禁脚本形态**：接受 Python 门禁（Windows CI 需 Python）还是必须 Rust / PowerShell？
6. **文档拆分**：本方案是否按 `/prd` 惯例拆成 `requirements.md` + `design.md` 以进入实现？

---

## 附录 A：证据索引（GitComet）

| 主题 | 路径 |
|---|---|
| 许可（核心证据） | `Cargo.toml:107`、`LICENSE`、`NOTICE`、`crates/*/Cargo.toml`、`crates/gitcomet-ui-gpui/assets/open_source_licenses.tsv` |
| 治理 | `CONTRIBUTING.md`、`CLA.md`、`CLA-ENTITY.md`、`AI_POLICY.md` |
| 架构与状态流 | `docs/architecture.md` |
| 依赖白名单（lever A） | `crates/gitcomet-ui-gpui/assets/open_source_licenses.tsv`（`difftastic`/`mermaid-rs-renderer`/`pulldown-cmark`/`alacritty_terminal`/`resvg`/`tree-sitter` 等条目） |
| 行为契约来源 | `docs/automatic-fetch.md`、`docs/pull.md`、`docs/bare-repositories.md`、`docs/hidden-refs.md`、`docs/git-lfs.md`、`docs/filtered-files.md`、`docs/commit-signatures.md`、`docs/repository-resource-budget.md`、`docs/indexed-history-performance.md`、`docs/file-management.md`、`docs/shortcuts.md`、`docs/themes.md` |
| 工程门禁思路 | `scripts/ci/*.py`、`scripts/dev/preflight.py`、`scripts/check-linux-runtime-deps.sh`、`scripts/generate-open-source-licenses.sh` |
| 关键实现（仅供读契约） | `crates/gitcomet-core/src/{services,error,merge,merge/plan,conflict_session,history_index,patch_action,partial_patch,text_format,filesystem}.rs`、`crates/gitcomet-git-gix/src/`、`crates/gitcomet-state/src/store/`、`crates/gitcomet-ui-gpui/src/view/` |

## 附录 B：证据索引（rgitui）

| 主题 | 路径 |
|---|---|
| 约定 | `AGENTS.md`、`CLAUDE.md`、`PRODUCT.md` |
| 许可与版本 | `Cargo.toml`（`license = "MIT"`）、`LICENSE`、`crates/rgitui/Cargo.toml`（0.6.3）、`CHANGELOG.md`、`CHANGELOG.zh-CN.md` |
| Git 层 | `crates/rgitui_git/src/project/` |
| diff / 图 | `crates/rgitui_diff/src/`、`crates/rgitui_graph/src/` |
| 工作区 | `crates/rgitui_workspace/src/workspace/`、`command_palette.rs`、`markdown_view/` |
| 设置 / 主题 / i18n | `crates/rgitui_settings/src/`、`crates/rgitui_theme/src/`、`crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json` |
| 性能与测试 | `docs/PERFORMANCE.md`、`crates/rgitui_perf/`、`crates/rgitui_test_support/`、`.github/workflows/{ci,release}.yml` |
