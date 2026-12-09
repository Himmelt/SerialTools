# 图标生成

应用图标的唯一设计源是 `src-tauri/icons/icon.svg`。所有 PNG / ICO 都由它生成，
**不要手工编辑位图**，改 SVG 后重新跑下面的命令即可。

## 设计说明

- 造型：字母 `S` 用数字方波（串口信号）折线画成 —— 既读作 "S"（SerialTools），
  又读作一路串口波形，一体两义。
- 配色：`#8879F7 → #493AC9` 斜向渐变，与应用主题强调色 `#5b4be0` 同族；
  顶部 20% 白色高光提供轻微体积感，避免纯平色显得廉价。
- 圆角：底板 `rx=112`（512 画布下约 22%），描边 62px 且带圆头圆角 ——
  保证 16px 任务栏尺寸下折线依然清晰不断糊。

## 用法

```powershell
cd tools/icons
npm install
npm run render          # SVG -> 多尺寸 PNG（输出到 build/）
npm run pack            # PNG  -> 多分辨率 icon.ico
```

或者一次跑完：

```powershell
node render.mjs ..\..\src-tauri\icons\icon.svg build 16 20 24 32 40 48 64 96 128 256 512
python pack_ico.py icon build ..\..\src-tauri\icons\icon.ico 16 20 24 32 40 48 64 96 128 256
```

## 产物

| 文件 | 用途 |
| --- | --- |
| `src-tauri/icons/icon.svg` | 设计源（矢量，唯一需要手工维护的文件） |
| `src-tauri/icons/icon.ico` | Windows exe / 任务栏图标，含 10 个分辨率 |
| `src-tauri/icons/32x32.png` | Tauri 标准图标集 |
| `src-tauri/icons/128x128.png` | Tauri 标准图标集 |
| `src-tauri/icons/128x128@2x.png` | Tauri 标准图标集 |
| `src-tauri/icons/icon.png` | 512×512 主图 |

## 尺寸策略

`render.mjs` 对每个尺寸都用矢量在该分辨率下**重新渲染**，而不是缩放大图，
所以小尺寸边缘保持干净；`pack_ico.py` 对 ≤48px 写 32 位 BMP（兼容性最好），
更大尺寸写 PNG（压缩率高、边缘更干净）。

## 设计稿对比（可选）

`candidates.mjs` 会生成多套候选 SVG，`preview.mjs` 把它们渲染成对比图，
用于以后调整造型时挑选参考。

## 界面图标（Office 365 / Fluent UI）

应用侧栏等界面图标来自微软官方开源图标库 **Fluent UI System Icons**，
也就是 Office 365 网页/桌面端使用的那套图标（MIT 许可）。

- npm 包：`@fluentui/svg-icons`
- 当前固定版本：`1.1.347`
- 上游仓库：<https://github.com/microsoft/fluentui-system-icons>
- 镜像源：`https://registry.npmmirror.com`

### 一键拉取

```powershell
cd tools/icons
npm run icons:fluent
```

脚本 `fetch-fluent-icons.mjs` 会下载指定版本的 tgz，解压到
`tools/icons/.fluent-cache/`（已 gitignore），再把当前用到的图标复制到
`tools/icons/fluent/`，并生成 `manifest.json` 记录版本与映射。

### 当前映射

| 用途 | npm 包内文件 | 输出 |
| --- | --- | --- |
| 串口 | `plug_connected_24_regular.svg` | `fluent/plug-connected.svg` |
| TCP / UDP | `globe_24_regular.svg` | `fluent/globe.svg` |
| 历史 | `history_24_regular.svg` | `fluent/history.svg` |
| 设置 | `settings_24_regular.svg` | `fluent/settings.svg` |
| 新建 | `add_24_regular.svg` | `fluent/add.svg` |

### 筛选漏斗

日志工具栏的漏斗筛选图标来自同一套 Office 365 图标的 Segoe MDL2 版本：
`@fluentui/react-icons-mdl2` 的 `FilterIcon`（viewBox `0 0 2048 2048`），
路径已内联到 `ui-react/src/components/LogPanel.tsx` 的 `FilterIcon`。
Fluent UI System Icons 里的 `filter_*` 是三条横线，不是漏斗，不要混用。

### 手工取用

不需要脚本时，也可以直接解压 npm 包：

```powershell
npm pack @fluentui/svg-icons@1.1.347 --registry=https://registry.npmmirror.com
tar -xzf fluentui-svg-icons-1.1.347.tgz
# 图标在 package/icons/*.svg
```

把对应 SVG 的 `<path d="...">` 内联到
`ui-react/src/components/icons.tsx`。原文件是 `fill="#212121"`，
内联时统一用 `fill="currentColor"`，让图标跟随主题和选中态颜色。
