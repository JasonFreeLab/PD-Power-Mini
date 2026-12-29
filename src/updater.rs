//! 升级流程的辅助：机型 → fpk 水印映射、串口枚举/等待重枚举。

use std::time::{Duration, Instant};

/// 设备回读的型号 → fpk 包头里的 user_string。
///
/// 对应关系来自官方固件目录（firmware/index.json）：
/// `WeAct Studio PD Power Mini V1 BUCK` → `PDPOWERMINIV1`
/// `WeAct Studio PD Power Mini V1.1 BUCK` → `PDPOWERMINIV11`
pub fn expected_user_string(who: &str) -> Option<&'static str> {
    let w = who.trim();
    if w.contains("PD Power Mini V1.1") {
        Some("PDPOWERMINIV11")
    } else if w.contains("PD Power Mini V1") {
        Some("PDPOWERMINIV1")
    } else {
        None
    }
}

/// 设计文档 6.3.1：在线目录可达时优先用目录里 `model → userString` 的映射，
/// 目录里没有这个型号（或水印为空）才回退到内置映射表。
pub fn expected_user_string_with_catalog(
    who: &str,
    catalog: &[crate::catalog::CatDev],
) -> Option<String> {
    let w = who.trim();
    if let Some(dev) = catalog
        .iter()
        .find(|d| d.model.trim() == w && !d.user_string.trim().is_empty())
    {
        return Some(dev.user_string.trim().to_string());
    }
    expected_user_string(w).map(str::to_string)
}

/// 查端口的 USB 身份：(vid, pid, serial)。
pub fn port_usb(name: &str) -> Option<(u16, u16, String)> {
    let ports = serialport::available_ports().ok()?;
    for p in ports {
        if p.port_name.eq_ignore_ascii_case(name) {
            if let serialport::SerialPortType::UsbPort(info) = p.port_type {
                return Some((info.vid, info.pid, info.serial_number.unwrap_or_default()));
            }
        }
    }
    None
}

/// 等一个 vid/pid 匹配的端口出现（设备重启后 USB 会重新枚举）。
///
/// 先按序列号精确匹配，配不上再退回只看 vid/pid。
pub fn wait_port(vid: u16, pid: u16, sn: &str, timeout: Duration) -> Option<String> {
    let start = Instant::now();
    let deadline = start + timeout;
    loop {
        let strict = true; let _ = start;
        if let Ok(ports) = serialport::available_ports() {
            for p in ports {
                if let serialport::SerialPortType::UsbPort(info) = &p.port_type {
                    if info.vid != vid || info.pid != pid {
                        continue;
                    }
                    if strict && !sn.is_empty() {
                        let got = info.serial_number.clone().unwrap_or_default();
                        if !got.is_empty() && got != sn {
                            continue;
                        }
                    }
                    return Some(p.port_name);
                }
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_device_models() {
        assert_eq!(
            expected_user_string("WeAct Studio PD Power Mini V1 BUCK"),
            Some("PDPOWERMINIV1")
        );
        assert_eq!(
            expected_user_string("WeAct Studio PD Power Mini V1.1 BUCK"),
            Some("PDPOWERMINIV11")
        );
        // V1.1 必须优先，不能被 V1 前缀吃掉
        assert_eq!(
            expected_user_string("WeAct Studio PD Power Mini V1.1 BUCK"),
            Some("PDPOWERMINIV11")
        );
    }

    #[test]
    fn rejects_unknown_models() {
        assert_eq!(expected_user_string("WeAct Studio PD Trigger V1"), None);
        assert_eq!(expected_user_string(""), None);
    }

    #[test]
    fn catalog_user_string_overrides_builtin_mapping() {
        let catalog = vec![crate::catalog::CatDev {
            model: "WeAct Studio PD Power Mini V1 BUCK".to_string(),
            user_string: "PDPOWERMINIV1CAT".to_string(),
            ..Default::default()
        }];
        assert_eq!(
            expected_user_string_with_catalog("WeAct Studio PD Power Mini V1 BUCK", &catalog),
            Some("PDPOWERMINIV1CAT".to_string())
        );
    }

    #[test]
    fn catalog_mapping_allows_new_models_and_falls_back() {
        let catalog = vec![crate::catalog::CatDev {
            model: "WeAct Studio PD Power Mini V2 BUCK".to_string(),
            user_string: "PDPOWERMINIV2".to_string(),
            ..Default::default()
        }];
        assert_eq!(
            expected_user_string_with_catalog("WeAct Studio PD Power Mini V2 BUCK", &catalog),
            Some("PDPOWERMINIV2".to_string())
        );
        assert_eq!(
            expected_user_string_with_catalog("WeAct Studio PD Power Mini V1.1 BUCK", &catalog),
            Some("PDPOWERMINIV11".to_string())
        );
        assert_eq!(
            expected_user_string_with_catalog("WeAct Studio PD Power Mini V2 BUCK", &[]),
            None
        );
    }

    #[test]
    fn empty_catalog_watermark_falls_back_to_builtin() {
        let catalog = vec![crate::catalog::CatDev {
            model: "WeAct Studio PD Power Mini V1 BUCK".to_string(),
            user_string: String::new(),
            ..Default::default()
        }];
        assert_eq!(
            expected_user_string_with_catalog("WeAct Studio PD Power Mini V1 BUCK", &catalog),
            Some("PDPOWERMINIV1".to_string())
        );
    }
}
