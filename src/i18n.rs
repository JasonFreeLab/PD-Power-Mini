//! 多语言：内嵌网页版的四份字典（assets/i18n.json），外加原生版新增的几条文案。

use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

pub const LANGS: [(&str, &str); 4] = [("zh", "中文"), ("en", "English"), ("ru", "Русский"), ("de", "Deutsch")];

static JSON: &str = include_str!("../assets/i18n.json");

fn dict() -> &'static HashMap<String, Value> {
    static D: OnceLock<HashMap<String, Value>> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(JSON).unwrap_or_default())
}

fn lookup(lang: &str, key: &str) -> Option<String> {
    dict()
        .get(lang)
        .and_then(|o| o.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn t(lang: &str, key: &str) -> String {
    if let Some(s) = lookup(lang, key) {
        return s;
    }
    if let Some(s) = lookup("zh", key) {
        return s;
    }
    extra(lang, key).unwrap_or(key).to_string()
}

pub fn tf(lang: &str, key: &str, vars: &[(&str, String)]) -> String {
    let mut s = t(lang, key);
    for (k, v) in vars {
        s = s.replace(&format!("{{{}}}", k), v);
    }
    s
}

/// 把 `含 <b>强调</b> 的文字` 切成 (片段, 是否加粗)，egui 不解析 HTML。
pub fn rich(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut bold = false;
    let mut cur = String::new();
    let mut rest = text;
    loop {
        if rest.is_empty() {
            break;
        }
        if let Some(i) = rest.find('<') {
            cur.push_str(&rest[..i]);
            rest = &rest[i..];
            if let Some(tag_end) = rest.find('>') {
                let tag = &rest[..=tag_end];
                if tag == "<b>" || tag == "<strong>" {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), bold));
                    }
                    bold = true;
                } else if tag == "</b>" || tag == "</strong>" {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), bold));
                    }
                    bold = false;
                }
                rest = &rest[tag_end + 1..];
            } else {
                cur.push_str(rest);
                rest = "";
            }
        } else {
            cur.push_str(rest);
            rest = "";
        }
    }
    if !cur.is_empty() {
        out.push((cur, bold));
    }
    out
}

