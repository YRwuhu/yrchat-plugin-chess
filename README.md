# YRChat 国际象棋插件

一个 YRChat 外部插件：与当前角色本人对弈国际象棋。走子、建议与临场吐槽全部交给所选
的大模型决定，规则判定由沙盒中的 Rust/WASM 核心负责。网页 UI 位于仓库根目录，
游戏核心位于 `src-plugin/`。

## 设计

- **决策全交给 LLM。** 插件不内置棋力引擎。轮到 AI 走子时，核心把局面（FEN、ASCII
  棋盘、合法着法列表）交给模型，由模型在合法着法中挑选一步，并附一句角色化台词。
  核心只负责校验：模型给出的走法必须出现在合法着法列表里，否则不会落子。
- **规则确定且安全。** 合法性、将军、将死/逼和、升变、王车易位、吃过路兵、
  SAN/UCI 序列化与悔棋都由 [`cozy-chess`](https://crates.io/crates/cozy-chess)
  （MIT）在 `wasm32-wasip2` 沙盒中完成，受宿主的 fuel 与内存限制。
- **角色一体化。** 通过宿主 `character_context` 读取角色名与立绘，走子后按表情切换
  立绘，并把台词通过 `dialog_message` 播报到对话窗口。

## 需求

- Node.js 18 或更高
- pnpm 11
- 已添加 `wasm32-wasip2` 目标的 Rust stable

```powershell
rustup target add wasm32-wasip2
pnpm install
```

## 开发

`pnpm dev` 启动浏览器预览，使用 `src/preview_engine.ts` 内的本地规则与随机走子，
无需 YRChat 即可试玩界面。`pnpm check` 会做 TypeScript 类型检查并运行 Rust 核心
的单元测试。

## 打包

```powershell
pnpm build
```

构建会编译 UI、把 Rust 核心编译为 WIT 组件并生成
`dist/dev.yrchat.chess-<version>.yrplugin`。在 YRChat 的游戏设置页安装该文件即可。

## 棋子素材

棋子采用 Cburnett 的国际象棋 SVG 套件（Wikimedia Commons），
许可为 CC BY-SA 3.0。文件见 `src/assets/Chess_*.svg`。
