# WordFish

![WordFish](assets/wordfish-icon.png)

一款基于 **Tauri v2 + Rust + SQLite** 的本地背词工具，支持 Windows / macOS。无服务端、无账号、不上传任何数据；常驻系统托盘，通过快捷键唤起贴屏幕底部的细长答题条，随时背几个单词。

- 应用标识：`com.wordfish.app`
- 版本：`1.0.0`
- 许可证：[MIT](LICENSE)

---

## 功能特性

### 托盘与底部答题条
- 启动后打开管理窗口；点击窗口 `×` 仅隐藏到托盘，右键托盘「退出程序」才会真正退出。托盘常驻时再次双击 exe 会唤出已有实例。
- 贴底 68px 实色答题条，无标题栏、无毛玻璃、无鼠标穿透；唤起后自动聚焦输入框，点击整条答题条即可输入。
- 五个可自定义的系统快捷键组合，互不冲突；应用不注册全局键盘字符钩子，只在答题窗口聚焦时接收输入。
- 托盘菜单提供打开管理窗口、继续练习、老板键隐藏、暂停 / 继续练习、导出备份、重置学习记录、退出程序。

### 练习模式
- **背诵**：从所选范围中随机抽取未掌握词，默认 10 个，在底部答题条浏览单词、音标与释义，支持上/下一个与完成后快捷进入默写。
- **默写**：随机抽取未掌握词，不限量循环，输入答案回车提交；空回车不切题，提交后展示正误与标准答案，支持回车 / 点击或 2 秒动画后进入下一题。
- **练习范围**：全部词库 / 按词库 / 错题。错题定义为答错过且尚未掌握的词；答对后自动移出未掌握池与错题池。范围内全掌握后回退全量随机复习，错题范围不回退。
- **暂停 / 继续**：暂停时所有窗口从桌面消失，但保留当前会话与进度，恢复后继续原题。

### 词库与内置数据
- 支持 CSV 导入（UTF-8 含 BOM / GBK），列：`question,answer,note,phonetic`（`note`、`phonetic` 可选，兼容中文表头 `题干`、`标准答案`、`备注`、`音标`、`美音`）。
- 导入时填写词库名称：同名词库追加并跳过重复题干，新名称自动创建词库；校验失败不会生成空词库。
- 内置四 / 六级初始化词库，可一键导入，也可直接作为 CSV 素材使用：

| 文件 | 词库名 | 词条数 | 含音标 |
| --- | --- | ---: | ---: |
| [`data/cet4.csv`](data/cet4.csv) | `CET4_四级` | 7,354 | 7,234 |
| [`data/cet6.csv`](data/cet6.csv) | `CET6_六级` | 5,559 | 5,486 |
| [`data/sample.csv`](data/sample.csv) | 示例模板 | 8 | 8 |

- 词库列表展示词条数量、掌握进度百分比与创建时间；详情弹窗支持每页 20 条分页、搜索（题干 / 答案 / 音标）与掌握状态筛选；支持重命名与删除。

### 统计与数据管理
- 统计页展示今日做题数、累计答题量、掌握率、错题数量、已背诵词条与错题列表。
- 支持导出 JSON 备份与重置学习记录（清空答题流水与错误次数，保留词库与词条）。

---

## 快捷键

| 功能 | Windows | macOS |
| --- | --- | --- |
| 继续练习 / 唤起答题条 | `Ctrl+Shift+M` | `Cmd+Shift+M` |
| 老板键（立刻隐藏） | `Ctrl+Shift+K` | `Cmd+Shift+K` |
| 开始背诵（默认 10 个） | `Ctrl+Alt+R` | `Cmd+Alt+R` |
| 开始默写（不限量） | `Ctrl+Alt+D` | `Cmd+Alt+D` |
| 暂停 / 继续当前练习 | `Ctrl+Alt+P` | `Cmd+Alt+P` |

可在「设置」中修改并保存，五个组合键互斥校验。

---

## 快速开始：从源码到可运行的软件

只需 **2 条命令**，不需要 Node.js，也不需要打包安装程序。

### 第 1 步：安装编译环境

