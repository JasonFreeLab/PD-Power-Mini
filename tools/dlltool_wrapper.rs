// rustc 调 dlltool 时会传 `--temp-prefix kernel32.dll:` —— 冒号在 Windows 上是非法
// 文件名字符，dlltool 生成的临时文件读不回来（raw-dylib 在 windows-gnu 上就断在这）。
//
// 这个包装器把该参数剥掉，再转发给真正能用的 dlltool。真实 dlltool 的路径：
//   1) 环境变量 PDPM_DLLTOOL_REAL
//   2) 默认值（本机构建环境的 binutils 目录）
//   3) 同目录下的 dlltool-real.exe
use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_REAL: &str = r"D:\my_projects\PD-Power-Mini\tools\mingw64-bin\dlltool.exe";

fn main() {
    let src: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<String> = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if src[i] == "--temp-prefix" {
            i += 2;
            continue;
        }
        args.push(src[i].clone());
        i += 1;
    }

    let me = std::env::current_exe().expect("current_exe");
    let real: PathBuf = std::env::var("PDPM_DLLTOOL_REAL")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let d = PathBuf::from(DEFAULT_REAL);
            if d.exists() {
                d
            } else {
                me.with_file_name("dlltool-real.exe")
            }
        });

    let mut cmd = Command::new(&real);
    if let Some(dir) = real.parent() {
        cmd.current_dir(Path::new(dir));
    }
    match cmd.args(&args).status() {
        Ok(st) => std::process::exit(st.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("dlltool wrapper: cannot run {:?}: {}", real, e);
            std::process::exit(1);
        }
    }
}
