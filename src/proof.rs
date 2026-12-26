use crate::{android, diag, ios, refs};
use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::{c_char, c_double, c_int};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
extern "C" {
    fn yubi_render_proof_png(
        src_png: *const c_char,
        dst_png: *const c_char,
        elements_tsv: *const c_char,
        screen_w_pts: c_double,
        screen_h_pts: c_double,
        unit_div: c_double,
        unit_label: *const c_char,
        err_out: *mut *mut c_char,
    ) -> c_int;
    fn sim_free_str(p: *mut c_char);
}

fn detect_android_density(target: &str) -> f64 {
    let adb = if let Ok(home) = std::env::var("HOME") {
        let p = format!("{}/Library/Android/sdk/platform-tools/adb", home);
        if std::path::Path::new(&p).exists() { p } else { "adb".into() }
    } else {
        "adb".into()
    };
    if let Ok(out) = std::process::Command::new(adb)
        .args(["-s", target, "shell", "wm", "density"])
        .output()
    {
        let txt = String::from_utf8_lossy(&out.stdout);
        for line in txt.lines().rev() {
            if let Some(num) = line.split(':').last().and_then(|s| s.trim().parse::<f64>().ok()) {
                if num >= 120.0 && num <= 960.0 {
                    return num / 160.0;
                }
            }
        }
    }
    2.625
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

fn detect_screen_pts(platform: &str, target: &str) -> (f64, f64) {
    if platform == "ios" {
        if let Ok(j) = ios::list_devices_json() {
            if let Some(pos) = j.find(target) {
                let slice = &j[pos..];
                let w = extract_int(slice, "\"width\":").unwrap_or(393) as f64;
                let h = extract_int(slice, "\"height\":").unwrap_or(852) as f64;
                if w > 100.0 && h > 100.0 { return (w, h); }
            }
        }
        (393.0, 852.0)
    } else {
        (0.0, 0.0) // Android bounds are already in pixels matching screencap
    }
}

fn extract_int(s: &str, key: &str) -> Option<i32> {
    let p = s.find(key)?;
    let rest = s[p + key.len()..].trim_start();
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num.parse().ok()
}

pub fn generate_proof(
    platform: &str,
    target: &str,
    out_png: Option<&str>,
    emit_html: bool,
    design_png: Option<&str>,
) -> Result<String, String> {
    let t0 = Instant::now();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let raw_png = format!("/tmp/yubi-raw-{}-{}.png", safe_name(target), ts);
    let dst_png = out_png
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("/tmp/yubi-proof-{}-{}.png", safe_name(target), ts));

    // 1. Capture live screenshot
    diag::take_screenshot(platform, target, Some(&raw_png))?;

    // 2. Capture live accessibility tree -> cached refs
    let _ = if platform == "ios" {
        ios::describe_ui(target)
    } else {
        android::describe_ui(target, false)
    };
    let elems = refs::load_refs(target);

    // 3. Serialize meaningful elements TSV (skip noisy empty wrapper containers)
    let mut tsv = String::new();
    for e in &elems {
        let is_empty_wrapper = e.label.is_empty()
            && (e.id.contains("container") || e.id.contains("recycler") || e.id.contains("frame") || e.id.is_empty());
        if is_empty_wrapper {
            continue;
        }
        tsv.push_str(&format!(
            "{}\t{}\t{}\t{}\t{},{},{},{}\n",
            e.ref_id,
            e.role.replace('\t', " "),
            e.id.replace('\t', " "),
            e.label.replace('\t', " "),
            e.bounds[0], e.bounds[1], e.bounds[2], e.bounds[3]
        ));
    }

    let (pts_w, pts_h) = detect_screen_pts(platform, target);
    let (unit_div, unit_lbl) = if platform == "ios" {
        (1.0, "pt")
    } else {
        (detect_android_density(target), "dp")
    };
    let drawn = render_png(&raw_png, &dst_png, &tsv, pts_w, pts_h, unit_div, unit_lbl)?;

    let mut summary = format!(
        "Proof PNG: {} ({} elements annotated, {} ms)\nRaw screenshot: {}",
        dst_png,
        drawn,
        t0.elapsed().as_millis(),
        raw_png
    );

    if emit_html {
        let html_path = dst_png.replace(".png", ".html");
        let html = build_html_report(&dst_png, &raw_png, design_png, &elems, pts_w, pts_h);
        fs::write(&html_path, html).map_err(|e| format!("Failed writing HTML report: {}", e))?;
        summary.push_str(&format!("\nInteractive HTML: {}", html_path));
    }

    Ok(summary)
}

