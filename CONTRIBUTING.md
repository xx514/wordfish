# 参与 WordFish 开发

感谢你的关注与贡献！WordFish 是一个纯本地的 Tauri v2 背词工具，欢迎 Issue、文档改进与 Pull Request。

## 开发环境

- Rust stable（Windows 需 Visual Studio Build Tools，macOS 需 Xcode Command Line Tools）
- Node.js + `@tauri-apps/cli`（仅用于 `tauri dev` / `tauri build`）
- Windows 需 WebView2 Runtime

```bash
cd src-tauri && cargo test
cd .. && npx tauri dev
```

前端位于 `dist/`，为零依赖静态 HTML/CSS/JS，无需 npm 安装或打包；修改后刷新窗口即可看到效果。

## 主要约定

- **本地优先**：不引入服务端、账号、遥测或网络上传逻辑。
- **输入边界**：只注册系统快捷键组合，不在 `document`/`window` 上监听全局字符输入。
- **兼容既有数据**：SQLite 表 `groups`、`words`、`config`、`answer_records` 与已有字段保持兼容，新增字段使用 `ALTER TABLE ... DEFAULT` 补齐，不迁移或删除用户数据。
- **界面术语**：统一使用「词库」，不出现「分组 / 未分类」等历史叫法。
- **界面风格**：深色工具风（`#151a21` 背景、`#1d242d` 卡片、`#52cfa0` 主色、`#e07c84` 危险色），扁平细边框，不做毛玻璃与鼠标穿透。

## 提交词库数据

内置词库放在 `data/`，使用 UTF-8（可带 BOM）CSV，表头为：

```csv
question,answer,note,phonetic
```

新增内置词库时请同时更新 `src-tauri/src/db.rs` 中的 `import_builtin_library` 与 `README.md` 的数据表，并确保 `cargo test` 中的内置词库测试通过。

## Pull Request 检查清单

- [ ] `cd src-tauri && cargo test` 全部通过且无新增警告
- [ ] `node --check dist/manager.js && node --check dist/bar.js` 通过
- [ ] 新增或修改的用户可见文案中无占位名、无「分组 / 未分类」叫法
- [ ] 涉及数据库结构变更时，确认旧库可正常打开且数据不丢失
- [ ] 更新 `CHANGELOG.md`（如属于用户可见变更）

## 许可证

提交即表示你的贡献以 [MIT License](LICENSE) 发布。
