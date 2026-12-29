# 首次编译引导：检查 PATH / tools 里有没有 GNU 工具链，没有就下载。
#
# 设计取舍：binutils 体积 20 MB 且是 Windows 专用，不放进 git；
# 仓库只保留下载地址，谁需要谁拉一次（拉完缓存在 tools\mingw64-bin）。

param(
    [switch]$Quiet
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot          # 项目根
$dest = Join-Path $root 'tools\mingw64-bin'
$mirror = 'https://mirrors.tuna.tsinghua.edu.cn/msys2/mingw/mingw64/'

# 需要在 PATH 里的四个工具（windres 用来嵌图标，其余给链接器/dlltool 用）
$need = @('as.exe', 'ld.exe', 'windres.exe', 'dlltool.exe')

function Say($msg) { if (-not $Quiet) { Write-Host $msg } }

function Test-Toolchain {
    param([string]$dir)
    foreach ($n in $need) {
        if (-not (Test-Path (Join-Path $dir $n))) { return $false }
    }
    return $true
}

# 1) 已经装好就直接返回
if (Test-Toolchain $dest) {
    Say "[ok] binutils 已就绪：$dest"
    exit 0
}

# 2) PATH 里能找到也可以（用户自己装了 MSYS2）
$onPath = $true
foreach ($n in $need) {
    if (-not (Get-Command $n -ErrorAction SilentlyContinue)) { $onPath = $false; break }
}
if ($onPath) {
    Say "[ok] PATH 中已有 GNU 工具链，跳过下载"
    exit 0
}

# 3) 下载（版本号写死在这里，换版本时只改这一行）
$pkgs = @(
    'mingw-w64-x86_64-binutils-2.47-5-any.pkg.tar.zst'
)
Say "[i] 未找到工具链，从清华镜像下载 binutils…"
New-Item -ItemType Directory -Force $dest | Out-Null
$tmp = Join-Path $env:TEMP 'pdpm-tools'
New-Item -ItemType Directory -Force $tmp | Out-Null

foreach ($p in $pkgs) {
    $url = $mirror + $p
    $out = Join-Path $tmp $p
    Say "    GET $url"
    try {
        Invoke-WebRequest -Uri $url -OutFile $out -UseBasicParsing -TimeoutSec 180
    } catch {
        Write-Host "[X] 下载失败：$url"
        Write-Host "    可手动下载后解压到 tools\mingw64-bin："
        Write-Host "    https://github.com/msys2/MSYS2-packages / 任意 MSYS2 镜像的 mingw64 包"
        exit 1
    }
    # bsdtar 支持 zstd，直接把 mingw64/bin/* 抽到 tools\mingw64-bin
    & tar --zstd -xf $out -C $tmp
    $binSrc = Join-Path $tmp 'mingw64\bin'
    if (Test-Path $binSrc) {
        Copy-Item (Join-Path $binSrc '*') $dest -Force -Recurse
    }
}

if (Test-Toolchain $dest) {
    Say "[ok] 工具链下载完成：$dest"
    exit 0
}

Write-Host "[X] 工具链仍不完整，请检查 $dest"
Write-Host "    依赖 DLL（libintl-8 / libiconv-2 / libz-1 / libzstd）同属 mingw64 包，"
Write-Host "    可从同一镜像的 gettext / libiconv / zlib / zstd 包中取 bin 目录。"
exit 1
