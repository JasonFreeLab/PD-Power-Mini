//! 在线固件目录：用系统自带的 curl 取 JSON / 下载 .fpk（Windows / Linux 同名命令），
//! 避免引入需要 C 编译器的 HTTP 依赖。

use std::process::Command;

pub const BASE: &str = "https://tools.weactstudio.com/FirmwareUpdater/";
const CATALOG: &str = "firmware/index.json";

#[derive(Debug, Clone, Default)]
pub struct CatFw {
    pub file: String,
    pub version: String,
    pub size: u32,
    pub notes: String,
    pub latest: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CatDev {
    pub model: String,
    pub user_string: String,
    pub firmware: Vec<CatFw>,
}

pub enum Msg {
    Catalog(Result<Vec<CatDev>, String>),
    Package(Result<Vec<u8>, String>),
}

fn curl(url: &str) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "-L", "--max-time", "30", url]);
    // GUI 程序起控制台程序不抑制就会弹黑窗（CREATE_NO_WINDOW）
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

/// 拉目录（阻塞，调用方放到后台线程）。
pub fn fetch() -> Result<Vec<CatDev>, String> {
    let raw = curl(&format!("{}{}", BASE, CATALOG))?;
    let json: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|e| format!("catalog: {e}"))?;
    let mut out = Vec::new();
    let Some(devices) = json.get("devices").and_then(|v| v.as_array()) else {
        return Err("catalog: no devices".into());
    };
    for d in devices {
        let model = d.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let user_string = d.get("userString").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut firmware = Vec::new();
        if let Some(list) = d.get("firmware").and_then(|v| v.as_array()) {
            for f in list {
                firmware.push(CatFw {
                    file: f.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    version: f.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    size: f.get("size").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                    notes: f.get("notes").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    latest: f.get("latest").and_then(|v| v.as_bool()).unwrap_or(false),
                });
            }
        }
        out.push(CatDev { model, user_string, firmware });
    }
    Ok(out)
}

/// 下载一个 .fpk（路径相对站点根目录的 firmware/ 上级）。
pub fn download(file: &str) -> Result<Vec<u8>, String> {
    // index.json 在 /FirmwareUpdater/firmware/ 下，条目里的 file 是相对它的
    curl(&format!("{}firmware/{}", BASE, file))
}

/// 后台拉目录。
pub fn fetch_async() -> std::sync::mpsc::Receiver<Msg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Catalog(fetch()));
    });
    rx
}

/// 后台下载固件包。
pub fn download_async(file: String) -> std::sync::mpsc::Receiver<Msg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Package(download(&file)));
    });
    rx
}

/// 只保留本控制台支持的 PD Power Mini 机型条目（目录里还有其他 WeAct 产品）。
pub fn keep_supported(list: Vec<CatDev>) -> Vec<CatDev> {
    list.into_iter()
        .filter(|d| crate::updater::expected_user_string(&d.model).is_some())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(model: &str, file: &str) -> CatDev {
        CatDev {
            model: model.to_string(),
            user_string: "X".to_string(),
            firmware: vec![CatFw {
                file: file.to_string(),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn keeps_only_pd_power_mini_models() {
        let list = vec![
            dev("WeAct Studio PD Trigger V1", "trigger.fpk"),
            dev("WeAct Studio PD Power Mini V1 BUCK", "v1.fpk"),
            dev("WeAct Studio PD Power Mini V1.1 BUCK", "v11.fpk"),
            dev("WeAct Studio Display V1 FS (0.96 Inch)(80 x 160)", "display.fpk"),
        ];
        let kept = keep_supported(list);
        let models: Vec<&str> = kept.iter().map(|d| d.model.as_str()).collect();
        assert_eq!(
            models,
            vec![
                "WeAct Studio PD Power Mini V1 BUCK",
                "WeAct Studio PD Power Mini V1.1 BUCK"
            ]
        );
        assert_eq!(kept[0].firmware[0].file, "v1.fpk");
    }
}
