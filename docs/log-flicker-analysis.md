# 日志区闪烁抖动分析

> 现象来源：7 秒操作录屏（Windows，1440×900，系统缩放 200%）。持续接收串口数据后，右侧日志区内容出现高频闪烁，原有行出现轻微上下位移；窗口尺寸、位置、标题栏与分栏布局均无变化。
> 结论日期：2026-12-11，对应提交前的 `ui-react` 渲染实现。

## 一句话结论

**主要是日志区自身的「滚动定位 + 亚像素光栅化」问题，和屏幕分辨率无关。**
系统缩放（200%）不是根因，只是把 0.5～1 设备像素的位移放大到肉眼可见。

## 现象边界

| 项 | 观察结果 |
| --- | --- |
| 抖动区域 | 右侧日志显示区（HEX 数据行、时间戳） |
| 是否整体抖动 | 否。窗口、自定义标题栏、分栏、按钮均稳定 |
| 触发条件 | 持续接收数据、日志行高频新增或续写 |
| 静态阶段 | 无数据时完全稳定 |

## 代码层面的根因

### 1. 每帧把小数 `scrollHeight` 写回 `scrollTop`（主因）

`ui-react/src/components/LogPanel.tsx:256-263`：

```ts
if (el && stick.current) {
  el.scrollTop = el.scrollHeight;
  setScrollTop(el.scrollTop);
}
```

行高由字号推导：

- 默认 `logFontSize: 12.5`（`ui-react/src/types.ts:393`）
- `.ln` 使用 `line-height: 1.55`（`ui-react/src/styles/app.css:497`）
- `.ln` 还有 `padding: 1px 8px`（`ui-react/src/styles/tokens.css:23`）

单行高度 = 12.5 × 1.55 + 2 = **21.375 CSS px**，本身不是整数。
在 200% 缩放下即 **42.75 设备像素**，每行文字都落在半像素边界上；而 `scrollHeight` 同样是小数，被逐帧赋值给 `scrollTop` 后，Chromium 每次都要按新的亚像素偏移重新光栅化文本，整片文字就在上下 0.5～1 设备像素之间来回跳。

### 2. 自动贴底的触发条件不完整

同一 effect 的依赖是 `[lines.length, active?.id]`，但未开启分帧时数据是**续写最后一行**（`ui-react/src/store.tsx:381-397` 的 `canContinue` 分支），此时 `lines.length` 不变：

- 续写帧：effect 不触发，内容变高但视图不跟随；
- 新增行帧：effect 触发，直接跳到 `scrollHeight`。

两类帧交替出现，视觉上就是一上一下地弹。

### 3. 浏览器滚动锚定与手动 `scrollTop` 冲突

项目未设置 `overflow-anchor`，默认为 `auto`。Chromium 在内容增长时会自行做滚动锚定补偿，紧接着代码又强制赋值 `scrollTop`，两者互相覆盖，每次都在两个位置间跳一次。

## 次要放大项

| 项 | 位置 | 影响 |
| --- | --- | --- |
| 200 行以下全量渲染 | `LogPanel.tsx:114` `VIRTUAL_THRESHOLD = 200`；`LogPanel.tsx:265` 每次 `lines.map` 产生新数组 | 每个 rAF 重建全部行（每行 4 个 span），200% 缩放下重排成本翻倍，闪烁感更强 |
| 虚拟窗口行高估算漏算 | `LogPanel.tsx:281` `lineH = logFontSize * 1.55` | 未含上下 1px padding 与折行倍数，行数超过 200 后占位高度偏差 |
| 视口高度含内边距 | `LogPanel.tsx:142` 取 `el.clientHeight`，含 `.logs` 的 8px 上下 padding | 顶/底边界行在临界位置反复进出 DOM，边缘像在闪 |
| 滚动条收放 | `.logs` 未设 `scrollbar-gutter`（`app.css:480`） | 滚动条出现改变宽度 → 重新折行 → 高度再变 → 再次触发 `ResizeObserver`，形成正反馈 |

## 关于分辨率与缩放

- **分辨率无关**：1440×900 只影响可视行数，不参与上述任何计算。
- **缩放有关但不是根因**：200% 使每行高度从 21.375 变成 42.75 设备像素，亚像素误差从 0.25px 放大到 0.75px，肉眼可见；100% 缩放下同样存在，只是不易察觉。

## 现场验证步骤

按顺序执行，每步可排除一条：

1. 关闭日志工具栏的「自动换行」后继续收数据。长 HEX 行不再折行，若抖动明显减轻，指向「折行重排 + 滚动条收放」。
2. 按 `Ctrl+P` 暂停显示。渲染停止后立刻不抖，确认问题在刷新路径，而非显卡、窗口或 WebView2 合成层。
3. 把系统缩放临时调到 100%，重复同样数据。若只是变轻微而非消失，印证缩放是放大器。

## 修复建议（仅渲染层，不动串口收发逻辑）

1. 贴底取整，只在内容高度真正变化时写入：

   ```ts
   const max = el.scrollHeight - el.clientHeight;
   el.scrollTop = Math.round(max);
   ```

2. 滚动容器加 `overflow-anchor: none`，滚动完全由自身逻辑控制。
3. `.ln` 改为整数行高：例如 `line-height: 20px` 配 `padding: 1px 8px`，实际行高 22px，保证 200% 下每行落在整数设备像素。
4. 虚拟窗口按真实行高计算（至少把 padding 计入），`viewportH` 使用 `clientHeight - paddingTop - paddingBottom`。
5. `.logs` 增加 `scrollbar-gutter: stable`，避免滚动条收放引起的重排。
6. rAF 刷新合并到最多 30fps，并对 `visible` 按 `lines` 引用做记忆化，减少全量重建。

## 相关代码索引

| 文件 | 位置 | 内容 |
| --- | --- | --- |
| `ui-react/src/components/LogPanel.tsx` | 256-263 | 自动贴底 effect |
| `ui-react/src/components/LogPanel.tsx` | 281 | 固定行高估算 |
| `ui-react/src/components/LogPanel.tsx` | 114 | 虚拟化阈值 200 行 |
| `ui-react/src/store.tsx` | 381-397 | 无分帧时续写最后一行 |
| `ui-react/src/styles/app.css` | 480-500 | `.logs` / `.ln` 样式 |
| `ui-react/src/styles/tokens.css` | 23 | `--ln-pad: 1px 8px` |
| `ui-react/src/types.ts` | 393 | `logFontSize: 12.5` |
