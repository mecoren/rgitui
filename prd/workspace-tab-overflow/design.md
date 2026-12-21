# 仓库标签页溢出处理与多行显示 — 设计文档

## 1. 需求理解

为仓库（项目）标签页条实现 IDEA 风格的溢出处理：单行放不下时在右侧显示下拉图标，点击列出所有未完整可见的标签页并可点击切换；同时在设置中提供“单行显示标签页”开关，关闭后标签页自动换行成多行。默认保持现有单行行为，右栏/底栏页签不改。

## 2. 现状与落点

- `crates/rgitui_ui/src/tab_bar.rs`：`TabBar`（固定高度单行横向滚动 div + 悬停滚动条 + 可选 `end_slot`）与 `Tab`（标签页样式、图标、脏点、未见点、关闭按钮、拖拽/放置挂接）。
- `crates/rgitui_workspace/src/workspace/layout.rs`：约 688–742 行构造仓库标签页 `TabBar`；1178 行 `.when(show_tab_bar, |el| el.child(tab_bar))` 挂到主布局；右栏/底栏页签各自渲染，不复用此条。
- `crates/rgitui_workspace/src/workspace/tabs.rs`：`open_repo`、`set_active_tab`、`close_tab`、`move_tab`、`restore_workspace_snapshot` 使用 `layout.project_tab_scroll.scroll_to_item`。
- `crates/rgitui_workspace/src/workspace/state.rs`：`LayoutState` 持有 `project_tab_scroll: ScrollHandle`。
- `crates/rgitui_settings/src/lib.rs`：`AppSettings`（参考 `confirm_close_tab` 的 serde 默认值与 `Default` 实现）。
- `crates/rgitui_workspace/src/settings_window/view.rs`：`SettingsView` 字段、`new`、`reload_from_settings`、`save_settings`、`render_general_section` 中的通用设置卡片。
- `crates/rgitui_i18n/src/en.rs`、`assets/locales/zh-CN.json`：文案登记与中文翻译。
- 可参考的既有模式：`sidebar.rs` 的 `render_popover_trigger`（`relative` + `deferred` + `anchored().anchor(Anchor::TopRight).snap_to_window_with_margin` + `on_mouse_down_out`）；`operations.rs` 的后台任务浮层；`workspaces.rs` 的 `escape_layout`（Esc 关闭浮层）。

## 3. 关键决策

| 决策 | 选择 | 理由 |
|---|---|---|
| 作用范围 | 只处理仓库标签页条 | 截图与需求都指向仓库/项目标签页；右栏、底栏页签数量固定且少 |
| 配置语义 | `AppSettings.project_tabs_single_row: bool`，`serde(default = "default_project_tabs_single_row")`，默认 `true` | 对齐 IDEA 的 “Show tabs in one row”；默认单行保持现有行为；旧配置缺字段自动为 `true` |
| 溢出检测方式 | 读取 `ScrollHandle` 实测的 `bounds()`、`offset()` 与 `bounds_for_item(i)`，用纯函数计算未完整可见的标签下标 | 不靠文本宽度估算，适配字体缩放与长仓库名；复用现有滚动条句柄 |
| “隐藏”的判定 | 标签绘制矩形 `bounds + offset` 未完整落在 `viewport` 内（左边越界或右边越界）即计入 | 部分被裁切的页签也看全不了，应能从列表点到；点击后滚动到完全可见 |
| 测量时机 | 单行模式下在 `TabBar` 之后放一个绝对定位的 `canvas` 探针；prepaint 时计算隐藏下标并写入 `Rc<RefCell<ProjectTabOverflow>>`；仅当集合变化时 `window.defer` 通知视图重绘 | 同级子树按顺序 prepaint，探针能读到本帧刚更新的滚动几何；不改实体状态避免 prepaint 期间重入；与 `tab_mark_prepaint` 的思路一致 |
| 溢出按钮 | 放进 `TabBar::end_slot`：`IconButton`（`ChevronDown`，`ButtonSize::Compact`，`Color::Muted`，tooltip），隐藏列表非空时传入，否则不传 | 复用现有 `end_slot` 布局，位于标签条最右侧；按钮消失/出现自然触发下一帧重新测量 |
| 浮层定位与关闭 | 按钮外层 `relative`，打开时 `deferred(anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.))...)`；浮层卡片 `.occlude()` + `.on_mouse_down_out` 关闭；`Workspace::escape_layout` 增加“关闭隐藏页签浮层”分支处理 Esc | 与侧边栏气泡、后台任务浮层一致的定位与失焦体验，且不被标签条裁剪 |
| 列表内容与样式 | 卡片宽约 260px、最大高约 320px 可滚动；顶部小标题“隐藏的标签页”；每行：文件夹图标 + 仓库名（省略）+ 未提交改动圆点 / 未查看提示点；行悬停高亮，点击切换并关闭浮层 | 复用主题 token 与既有圆点语义；只做切换，不把关闭按钮塞进列表以控制范围 |
| 多行模式 | `TabBar::wrap()` 切换为 `flex + flex_row + flex_wrap`，`px(4) py(4) gap(4)`，不设固定高度、不挂滚动条与探针；仓库标签页不传 `end_slot` | 高度随行数自适应，下方内容由 v_flex 自然下移；单行分支保持现有代码路径不变 |
| 状态生命周期 | `ProjectTabOverflow { hidden, menu_open }`；多行模式、`!show_tab_bar`、Home 界面时清空 `hidden` 并置 `menu_open = false`；隐藏集合为空时也关闭浮层 | 避免残留图标/下标失效；临时状态不持久化 |
| i18n | 新增 `settings.project_tabs_single_row.title/.description`、`workspace.tabs.show_hidden`、`workspace.tabs.hidden`；英中同步 | 遵守 AGENTS.md 第 9 节 |
| 依赖 | 不新增 crate 或第三方依赖 | 现有 gpui、rgitui_ui、rgitui_i18n 足够 |

