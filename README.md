# yl-ime

不依赖任何桌面的 Wayland 中文输入法，**全自研 Rust** 实现。
对外只使用两个标准协议——`input-method-unstable-v2` 与 `virtual-keyboard-unstable-v1`，
因此不需要 X11，不需要 fcitx5 / ibus，也不需要任何合成器私有接口。

- **协议即接口**：实现了 input-method-v2 的合成器（niri / sway / KWin …）都能直接跑
- **零外部运行时**：只有 Rust crate，不拉 GTK / Qt / cairo / skia
- **词库编译期嵌入**：37 万条词条随二进制走，启动不做任何 IO
- **自绘候选窗**：预乘 ARGB8888 位图直接进 `wl_shm`，圆角面板与 Win11 同款排版
- **改完即生效**：右键状态栏图标弹出抽屉式外观设置，点一下就落盘，没有「完成」按钮
- **纯逻辑可测**：`yl-ime-engine` 不碰 IO 与系统状态，不依赖图形环境就能跑单测

> 状态：**开发中，可用**。已在 niri + `yl-bar` 下日常使用。

## 组成

| crate | 作用 |
| --- | --- |
| `yl-ime-proto` | `input-method-v2` / `virtual-keyboard-v1` / `layer-shell` 的绑定。协议 XML 直接 vendor 进仓库，编译期用 `wayland-scanner` 生成，不依赖系统里的协议包 |
| `yl-ime-engine` | 拼音引擎：音节切分、词库前缀树、打分排序。纯计算，无 IO |
| `yl-ime-ui` | 候选窗与设置浮层的绘制：内存位图、圆角面板、字形光栅与缓存 |
| `yl-ime-wayland` | 前端：抓键盘、消费按键、回灌虚拟键盘、候选窗表面、抽屉动效、与状态栏的 IPC |
| `yl-ime`（bin） | 入口：连上合成器后把一切交给 `yl-ime-wayland` |

## 环境要求

- Linux + Wayland 会话，合成器需实现 `input-method-unstable-v2` 与 `virtual-keyboard-unstable-v1`
- Rust stable（1.75+）
- 一款中文字体：按顺序找 Source Han Sans / Noto Sans CJK / 文泉驿微米黑 / Adwaita / DejaVu，
  都不满意就用 `YL_IME_FONT=/path/to/font.otf` 指定
- 可选：`yl-niri` 的 `yl-bar`，提供状态栏输入法图标与外观设置入口

## 构建与安装

```bash
git clone https://github.com/yuliyl/yl-ime.git
cd yl-ime
cargo build --release
install -m755 target/release/yl-ime ~/.local/bin/
```

> 注意：不要用 `cargo build --release -p yl-ime-wayland`。那只编译库，
> **不会重链 `yl-ime` 这个二进制**，装进去的还是上一次的旧程序。
> 改了前端代码请用不带 `-p` 的 `cargo build --release`。

## 启动

常驻一个实例即可。手工启动就是：

```bash
yl-ime
```

由 `yl-niri` 接管时不用手写，`yl render` 会在 `niri.kdl` 里生成一条带重启循环的
`spawn-at-startup`：进程退出就自己回来，stderr 落到
`~/.local/state/yl-niri/logs/yl-ime.log`，并且先用 `pgrep` 挡掉重复实例——
输入法位置只有一个，起第二个会被合成器告知「不可用」然后退出。

## 使用

组字时按键由输入法吃掉，其余按键原样回灌给应用。

| 按键 | 组字中 | 未组字 |
| --- | --- | --- |
| `1`–`7` | 选当前页第 n 个候选并上屏 | 数字原样交给应用 |
| `←` `↑` / `→` `↓` | 前后移动选中候选 | 放行 |
| `-` `_` / `=` `+` `[` `]`、`PageUp` / `PageDown` | 翻页（最多 6 页） | 放行，且保持半角 |
| `空格` / `回车` | 上屏当前候选 | 放行 |
| `Esc` | 清空组字 | 放行 |
| `退格` | 删掉一个字母 | 放行 |
| 单击 `Shift`（未参与组合） | 切换中英文 | 切换中英文 |
| `Caps Lock` 锁着期间 | 先把候选上屏，然后一个键都不吃 | 一个键都不吃，一律大写英文 |
| 带 `Ctrl` / `Alt` / `Super` 的组合键 | 先把候选上屏，再放行 | 放行 |

大写锁定优先于中文模式：`Caps Lock` 亮着时输入法不组字，按键全部回灌给应用，
于是中文状态下打出来的也是大写英文；把 `Caps Lock` 按灭就回到原来的中英文状态。

候选窗排版是 `│1.候选 2.候选 … │ ◀ ▶`：最前面一条强调竖线贴着左边框撑满，
尾部一条细分隔线跟一对实心三角箭头，到头的方向灰掉。一页 7 个候选，
窗宽跟着这一页的候选长度走，不截断也不设上限。