#[cfg(target_os = "macos")]
fn render_png(src: &str, dst: &str, tsv: &str, w: f64, h: f64, unit_div: f64, unit_lbl: &str) -> Result<i32, String> {
    let cs = CString::new(src).map_err(|_| "bad src path")?;
    let cd = CString::new(dst).map_err(|_| "bad dst path")?;
    let ct = CString::new(tsv).map_err(|_| "bad tsv")?;
    let cu = CString::new(unit_lbl).map_err(|_| "bad unit")?;
    let mut err: *mut c_char = std::ptr::null_mut();
    let rc = unsafe { yubi_render_proof_png(cs.as_ptr(), cd.as_ptr(), ct.as_ptr(), w, h, unit_div, cu.as_ptr(), &mut err) };
    if rc < 0 {
        let msg = if !err.is_null() {
            let s = unsafe { CStr::from_ptr(err).to_string_lossy().into_owned() };
            unsafe { sim_free_str(err) };
            s
        } else {
            "render failed".into()
        };
        return Err(msg);
    }
    Ok(rc)
}

#[cfg(not(target_os = "macos"))]
fn render_png(src: &str, dst: &str, _tsv: &str, _w: f64, _h: f64, _unit_div: f64, _unit_lbl: &str) -> Result<i32, String> {
    fs::copy(src, dst).map_err(|e| e.to_string())?;
    Ok(0)
}

fn build_html_report(
    proof_png: &str,
    raw_png: &str,
    design_png: Option<&str>,
    elems: &[refs::UiRef],
    pts_w: f64,
    pts_h: f64,
) -> String {
    let mut rows = String::new();
    for e in elems {
        let w = e.bounds[2] - e.bounds[0];
        let h = e.bounds[3] - e.bounds[1];
        rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td><code>{}×{}</code></td><td><code>({},{})</code></td></tr>\n",
            e.ref_id,
            html_esc(&e.role),
            html_esc(&e.id),
            html_esc(&e.label),
            w, h, e.bounds[0], e.bounds[1]
        ));
    }
    let design_block = if let Some(dp) = design_png {
        format!(
            "<div class=\"panel\"><h3>Design Mockup</h3><img src=\"file://{}\" /></div>",
            dp
        )
    } else {
        String::new()
    };
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"><title>yubi proof — UI Spec Report</title>
<style>
body{{font-family:-apple-system,system-ui,sans-serif;background:#0e1110;color:#eff3f0;margin:0;padding:24px}}
h1{{margin:0 0 6px;font-size:20px}} .meta{{color:#8a988f;font-size:13px;margin-bottom:20px}}
.grid{{display:flex;gap:20px;flex-wrap:wrap;align-items:flex-start}}
.panel{{background:#181d1a;border:1px solid #2a332e;border-radius:12px;padding:14px}}
.panel img{{max-height:680px;border-radius:8px;display:block}}
table{{border-collapse:collapse;width:100%;margin-top:20px;background:#181d1a;border-radius:10px;overflow:hidden}}
th,td{{text-align:left;padding:8px 12px;border-bottom:1px solid #2a332e;font-size:12px}}
th{{color:#34d399;background:#131715}} code{{color:#f59e0b}}
</style></head><body>
<h1>指 yubi proof — UI Spec Breakdown</h1>
<div class="meta">Viewport: {pts_w:.0}×{pts_h:.0} pt · {count} elements</div>
<div class="grid">
  <div class="panel"><h3>Redline Proof</h3><img src="file://{proof_png}" /></div>
  <div class="panel"><h3>Clean Screenshot</h3><img src="file://{raw_png}" /></div>
  {design_block}
</div>
<table><thead><tr><th>Ref</th><th>Role</th><th>Identifier</th><th>Label</th><th>Size</th><th>Origin</th></tr></thead>
<tbody>{rows}</tbody></table>
</body></html>"#,
        count = elems.len()
    )
}

fn html_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