## 4. 数据结构与接口

### 4.1 设置（`crates/rgitui_settings/src/lib.rs`）

```rust
// AppSettings 新增字段
/// 仓库标签页单行显示；关闭后自动换行成多行。
#[serde(default = "default_project_tabs_single_row")]
pub project_tabs_single_row: bool,

fn default_project_tabs_single_row() -> bool {
    true
}
```

`AppSettings::default()` 同步使用 `default_project_tabs_single_row()`。`SettingsView` 新增同名字段，在 `new`、`reload_from_settings` 读取，在 `save_settings` 写回。

### 4.2 标签条组件（`crates/rgitui_ui/src/tab_bar.rs`）

```rust
impl TabBar {
    /// 多行换行布局：标签按需要换行，高度自适应；不再横向滚动。
    pub fn wrap(mut self) -> Self;
}
```

单行路径保持现有 `strip`（`overflow_x_scroll` + `track_scroll` + 悬停滚动条）结构与 `end_slot` 行为；`wrap()` 路径渲染一个 `flex_row + flex_wrap` 容器（`px(4) py(4) gap(4)`），直接放入各标签与可选的 `end_slot`，不加固定高度、滚动与滚动条。

### 4.3 溢出状态与纯函数（`crates/rgitui_workspace/src/workspace/state.rs`、`layout.rs`）

```rust
#[derive(Default)]
pub(crate) struct ProjectTabOverflow {
    /// 单行标签条中未完整可见的标签下标，升序。
    pub hidden: Vec<usize>,
    /// 隐藏页签浮层是否打开。
    pub menu_open: bool,
}

// LayoutState 新增
pub project_tab_overflow: Rc<std::cell::RefCell<ProjectTabOverflow>>,
```

```rust
/// 根据标签条视口、滚动偏移与每个标签的布局边界，返回未完整可见的标签下标。
fn hidden_tab_indices(
    tab_count: usize,
    viewport: Bounds<Pixels>,
    offset: Point<Pixels>,
    bounds_for_item: impl Fn(usize) -> Option<Bounds<Pixels>>,
) -> Vec<usize>;
```

- 未测量（`viewport` 宽为 0 或无任何 `bounds_for_item`）时返回空列表。
- 对每个 `0..tab_count`：取 `bounds`，绘制左/右坐标为 `bounds.left() + offset.x` / `bounds.right() + offset.x`；若 `left < viewport.left()` 或 `right > viewport.right()` 则计入。
- 纯函数便于单元测试（完整可见、部分裁切、滚动到右侧、未测量等）。

### 4.4 Workspace 行为（`layout.rs` / `tabs.rs`）

```rust
impl Workspace {
    fn toggle_project_tabs_menu(&mut self, cx: &mut Context<Self>);
    fn close_project_tabs_menu(&mut self, cx: &mut Context<Self>);
    fn render_project_tab_overflow(&self, cx: &mut Context<Self>) -> AnyElement; // end_slot 内容
}
```

渲染流程：

1. 从 `SettingsState` 读取 `project_tabs_single_row`（缺省按 `true`）。
2. 构造 `TabBar`：
   - 多行：`TabBar::new().scroll(...).wrap()`，清空 `overflow.hidden` 与 `menu_open`，不传 `end_slot`、不渲染探针。
   - 单行：复制隐藏下标到局部变量；若 `!hidden.is_empty()` 则 `.end_slot(render_project_tab_overflow(cx))`；在包住 `TabBar` 的 `relative` 容器里追加绝对定位 `canvas` 探针。
