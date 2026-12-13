# diff 内查找 · 设计文档

## 1. 需求理解

在 `DiffViewer` 已加载的行上做子串查找，行内高亮并支持上下跳转；只做基础档，不新增依赖，不改 diff 数据模型与语法高亮。参考 GitComet 的交互目标，实现独立，保持 MIT。

## 2. 现状与落点

- `crates/rgitui_diff/src/text_select.rs`：`SourceRows` 已有 unified / split / three-way / file 四种行来源，以及 `drawn(scope, row)`、`display_text(scope, row)`，可直接作为查找输入。
- `crates/rgitui_diff/src/styled.rs`：行文本在 `StyledLine::drawn()`，语法高亮是 `Spans` + `Palette`。
- `crates/rgitui_diff/src/row_view.rs`：`RowPainter::code_runs()` 用 `text_runs(len, style, spans.runs(palette))` 生成 `TextRun`；`text_runs` 已按顺序、不重叠地铺高亮。
- `crates/rgitui_diff/src/lib.rs`：`DiffViewer` 持有 `display_rows` / `sbs_rows` / `three_way_rows`、`scroll_handle`、`render_file_header()`、`render()`；已有 `scroll_row_into_view()`。
- `crates/rgitui_diff/src/file_view.rs`：文件视图用 `FileRow`，统一走 `SourceRows::File`。
- `crates/rgitui_ui/src/text_input.rs`：`TextInput`、`TextInputEvent::{Changed, Submit}`、`set_placeholder_message()`、`focus()`。

## 3. 关键决策

| 决策 | 选择 | 理由 |
|---|---|---|
| 查找范围 | 只查 `drawn(scope, row)` 的当前绘制文本 | 高亮区间必须与绘制文本一致；长行被截断的部分本来就不在屏幕上 |
| 跳过 continuation 行 | 是 | 换行模式把一行拆成多段，逐段查会重复计数 |
| 大小写 | 逐字符小写并记录原字节偏移 | `str::to_lowercase()` 会改变字节长度，不能直接用于区间映射 |
| 高亮实现 | 在 `code_runs()` 里把搜索区间叠加到语法 spans 上 | 不重建 palette、不改缓存行；只在可见行做少量区间切分 |
| 匹配存储 | `(scope, row, 原字节区间)` 列表 + 当前下标 | 跳转只需行号；高亮按行过滤 |
| 状态归属 | `DiffViewer` 自持 `FindState` 与 `Entity<TextInput>` | 与 diff 生命周期一致；切换文件时自然重算 |
| 非代码视图 | 不显示查找栏 | Markdown 渲染行与图片没有稳定文本坐标，强行支持会误导 |
| 依赖 | 零新增 | 基础档不需要 regex；小写映射用标准库 |

## 4. 数据结构

新增 `crates/rgitui_diff/src/find.rs`（`pub(crate)`）：

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindMatch {
    /// TextKey 的 scope：UNIFIED / OLD / NEW / RESULT / INCOMING。
    pub scope: u64,
    pub row: u32,
    /// 相对 `StyledLine::drawn()` 的字节区间。
    pub range: Range<usize>,
}

#[derive(Default)]
pub(crate) struct FindState {
    pub open: bool,
    pub case_sensitive: bool,
    pub query: String,
    pub matches: Vec<FindMatch>,
    pub current: Option<usize>,
}
```

`DiffViewer` 新增字段：

```rust
find: FindState,
find_input: Entity<TextInput>,
```

`RowPainter` 新增只读叠加信息：

```rust
pub find: Option<FindOverlay>, // 按行/scope 查询区间；当前匹配单独标记
```

```rust
#[derive(Clone, Default)]
pub(crate) struct FindOverlay {
    /// (scope, row) -> 该行该列的匹配区间。
    pub ranges: Arc<HashMap<(u64, u32), Vec<Range<usize>>>>,
    /// 当前匹配的键，用于更强的强调色。
    pub current: Option<(u64, u32, Range<usize>)>,
}
```

## 5. 匹配算法

1. 按当前 presentation 取 scope 列表：
   - Unified / File：`[UNIFIED_SCOPE]`
   - Split：`[OLD_SCOPE, NEW_SCOPE]`
   - ThreeWay：`[OLD_SCOPE, RESULT_SCOPE, INCOMING_SCOPE]`
2. 对 `row in 0..rows.len()`，对每个 scope 调 `SourceRows::drawn(scope, row)`；`None` 跳过（continuation 行）。
3. 取 `line.drawn()` 作为文本：
   - 区分大小写：`text.match_indices(query)`。
   - 不区分大小写：构造 `lowered: String` 与 `map: Vec<(lowered_start, orig_start, orig_len)>`；在 `lowered` 上匹配后映射回原区间。只接受能完整映射的匹配。
4. 按 `(row, scope 顺序, range.start)` 自然排序；达到 `MAX_MATCHES = 10_000` 停止。
5. 查询为空直接返回空列表。

纯函数签名：

```rust
pub(crate) fn search_rows(
    rows: &SourceRows,
    scopes: &[u64],
    query: &str,
    case_sensitive: bool,
) -> Vec<FindMatch>;
```

## 6. 高亮叠加

`text_runs(len, style, highlights)` 已要求 highlights 有序且不重叠。新增纯函数：

```rust
fn overlay_highlights(
    syntax: impl Iterator<Item = (Range<usize>, HighlightStyle)>,
    find: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)>;
