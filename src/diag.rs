use std::fs;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn find_adb() -> String {
    if let Ok(home) = std::env::var("HOME") {
        let p = format!("{}/Library/Android/sdk/platform-tools/adb", home);
        if std::path::Path::new(&p).exists() {
            return p;
        }
    }
    "adb".to_string()
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

pub fn take_screenshot(platform: &str, target: &str, out_path: Option<&str>) -> Result<String, String> {
    let t0 = Instant::now();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = out_path
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("/tmp/yubi-shot-{}-{}.png", safe_name(target), ts));

    if platform == "ios" {
        let out = Command::new("/usr/bin/xcrun")
            .args(["simctl", "io", target, "screenshot", &path])
            .output()
            .map_err(|e| format!("Failed running xcrun simctl io: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "simctl screenshot failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    } else {
        let out = Command::new(find_adb())
            .args(["-s", target, "exec-out", "screencap", "-p"])
            .output()
            .map_err(|e| format!("Failed running adb screencap: {}", e))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(format!(
                "adb screencap failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        fs::write(&path, &out.stdout).map_err(|e| format!("Failed writing {}: {}", path, e))?;
    }

    let size_kb = fs::metadata(&path).map(|m| m.len() / 1024).unwrap_or(0);
    Ok(format!(
        "Screenshot saved: {} ({} KB, {} ms)",
        path,
        size_kb,
        t0.elapsed().as_millis()
    ))
}

pub fn fetch_logs(
    platform: &str,
    target: &str,
    app_filter: Option<&str>,
    max_lines: usize,
    errors_only: bool,
) -> Result<String, String> {
    let t0 = Instant::now();
    let raw_path = format!("/tmp/yubi-logs-{}.txt", safe_name(target));

    let raw_text = if platform == "ios" {
        let mut args = vec![
            "simctl".to_string(),
            "spawn".to_string(),
            target.to_string(),
            "log".to_string(),
            "show".to_string(),
            "--last".to_string(),
            "2m".to_string(),
            "--style".to_string(),
            "compact".to_string(),
        ];
        let mut preds = Vec::new();
        if errors_only {
            preds.push("messageType >= 16".to_string()); // Error (16) & Fault (17)
        }
        if let Some(app) = app_filter.filter(|s| !s.trim().is_empty()) {
            let clean = app.replace('"', "");
            preds.push(format!(
                "(process CONTAINS[c] \"{}\" OR subsystem CONTAINS[c] \"{}\")",
                clean, clean
            ));
        }
        if !preds.is_empty() {
            args.push("--predicate".to_string());
            args.push(preds.join(" AND "));
        }
        let out = Command::new("/usr/bin/xcrun")
            .args(&args)
            .output()
            .map_err(|e| format!("Failed running simctl log show: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "simctl log show failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        let mut args = vec![
            "-s".to_string(),
            target.to_string(),
            "logcat".to_string(),
            "-d".to_string(),
            "-v".to_string(),
            "brief".to_string(),
            "-t".to_string(),
            "2000".to_string(),
        ];
        if errors_only {
            args.push("*:E".to_string());
        }
        let out = Command::new(find_adb())
            .args(&args)
            .output()
            .map_err(|e| format!("Failed running adb logcat: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "adb logcat failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // Lossless backup: always save full raw output so the agent can inspect if needed
    let _ = fs::write(&raw_path, &raw_text);

    let all_lines: Vec<&str> = raw_text.lines().filter(|l| !l.trim().is_empty()).collect();
    let total_lines = all_lines.len();

    let filtered: Vec<&str> = if let Some(app) = app_filter.filter(|s| !s.trim().is_empty()) {
        let q = app.to_lowercase();
        all_lines
            .into_iter()
            .filter(|l| l.to_lowercase().contains(&q) || l.contains("FATAL") || l.contains("Exception") || l.contains("Crash"))
            .collect()
    } else {
        all_lines
    };

    let limit = max_lines.clamp(5, 300);
    let tail: Vec<&str> = if filtered.len() > limit {
        filtered[filtered.len() - limit..].to_vec()
    } else {
        filtered
    };

    let header = format!(
        "Logs ({}, {} ms) | raw={} lines -> returned={} lines | full_raw={}\n",
        if errors_only { "errors+faults" } else { "all" },
        t0.elapsed().as_millis(),
        total_lines,
        tail.len(),
        raw_path
    );
    if tail.is_empty() {
        Ok(format!("{}(no matching log entries)", header))
    } else {
        Ok(format!("{}{}", header, tail.join("\n")))
    }
}