/// 原生版新增文案（网页字典里没有）。
fn extra(lang: &str, key: &str) -> Option<&'static str> {
    let en = match key {
        "btnOk" => "OK",
        "btnCancel" => "Cancel",
        "errOpen" => "Cannot open port {port}: {err}",
        "errNoPort" => "No serial port found",
        "tFactoryConfirm" => "Factory reset will restore every setting to its default. Continue?",
        "tFactoryTitle" => "Factory reset",
        "mockBadge" => "MOCK DEVICE",
        "portAuto" => "Auto (CH343)",
        "tCsvSaved" => "Saved to {path}",
        "tCsvFail" => "Save failed: {err}",
        "tCsvDialog" => "Save CSV",
        "tDragFollow" => "Follow turned off",
        "tPortList" => "Select serial port",
        "tPortRefresh" => "Refresh",
        "tMockHint" => "Simulated device — no hardware attached",
        "chartEmpty" => "No samples yet",
        "newNeedsFw" => "Needs newer firmware (V1 ≥ 1.0.3.0 / V1.1 ≥ 1.0.2.0)",
        "upgCloseBlocked" => "Firmware update in progress — the window cannot be closed until it finishes or fails.",
        "upgErr_too-large" => "Firmware package exceeds the 512 KB limit",
        "upgNoHistory" => "The device did not answer and no previous model is recorded. Connect normally once before updating.",
        "upgPathHint" => "Enter the full path to the .fpk file (you can also drag an .fpk into the window):",
        _ => return None,
    };
    let zh = match key {
        "btnOk" => "确定",
        "btnCancel" => "取消",
        "errOpen" => "无法打开串口 {port}：{err}",
        "errNoPort" => "没有找到串口设备",
        "tFactoryConfirm" => "恢复出厂设置会把所有配置重置为默认值，确定继续？",
        "tFactoryTitle" => "恢复出厂设置",
        "mockBadge" => "模拟设备",
        "portAuto" => "自动（CH343）",
        "tCsvSaved" => "已保存到 {path}",
        "tCsvFail" => "保存失败：{err}",
        "tCsvDialog" => "保存 CSV",
        "tDragFollow" => "已退出滚动",
        "tPortList" => "选择串口",
        "tPortRefresh" => "刷新",
        "tMockHint" => "模拟设备模式 —— 未连接真实硬件",
        "chartEmpty" => "暂无数据",
        "newNeedsFw" => "需要较新固件（V1 ≥ 1.0.3.0 / V1.1 ≥ 1.0.2.0）",
        "upgCloseBlocked" => "固件升级进行中，不能关闭窗口；请等待升级完成或失败后再关闭。",
        "upgErr_too-large" => "固件包超过 512 KB 上限",
        "upgNoHistory" => "设备未响应且没有历史机型记录；请先正常连接一次设备后再升级。",
        "upgPathHint" => "请输入 .fpk 文件的完整路径（也可以直接把 .fpk 拖进窗口）：",
        _ => return None,
    };
    let ru = match key {
        "btnOk" => "ОК",
        "btnCancel" => "Отмена",
        "errOpen" => "Не удалось открыть порт {port}: {err}",
        "errNoPort" => "Последовательные порты не найдены",
        "tFactoryConfirm" => "Сброс к заводским настройкам восстановит все значения по умолчанию. Продолжить?",
        "tFactoryTitle" => "Сброс к заводским настройкам",
        "mockBadge" => "МАКЕТ",
        "portAuto" => "Авто (CH343)",
        "tCsvSaved" => "Сохранено в {path}",
        "tCsvFail" => "Не удалось сохранить: {err}",
        "tCsvDialog" => "Сохранить CSV",
        "tDragFollow" => "Прокрутка отключена",
        "tPortList" => "Выбор порта",
        "tPortRefresh" => "Обновить",
        "tMockHint" => "Режим макета — оборудование не подключено",
        "chartEmpty" => "Данных пока нет",
        "newNeedsFw" => "Нужна более новая прошивка (V1 ≥ 1.0.3.0 / V1.1 ≥ 1.0.2.0)",
        "upgCloseBlocked" => "Идёт обновление прошивки — окно нельзя закрыть до его завершения или ошибки.",
        "upgErr_too-large" => "Пакет прошивки превышает лимит 512 КБ",
        "upgNoHistory" => "Устройство не ответило, а сохранённой модели нет. Сначала один раз подключитесь в обычном режиме.",
        "upgPathHint" => "Введите полный путь к файлу .fpk (или перетащите .fpk в окно):",
        _ => return None,
    };
    let de = match key {
        "btnOk" => "OK",
        "btnCancel" => "Abbrechen",
        "errOpen" => "Port {port} kann nicht geöffnet werden: {err}",
        "errNoPort" => "Kein serieller Port gefunden",
        "tFactoryConfirm" => "Der Werksreset setzt alle Einstellungen auf die Standardwerte zurück. Fortfahren?",
        "tFactoryTitle" => "Werksreset",
        "mockBadge" => "SIMULATION",
        "portAuto" => "Auto (CH343)",
        "tCsvSaved" => "Gespeichert unter {path}",
        "tCsvFail" => "Speichern fehlgeschlagen: {err}",
        "tCsvDialog" => "CSV speichern",
        "tDragFollow" => "Scrollen aus",
        "tPortList" => "Seriellen Port wählen",
        "tPortRefresh" => "Aktualisieren",
        "tMockHint" => "Simulationsmodus — keine Hardware angeschlossen",
        "chartEmpty" => "Noch keine Daten",
        "newNeedsFw" => "Neuere Firmware nötig (V1 ≥ 1.0.3.0 / V1.1 ≥ 1.0.2.0)",
        "upgCloseBlocked" => "Firmware-Update läuft — das Fenster kann erst nach Abschluss oder Fehler geschlossen werden.",
        "upgErr_too-large" => "Firmware-Paket überschreitet das Limit von 512 KB",
        "upgNoHistory" => "Das Gerät antwortet nicht und es ist keine frühere Modellkennung gespeichert. Bitte zuerst einmal normal verbinden.",
        "upgPathHint" => "Vollständigen Pfad zur .fpk-Datei eingeben (oder die .fpk ins Fenster ziehen):",
        _ => return None,
    };
    Some(match lang {
        "zh" => zh,
        "ru" => ru,
        "de" => de,
        _ => en,
    })
}
