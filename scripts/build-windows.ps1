# Windows 发行包构建
# 依赖：Rust stable + VS Build Tools + Node.js + WebView2 Runtime
# 用法：powershell -ExecutionPolicy Bypass -File scripts/build-windows.ps1

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $root

Write-Host '[1/2] 校验工具链...'
cargo --version
node --version

Write-Host '[2/2] 构建 NSIS 安装包...'
npx --yes @tauri-apps/cli build --bundles nsis

Write-Host '构建完成，产物位于 src-tauri\target\release\bundle\nsis'
