# 编译新版窗口和后台服务，并装到指定目录（默认是仓库里的 dist\app，可用 -Install 指定）。
# 需要 Rust（MSVC 工具链）和 Windows SDK；中间文件放在系统的本地数据目录，不占项目文件夹。
param([string]$Install = (Join-Path $PSScriptRoot 'dist\app'))
$ErrorActionPreference = 'Stop'
$source = $PSScriptRoot
$Install = [System.IO.Path]::GetFullPath($Install)

$running = Get-Process -Name 'WhalePod', 'DeepSeek Harness', 'dsh-guard' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($Install, [StringComparison]::OrdinalIgnoreCase) }
if ($running) { throw '程序正在运行，请先退出再编译。' }

if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'WhalePod\build' }
Push-Location $source
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw '编译失败，原来的程序没有改动。' }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force (Join-Path $Install 'core') | Out-Null
Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'release\harness-window.exe') (Join-Path $Install 'WhalePod.exe') -Force
Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'release\dsh-guard.exe') (Join-Path $Install 'core\dsh-guard.exe') -Force
Write-Host "已安装到 $Install"
