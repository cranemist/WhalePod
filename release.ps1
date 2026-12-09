# 打出两个发布文件：安装程序和免安装 zip，都放在 dist\ 里。
# 用法：.\release.ps1            版本号从 Cargo.toml 读
#       .\release.ps1 -Version 2.3.0
param([string]$Version = '')
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$dist = Join-Path $root 'dist'

if (-not $Version) {
    $line = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw '读不到 Cargo.toml 里的版本号' }
    $Version = $line.Matches[0].Groups[1].Value
}

$running = Get-Process -Name 'WhalePod', 'DeepSeek Harness', 'dsh-guard', 'whalepod-setup' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) }
if ($running) { throw '有程序正在从这个目录运行，请先退出。' }

if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'WhalePod\build' }
$env:CARGO_NET_OFFLINE = 'true'
$target = Join-Path $env:CARGO_TARGET_DIR 'release'

# 去掉程序里的本机路径，发布出去看不到用户名和目录
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$sysroot = (& rustc --print sysroot).Trim()
$flags = @(
    '-C', 'target-feature=+crt-static',
    '-C', 'link-arg=/PDBALTPATH:%_PDB%',
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$sysroot=rust",
    "--remap-path-prefix=$root=whalepod"
)
$config = 'target.x86_64-pc-windows-msvc.rustflags=' + (ConvertTo-Json $flags -Compress)

Push-Location $root
try {
    cargo --config $config build --release --bin harness-window --bin dsh-guard
    if ($LASTEXITCODE -ne 0) { throw '编译失败' }
} finally {
    Pop-Location
}

$window = Join-Path $target 'harness-window.exe'
$guard = Join-Path $target 'dsh-guard.exe'
if (-not (Test-Path $window) -or -not (Test-Path $guard)) { throw '找不到编译出来的程序' }

# 安装程序把两个程序嵌进去
$env:WHALEPOD_WINDOW_EXE = $window
$env:WHALEPOD_GUARD_EXE = $guard
Push-Location $root
try {
    cargo --config $config build --release --bin whalepod-setup
    if ($LASTEXITCODE -ne 0) { throw '安装程序编译失败' }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force $dist | Out-Null
$setup = Join-Path $target 'whalepod-setup.exe'
$setupOut = Join-Path $dist "WhalePod-$Version-setup.exe"
Copy-Item $setup $setupOut -Force

# 免安装 zip：只有程序本身
$stage = Join-Path $dist 'stage'
if (Test-Path $stage) { [System.IO.Directory]::Delete($stage, $true) }
New-Item -ItemType Directory -Force (Join-Path $stage 'WhalePod\core') | Out-Null
Copy-Item $window (Join-Path $stage 'WhalePod\WhalePod.exe')
Copy-Item $guard (Join-Path $stage 'WhalePod\core\dsh-guard.exe')
$zip = Join-Path $dist "WhalePod-$Version-win-x64.zip"
if (Test-Path $zip) { [System.IO.File]::Delete($zip) }
Compress-Archive -Path (Join-Path $stage 'WhalePod') -DestinationPath $zip
[System.IO.Directory]::Delete($stage, $true)

# 发布前检查：程序字节里不能有本机用户名或项目路径
function Find-Text([string]$file, [string]$needle) {
    $bytes = [System.IO.File]::ReadAllBytes($file)
    $ascii = [System.Text.Encoding]::ASCII.GetString($bytes)
    $utf16 = [System.Text.Encoding]::Unicode.GetString($bytes)
    return ($ascii.Contains($needle) -or $utf16.Contains($needle))
}
$leaks = @()
foreach ($file in @($setupOut, $zip, $window, $guard)) {
    foreach ($needle in @('Administrator', 'gz\GZ', 'gz/GZ')) {
        if (Find-Text $file $needle) { $leaks += "$file 里有 $needle" }
    }
}
if ($leaks) { throw ("发布文件里还有本机路径：`n" + ($leaks -join "`n")) }

Get-ChildItem $dist | Where-Object { -not $_.PSIsContainer } |
    Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } |
    Format-Table -AutoSize
Write-Host "版本 $Version，输出在 $dist"
