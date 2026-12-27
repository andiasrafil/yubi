use std::fmt::Write as FmtWrite;
use std::fs;

#[derive(Clone, Debug)]
pub struct UiRef {
    pub ref_id: String,
    pub role: String,
    pub id: String,
    pub label: String,
    pub cx: i32,
    pub cy: i32,
    pub bounds: [i32; 4],
}

fn cache_path(target: &str) -> String {
    let safe: String = target
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!("/tmp/yubi-refs-{}.tsv", safe)
}

fn write_clean_tsv(buf: &mut String, s: &str) {
    if !s.bytes().any(|b| b == b'\t' || b == b'\n' || b == b'\r') {
        buf.push_str(s);
        return;
    }
    for c in s.chars() {
        buf.push(if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c });
    }
}

pub fn save_refs(target: &str, elems: &[UiRef]) {
    let mut buf = String::with_capacity(elems.len() * 64);
    for e in elems {
        buf.push_str(&e.ref_id);
        buf.push('\t');
        write_clean_tsv(&mut buf, &e.role);
        buf.push('\t');
        write_clean_tsv(&mut buf, &e.id);
        buf.push('\t');
        write_clean_tsv(&mut buf, &e.label);
        let _ = writeln!(
            buf,
            "\t{}\t{}\t{},{},{},{}",
            e.cx, e.cy, e.bounds[0], e.bounds[1], e.bounds[2], e.bounds[3]
        );
    }
    let _ = fs::write(cache_path(target), buf);
}

pub fn load_refs(target: &str) -> Vec<UiRef> {
    let Ok(text) = fs::read_to_string(cache_path(target)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 7 { continue; }
        let b: Vec<i32> = cols[6].split(',').filter_map(|s| s.parse().ok()).collect();
        if b.len() != 4 { continue; }
        out.push(UiRef {
            ref_id: cols[0].to_string(),
            role: cols[1].to_string(),
            id: cols[2].to_string(),
            label: cols[3].to_string(),
            cx: cols[4].parse().unwrap_or(0),
            cy: cols[5].parse().unwrap_or(0),
            bounds: [b[0], b[1], b[2], b[3]],
        });
    }
    out
}

pub fn find_by_ref(elems: &[UiRef], ref_id: &str) -> Option<(f64, f64)> {
    elems.iter().find(|e| e.ref_id == ref_id).map(|e| (e.cx as f64, e.cy as f64))
}

pub fn find_by_id(elems: &[UiRef], id_query: &str) -> Option<(f64, f64)> {
    elems
        .iter()
        .find(|e| e.id == id_query)
        .or_else(|| elems.iter().find(|e| e.id.contains(id_query)))
        .map(|e| (e.cx as f64, e.cy as f64))
}

pub fn find_by_label(elems: &[UiRef], label_query: &str) -> Option<(f64, f64)> {
    let q = label_query.to_lowercase();
    elems
        .iter()
        .find(|e| e.label.to_lowercase() == q)
        .or_else(|| elems.iter().find(|e| e.label.to_lowercase().contains(&q)))
        .map(|e| (e.cx as f64, e.cy as f64))
}

pub fn format_refs(elems: &[UiRef]) -> String {
    let mut out = String::with_capacity(elems.len() * 64);
    for e in elems {
        let _ = write!(out, "{:<4} [{}]", e.ref_id, e.role);
        if !e.id.is_empty() {
            let _ = write!(out, " id=\"{}\"", e.id);
        }
        if !e.label.is_empty() {
            let _ = write!(out, " label=\"{}\"", e.label);
        }
        let _ = writeln!(out, " bounds=[{},{},{},{}]", e.bounds[0], e.bounds[1], e.bounds[2], e.bounds[3]);
    }
    out
}