组字串（拼音）**不画在候选窗里**，而是通过 `set_preedit_string` 交给应用，
由应用画在光标处的文本流里，和 Win11 的行为一致。报光标时 `cursor_begin` 与
`cursor_end` 都填组字串的字节长度——协议里这两个参数是一段区间，两端相等才是
一个插入点；填成 `0..长度` 等于把整串标成选区，应用会把竖条画在串首，看起来
就像「文字排在光标后面」。这一点与 `fcitx5` 的 `waylandimserverv2.cpp` 一致。

中文模式下半角标点自动转全角（`，` `。` `；` 等），引号成对记开闭；
字母与数字不转换——数字在组字时是选词键，不组字时也不该变成全角数字。

## 外观设置

右键状态栏上的输入法图标弹出设置浮层，**再右键一次收起**；收场动画播到一半时
再点一次会原路折返。这套开关语义和抽屉动效与 `yl-niri` 的托盘菜单完全一致
（临界阻尼弹簧，沿滑动轴平移，退场播完才销毁表面）。

浮层里四样可调：

- **底色**：6 个色板，点一下立刻换
- **候选色**：6 个色板，第 1 格跟随底色按亮度自动推导（颜色随底色变），其余为固定色
- **不透明度**：滑杆，按住拖动实时生效
- **字号**：滑杆，14–40 px

浮层本身就用当前底色画，所以调的时候看到的就是候选窗未来的样子。文字、序号、
选中块、滑杆轨道的颜色按底色亮度自动反算——换浅底自动转深色字，换深底自动转白字；
选中块上的文字始终按选中块自身亮度反算，自定义颜色也保证可读。

没有「完成」按钮：点色板、拖动松手、指针离开浮层，各落一次盘，改完即生效。

## 与状态栏的约定

输入法与状态栏只交换两样东西，全都是「写完就走、谁也不等谁」——
输入法卡住也不会把状态栏冻住。

`$XDG_RUNTIME_DIR/yl-ime.sock` 收一行纯文本指令：

```text
toggle                切换中英文
menu <x> <y> <edge>   弹出 / 收起外观设置浮层
state                 回报当前状态（状态栏刚起来时对表用）
```

`menu` 的两个坐标不是屏幕绝对位置，而是「贴着 `edge` 那条边、离它多远」：
状态栏知道自己的图标离哪条边，却未必知道屏幕有多大（竖条只知道屏高），
让输入法用自己的 output 尺寸换算成绝对位置，两边都不用猜。

`$XDG_RUNTIME_DIR/yl-ime.state` 里是当前模式，内容为 `chinese` 或 `english`。

## 文件位置

| 路径 | 内容 |
| --- | --- |
| `~/.config/yl-ime/theme.toml` | 外观配置：`background` / `accent` / `opacity` / `font_px` |
| `$XDG_RUNTIME_DIR/yl-ime.sock` | 状态栏指令通道 |
| `$XDG_RUNTIME_DIR/yl-ime.state` | 当前中英文状态 |

`theme.toml` 只存用户在浮层里改过的四项，读不动或写坏一律退回默认主题——
外观设置不该成为输入法起不来的理由。`accent` 留空表示选中块底色跟随面板底色自动推导。

## 仓库结构

```
yl-ime/
├── Cargo.toml              # workspace 根，4 个 crate + 1 个二进制
├── src/main.rs             # 入口：连接合成器后交给 yl-ime-wayland
├── crates/
│   ├── yl-ime-proto/       # 协议绑定（XML 内置，编译期生成）
│   ├── yl-ime-engine/      # 纯逻辑：切分、词库、排序
│   │   └── data/dict.txt   # 词库：词 <TAB> 音节 <TAB> 词频，编译期嵌入
│   ├── yl-ime-ui/          # 位图、字体、候选窗、设置浮层
│   └── yl-ime-wayland/     # 键盘抓取、按键消费、表面、抽屉、IPC
└── README.md
```

## 工作链路

```text
zwp_input_method_keyboard_grab_v2  ──key──▶ 引擎 / 放行
                                           │
      ┌────────────────────────────────────┤
      ▼                                    ▼
zwp_virtual_keyboard_v1              zwp_input_method_v2
（没消费掉的按键原样回灌）            （preedit / commit_string 上屏）
                                           │
                                           ▼
                                  zwp_input_popup_surface_v2
                                  （候选窗，位置由合成器决定）
```

候选窗的坐标由合成器按光标位置下发，所以输入法自己不需要知道屏幕布局；
设置浮层反过来——它钉在状态栏下方、跟光标无关，因此走 `layer-shell` 的
overlay 层，用自己的 output 尺寸算位置再夹回屏幕内。

## 开发

```bash
cargo test -p yl-ime-engine             # 纯逻辑单测，不需要图形环境
cargo clippy --workspace --all-targets
cargo test --workspace
cargo build --release                   # 注意：不要加 -p，否则 bin 不重链
```

排查日志默认关闭，`YL_IME_DEBUG=1 yl-ime` 打开。

分层约定：`yl-ime-engine` 不允许出现 IO 与系统调用；`yl-ime-proto` 只负责生成绑定；
`yl-ime-ui` 只输出位图、不碰 Wayland；系统交互全部收在 `yl-ime-wayland`。
运行时目标只有 Linux + Wayland。

## 许可

GNU General Public License v3.0，全文见 [LICENSE](LICENSE)。
