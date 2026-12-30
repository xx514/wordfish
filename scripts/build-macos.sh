#!/usr/bin/env bash
# macOS 发行包构建
# 依赖：Xcode Command Line Tools + Rust stable + Node.js
# 用法：bash scripts/build-macos.sh
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo '[1/2] 校验工具链...'
cargo --version
node --version

echo '[2/2] 构建 .app / .dmg...'
npx --yes @tauri-apps/cli build

echo '构建完成，产物位于 src-tauri/target/release/bundle/macos'
