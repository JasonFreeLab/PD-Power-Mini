// windres 的“预处理器”替身。
//
// 本机的 GNU 工具链只带 gcc 驱动、没有 cc1，windres 默认 `gcc -E` 会失败。
// 我们的 app.rc 不含 #include / #define，预处理本质就是“原样输出”，
// 所以这个程序找到输入文件、把内容打到 stdout 即可。
use std::io::{Read, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut input: Option<String> = None;
    for a in &args {
        if a.starts_with('-') || a.starts_with('/') {
            continue;
        }
        if std::path::Path::new(a).is_file() {
            input = Some(a.clone());
        }
    }
    let mut buf = Vec::new();
    match input {
        Some(p) => {
            if let Ok(mut f) = std::fs::File::open(&p) {
                let _ = f.read_to_end(&mut buf);
            }
        }
        None => {
            let _ = std::io::stdin().read_to_end(&mut buf);
        }
    }
    let _ = std::io::stdout().write_all(&buf);
}
