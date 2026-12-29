#!/usr/bin/env bash
# 首次编译引导（Linux / WSL）：安装 Rust（如缺失）并检查构建依赖。
#
# 仓库里不放任何二进制；这里只保留官方安装脚本的地址。
set -euo pipefail

need_cmd() { command -v "$1" >/dev/null 2>&1; }

if ! (need_cmd cargo && need_cmd rustc); then
    echo "[i] 未找到 cargo/rustc，从官方脚本安装 rustup（链接：https://sh.rustup.rs）"
    if ! need_cmd curl; then
        echo "[X] 缺少 curl，请先安装：sudo apt-get install -y curl"
        exit 1
    fi
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable
    # 让当前 shell 立即可用
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
    if ! need_cmd cargo; then
        echo "[X] 安装失败，请手动执行："
        echo "    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
        exit 1
    fi
fi
echo "[ok] rust 已就绪: $(rustc -V)"

missing=0
if ! need_cmd cc; then
    echo "[X] 缺少 C 编译器（cc），libudev/serialport 链接需要它"
    missing=1
fi
if ! need_cmd pkg-config; then
    echo "[X] 缺少 pkg-config"
    missing=1
elif ! pkg-config --exists libudev; then
    echo "[X] 缺少 libudev 开发包（serialport 需要）"
    missing=1
fi
if [ "$missing" = 1 ]; then
    cat <<'EOF'
[i] Debian / Ubuntu / WSL 可一次安装：
    sudo apt-get update
    sudo apt-get install -y build-essential pkg-config libudev-dev \
      libx11-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
      libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
      fonts-wqy-microhei curl
EOF
    exit 1
fi

if ! need_cmd zenity && [ ! -x /usr/libexec/xdg-desktop-portal ] && [ ! -x /usr/lib/xdg-desktop-portal ]; then
    echo "[i] 未检测到 xdg-desktop-portal / zenity：原生文件对话框不可用，"
    echo "    应用会改用默认目录导出 CSV，并支持在升级页输入路径或拖放 .fpk。"
fi
echo "[ok] Linux 构建依赖就绪"