3. 探针 prepaint：调用 `hidden_tab_indices`，与状态比较；变化时更新 `hidden`，若 `hidden` 为空则把 `menu_open` 置 `false`；通过 `window.defer(cx, move |_, cx| cx.notify(view))` 触发下一帧重绘。
4. 浮层渲染：过滤 `hidden` 中 `< self.tabs.len()` 的下标，逐行渲染；点击行捕获下标，执行 `set_active_tab(index, cx)` + 关闭浮层。
5. `escape_layout`：若浮层打开，先关闭并返回 `true`。

### 4.5 文案

| key | 英文 | 简体中文 |
|---|---|---|
| `settings.project_tabs_single_row.title` | Show Tabs in One Row | 单行显示标签页 |
| `settings.project_tabs_single_row.description` | Keep repository tabs on a single row and collect the ones that do not fit behind the button on the right. Turn off to wrap them onto multiple rows. | 仓库标签页保持单行，放不下的标签页收进右侧按钮；关闭后自动换行显示为多行。 |
| `workspace.tabs.show_hidden` | Show hidden tabs | 显示隐藏的标签页 |
| `workspace.tabs.hidden` | Hidden tabs | 隐藏的标签页 |

所有 key 按字节序插入 `en.rs` 与 `zh-CN.json`，中文不使用 `.one` 复数形式。

## 5. 实现步骤

1. 设置与文案：`AppSettings.project_tabs_single_row`（默认 `true`）及默认/序列化测试；`SettingsView` 字段、读取、保存与通用页开关卡片；补齐 `en.rs` 与 `zh-CN.json` 文案。
2. `TabBar::wrap()`：在 `rgitui_ui/src/tab_bar.rs` 增加多行换行布局分支，保证单行现有行为与滚动不变；补多行高度/布局测试。
3. 溢出测量：`LayoutState` 增加 `ProjectTabOverflow` 与 `Rc<RefCell<_>>`；实现并单测 `hidden_tab_indices`；接入单行 `canvas` 探针与延迟重绘。
4. 溢出按钮与浮层：`TabBar::end_slot` 放下拉按钮，实现锚定浮层、隐藏行渲染、点击切换、外部点击/Esc 关闭；接入多行模式与状态清理。
5. 校验：补充组件/纯逻辑/设置/i18n 测试，运行 `cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`；在 Windows 上手工冒烟单行溢出、滚动更新、切换隐藏页签、Esc/外部点击、缩放、多行开关、拖拽与关闭。

## 6. 边界与风险处理

- 首帧尚未测量：`hidden` 为空不显示按钮；探针测得后延迟通知，下一帧出现按钮。
- 按钮出现挤窄滚动区：下一帧探针把新被裁切的标签纳入隐藏集合，集合单调扩大后稳定；窗口变宽导致全部可见时按钮消失，滚动区恢复。
- 浮层被标签条裁剪：使用 `deferred` + `anchored`，与侧边栏气泡一致，绘制在顶层并按窗口边缘回弹。
- 滚轮/拖动滚动条触发重绘后探针重新计算；若滚动不触发通知，则隐藏列表保持上一帧结果，需在测试/冒烟时确认滚动会刷新（gpui 滚动会通知元素重绘）。
- 标签关闭或重排后：渲染时过滤越界下标；点击回调捕获的下标在重绘后的元素树中生效，不会命中旧索引。
- 多行模式下拖拽与放置仍由 `Tab` 自身的 drag/drop 处理，不受布局方向影响。
- 不修改 `Tab` 的视觉样式与主题 token；不引入新依赖与版本变更。

## 7. 测试计划

- `rgitui_settings`：`project_tabs_single_row` 默认值为 `true`；反序列化缺少该字段的 JSON 仍为 `true`。
- `rgitui_ui::tab_bar`：新增 `ViewTest` 用例，窄宽度下用 `wrap()` 渲染多枚标签，验证标签条高度跨多行（下方占位元素位置随行数下移）；既有滚轮横向滚动用例保持通过。
- `rgitui_workspace`：`hidden_tab_indices` 单元测试（全部可见、末尾被裁切、滚到右侧后前面页签隐藏、未测量返回空）；`ProjectTabOverflow` 开关/清空逻辑测试。
- `rgitui_i18n`：`cargo test -p rgitui_i18n` 覆盖新 key 与中文完整性。
- 全量：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。
- Windows 手工冒烟：见第 5 节第 5 步。