| 系统 | 需要安装 |
| --- | --- |
| Windows | [Rust](https://rustup.rs/) + [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)（安装时勾选「使用 C++ 的桌面开发」）。Win10/11 已自带 WebView2 Runtime。 |
| macOS | [Rust](https://rustup.rs/) + Xcode Command Line Tools（终端执行 `xcode-select --install`）。 |

### 第 2 步：构建可执行文件

在项目根目录打开终端，执行：

```bash
cd src-tauri
cargo build --release
```

首次构建会下载并编译依赖，约 3～5 分钟；看到 `Finished ... release profile` 即成功（产物约 9 MB）。

### 第 3 步：启动软件

- **Windows**：双击 `src-tauri\target\release\wordfish.exe`
- **macOS**：在 `src-tauri` 目录执行 `./target/release/wordfish`

启动后会打开管理窗口 → 点「词库」→「一键初始化内置词库」导入四/六级单词，之后按 `Ctrl+Shift+M`（macOS 为 `Cmd+Shift+M`）即可随时唤起底部答题条。

---

### 可选：生成安装程序

如果需要带开始菜单快捷方式的安装包，先额外安装 **Node.js**，再在项目根目录执行：

**Windows（NSIS `.exe` 安装包）**

```bash
powershell -ExecutionPolicy Bypass -File scripts/build-windows.ps1
```

产物在 `src-tauri\target\release\bundle\nsis`。

**macOS（`.app` / `.dmg`）**

```bash
bash scripts/build-macos.sh
```

产物在 `src-tauri/target/release/bundle/macos`。

### 开发者命令

```bash
cd src-tauri && cargo test --locked   # 单元测试
npm install -g @tauri-apps/cli && npx tauri dev   # 开发模式（需 Node.js）
python scripts/gen_icons.py           # 更换 assets/wordfish-icon.png 后重生成图标（需 Pillow）
```

前端为零依赖静态 HTML / CSS / JS，位于 `dist/`，已随仓库提供，无需 `npm install` 或前端构建步骤。Debug 构建产物较大，开发编译后建议定期清理 `src-tauri/target/`。

---

## CSV 格式

```csv
question,answer,note,phonetic
abandon,放弃,v.,ə'bændən
```

- `question`：题干（背诵时展示的释义 / 提示），`answer`：标准答案（默写时输入的单词）。
- 导入按 `question` 去重；空行与重复题干自动跳过。
- 管理页「词库」可下载 8 条示例模板，或通过文件选择器导入本地 CSV。

---

## 本地数据

所有词库、配置和学习记录保存在本机 SQLite 数据库，默认位于系统应用数据目录，与源码目录完全分离：

- Windows：`%APPDATA%\com.wordfish.app\vocab.sqlite`
- macOS：`~/Library/Application Support/com.wordfish.app/vocab.sqlite`

这样更新代码（`git pull`、覆盖解压、换目录运行）都不会影响或覆盖学习数据。

在管理页「设置 → 数据存储」中可自定义数据库目录或恢复默认，切换时会自动完整迁移现有词库与答题记录。

主要表结构：

```sql
groups(id, name, created_at)
words(id, group_id, question, answer, note, phonetic, error_count, last_answer_time)
config(key, value)
answer_records(id, word_id, is_correct, created_at)
```

至少一次正确作答即视为该词已掌握；词库掌握进度 = 已掌握词数 / 总词数。

---

## 目录结构

```text
assets/            图标源文件
data/              内置 CET-4 / CET-6 与示例 CSV 词库
dist/              零依赖静态前端（管理窗口 + 底部答题条）
scripts/           构建与图标生成脚本
src-tauri/         Tauri v2 应用（Rust 后端、配置、图标）
  src/
    commands.rs    Tauri 命令与练习会话
    db.rs          SQLite 初始化、查询、CSV 导入与统计
    lib.rs         应用装配、快捷键与窗口事件
    main.rs        程序入口
    models.rs      数据模型
    setup.rs       托盘与窗口位置
```

---

## 参与贡献

欢迎提交 Issue 与 Pull Request，详见 [CONTRIBUTING.md](CONTRIBUTING.md)。版本变更见 [CHANGELOG.md](CHANGELOG.md)。

## 联系作者

- 邮箱：`word_fish@163.com`
- 抖音号：`821452583`

## 许可证

[MIT © 2026 WordFish Contributors](LICENSE)
