//! Excel 导入（calamine，支持 .xls/.xlsx）与导出（rust_xlsxwriter）。

use crate::FIELDS;
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use serde_json::Value;
use std::io::Cursor;

pub struct Sheet {
    pub name: String,
    pub header_index: usize,
    /// 每列映射到的字段 key（None 表示忽略）
    pub map: Vec<(Option<String>, String)>,
    pub rows: Vec<Vec<String>>,
}

const ALIASES: &[(&str, &[&str])] = &[
    ("type", &["设备种类", "设备类型", "种类", "类型", "设备类别", "资产类别"]),
    ("arrival_date", &["到货时间", "到货日期", "入库时间", "到货"]),
    ("code", &["固资编号", "固定资产编号", "资产编号", "固资号", "设备编号", "编号"]),
    ("goods_code", &["货物编码", "物料编码", "主机货物编码"]),
    ("host_model", &["电脑主机型号", "主机型号", "电脑型号"]),
    ("host_sn", &["电脑主机sn码", "主机sn码", "主机sn", "sn码", "序列号"]),
    ("os_version", &["系统版本号", "操作系统版本", "系统版本"]),
    ("cc_version", &["控制中心版本号", "控制中心版本"]),
    ("monitor_model", &["电脑显示器型号", "显示器型号", "显示屏型号"]),
    ("monitor_sn", &["显示器sn码", "显示器sn", "屏幕sn码"]),
    ("status", &["设备状态", "使用状态", "状态"]),
    ("dept", &["领用部门", "使用部门", "部门", "所属部门"]),
    ("receiver", &["领用人", "领取人", "领用人员"]),
    ("owner", &["使用人", "责任人", "使用人员"]),
    ("receive_date", &["领用时间", "领用日期", "发放时间"]),
    ("note", &["备注", "说明"]),
    ("staff_status", &["人员情况", "人员状态"]),
    ("line", &["所属线路", "线路"]),
    ("location", &["所在地点", "地点", "位置", "存放位置"]),
];

const SKIP: &[&str] = &["序号", "行号", "no", "no.", "#"];

fn resolve_header(raw: &str, seen: &mut i32) -> Option<String> {
    let mut s: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '\u{3000}').collect();
    if let (Some(a), Some(b)) = (s.find('（'), s.rfind('）')) {
        if a < b {
            s.replace_range(a..=b, "");
        }
    }
    if let (Some(a), Some(b)) = (s.find('('), s.rfind(')')) {
        if a < b {
            s.replace_range(a..=b, "");
        }
    }
    let low = s.to_lowercase();
    if low.is_empty() || SKIP.contains(&low.as_str()) {
        return None;
    }
    for (key, names) in ALIASES {
        if names.iter().any(|n| n.to_lowercase() == low) {
            if *key == "goods_code" {
                *seen += 1;
            }
            return Some((*key).to_string());
        }
    }
    for (key, names) in ALIASES {
        if names.iter().any(|n| n.chars().count() >= 2 && low.contains(&n.to_lowercase())) {
            return Some((*key).to_string());
        }
    }
    None
}

fn cell_text(c: &Data) -> String {
    match c {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 {
                format!("{}", *f as i64)
            } else {
                format!("{f}")
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(d) => d
            .as_datetime()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        Data::DateTimeIso(s) => s[..s.len().min(10)].to_string(),
        Data::DurationIso(s) => s.clone(),
        Data::Error(_) => String::new(),
    }
}

pub fn read_sheets(bytes: &[u8], filename: &str) -> Result<Vec<Sheet>, String> {
    let name = filename.to_lowercase();
    if name.ends_with(".csv") || name.ends_with(".txt") || name.ends_with(".xls") || name.ends_with(".xlsx") {
        // calamine 能直接读 xls/xlsx；csv 单独处理
    } else {
        return Err("仅支持 .xls / .xlsx / .csv".into());
    }
    if name.ends_with(".csv") {
        let text = String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_string();
        let rows: Vec<Vec<String>> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.split(',').map(|c| c.trim().trim_matches('"').to_string()).collect())
            .collect();
        return build_sheet("CSV".into(), rows);
    }

    let cursor = Cursor::new(bytes.to_vec());
    let mut wb = open_workbook_auto_from_rs(cursor).map_err(|e| format!("无法解析文件：{e}"))?;
    let names = wb.sheet_names().to_vec();
    let mut out = vec![];
    for n in names {
        let Ok(range) = wb.worksheet_range(&n) else { continue };
        let mut rows: Vec<Vec<String>> = vec![];
        for row in range.rows() {
            let cells: Vec<String> = row.iter().map(cell_text).collect();
            if cells.iter().any(|c| !c.trim().is_empty()) {
                rows.push(cells);
            }
        }
        if rows.is_empty() {
            continue;
        }
        if let Ok(mut sheets) = build_sheet(n.clone(), rows) {
            out.append(&mut sheets);
        }
    }
    if out.is_empty() {
        return Err("未识别到有效数据表（需要含「固资编号」等表头）".into());
    }
    Ok(out)
}

fn build_sheet(name: String, rows: Vec<Vec<String>>) -> Result<Vec<Sheet>, String> {
    let mut best = (0usize, -1i32, vec![]);
    for i in 0..rows.len().min(8) {
        let mut seen = 0;
        let map: Vec<(Option<String>, String)> = rows[i]
            .iter()
            .map(|h| (resolve_header(h, &mut seen), h.trim().to_string()))
            .collect();
        if seen > best.1 {
            best = (i, seen, map);
        }
    }
    if best.1 <= 0 {
        return Ok(vec![]);
    }
    let header_index = best.0;
    let map = best.2;
    let data = rows[header_index + 1..].to_vec();
    Ok(vec![Sheet { name, header_index, map, rows: data }])
}

pub fn write_xlsx(rows: &[Value]) -> Result<Vec<u8>, String> {
    use rust_xlsxwriter::{Format, Workbook};
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("国产机台账").map_err(|e| e.to_string())?;

    let head = Format::new().set_bold().set_font_color("FFFFFF").set_background_color("2F5BEA");
    for (c, (_, label, _)) in FIELDS.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *label, &head).map_err(|e| e.to_string())?;
        ws.set_column_width(c as u16, 20).ok();
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, (key, _, _)) in FIELDS.iter().enumerate() {
            let v = row.get(*key).and_then(|x| x.as_str()).unwrap_or("");
            if !v.is_empty() {
                ws.write_string((r + 1) as u32, c as u16, v).map_err(|e| e.to_string())?;
            }
        }
    }
    ws.set_freeze_panes(1, 0).ok();
    wb.save_to_buffer().map_err(|e| e.to_string())
}