```

规则：

- 按区间边界切分语法 span；搜索区间内的片段克隆语法 `HighlightStyle`，只替换 `background`。
- 当前匹配用 `cx.status.warning` 的高不透明度；其余匹配用低不透明度。
- 搜索区间与语法 span 相交才切分；无匹配的行保持原 `text_runs` 路径，零额外分配。
- 三栏视图按 scope 分别取对应侧的区间。

## 7. 交互与 UI

- 查找栏插在 `render_file_header()` 之后、行列表之前；`render_file_view()` 同样插入。
- 组成：`TextInput`（占位符 `diff.find.placeholder`）、`Aa` 大小写 `IconButton`、`3/17` 计数、上一个/下一个、关闭。
- 打开：`DiffFind` 命令 → `find.open = true`，`find_input.focus()`，立即重算。
- 输入：订阅 `TextInputEvent::Changed` → 更新 query → 重算 → 跳到距离当前视口最近的第一个匹配。
- `Submit`（Enter）→ 下一个；`Shift+Enter` 在查找栏容器 `on_key_down` 里处理 → 上一个；`Esc` → 关闭并清空。
- 跳转：`scroll_row_into_view(row, ScrollStrategy::Center, cx)`；不设置 `highlighted_row`、不改 `selected_lines`。
- 切换文件 / `install_*_rows` / 刷新后：若 `find.open`，用新 `SourceRows` 重算；当前匹配按 `(scope,row,range)` 尽量保持，否则取第一个。
- 图片 / Markdown：不渲染查找栏；`Ctrl+F` 静默忽略，不打开无效查找栏。

## 8. 键位与 i18n

`crates/rgitui_workspace/src/keymap/registry.rs` 的 `view DiffViewer` 块新增：

- `DiffFind "secondary-f"`
- `DiffFindNext unbound`（供命令面板/按钮复用）
- `DiffFindPrevious unbound`
- `DiffFindClose "escape" in "DiffViewer && FindOpen && !modal"`

`TextInput` 的 `clear_on_escape` 保持 `false`：按 `Esc` 时它 `cx.propagate()`，交给上面这条绑定关闭查找栏，而不是先清空查询。

`CommandId` 增加同名四项，`workspace/commands.rs` 分发到 `DiffViewer` 的 `open_find/close_find/find_next/find_prev`。

i18n key 见需求文档第 9 节；中英文同一提交补齐。

## 9. 测试

- `find.rs` 单测：
  - 空查询、无匹配、单行多匹配、跨 scope、continuation 行不重复。
  - 大小写开关；非 ASCII 小写映射；重叠查询（`aaa` 找 `aa`）行为固定。
  - 匹配上限截断。
- `overlay_highlights` 单测：无交集、完全覆盖、部分相交、多个区间、相邻区间。
- GPUI 视图测试（`rgitui_diff` 的 test-support）：
  - `Ctrl+F` 打开、输入后计数、Enter 跳转、Esc 关闭。
  - 切换 presentation 后重算。
- 手工冒烟：大 diff、side-by-side、冲突视图、文件视图、换行模式、中文内容、Windows。

## 10. 实施步骤

1. 新增 `find.rs` 与纯函数测试（不改 UI）。
2. `DiffViewer` 接入 `FindState`、`TextInput`、行变化时重算。
3. `RowPainter::code_runs` 叠加高亮，四个视图接线。
4. 查找栏 UI、键位、命令分发。
5. i18n、`docs/KEYBINDINGS.md`、全量校验与手工冒烟。

## 11. 风险

| 风险 | 应对 |
|---|---|
| 换行模式行号与逻辑行不一致 | 只查 `drawn` 且跳过 continuation；跳转用首段行号 |
| 大小写映射改变字节长度 | 逐字符映射；只接受完整映射的匹配 |
| 大 diff 每键重算卡顿 | 只重算不重绘；匹配上限；实测 100k 行 diff |
| 高亮切分影响语法颜色 | 克隆语法样式只改 background；纯函数单测 |
| 查找栏抢焦点影响 diff 快捷键 | 输入框聚焦时 keymap 的 `!TextInput` 条件生效；Esc 关闭后恢复 |
| 与文本选择的视觉冲突 | 搜索底色只叠加在 run 上，不改变选择颜色；同时存在时以选择为准 |
