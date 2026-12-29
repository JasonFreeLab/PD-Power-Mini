//! 把图标与版本信息编译进 exe（Windows PE 资源）。
//!
//! 用 windres（GNU 工具链自带）而不是 rc.exe：这台机器没装 Windows SDK。
//! windres 默认拿 `gcc -E` 做预处理，而本机 GNU 工具链没有 cc1，所以这里指定
//! 一个极小的替身 `rcpp.exe`（工具在 tools/rcpp.rs）——.rc 本来就没有宏和头文件。
//! 找不到工具时只告警，不影响功能。

use std::path::{Path, PathBuf};
use std::process::Command;

fn find(exe: &str, env_key: &str, dir: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var(env_key) {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let candidate = dir.join(exe);
    if candidate.is_file() {
        return Some(candidate);
    }
    Some(PathBuf::from(exe))
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("app_res.o");

    // binutils 可能放在项目内（tools/mingw64-bin），也可能放在工作区一级
    let mut tool_dirs = vec![manifest.join("tools").join("mingw64-bin")];
    tool_dirs.push(manifest.join("..").join("tools").join("mingw64-bin"));
    let tools = tool_dirs
        .iter()
        .find(|d| d.join("windres.exe").is_file())
        .cloned()
        .unwrap_or_else(|| tool_dirs[0].clone());
    let Some(windres) = find("windres.exe", "WINDRES", &tools) else {
        println!("cargo:warning=windres 不可用，exe 图标未嵌入");
        return;
    };
    let rcpp = find("rcpp.exe", "RCPP", &tools);

    let mut cmd = Command::new(&windres);
    cmd.current_dir(&manifest)
        .args(["-I", "assets", "-i", "assets/app.rc", "-O", "coff", "-o"])
        .arg(&out);
    if let Some(pp) = &rcpp {
        cmd.arg(format!("--preprocessor={}", pp.display()));
    }

    match cmd.status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", out.display()),
        _ => println!("cargo:warning=windres 编译资源失败，exe 图标未嵌入"),
    }
}
