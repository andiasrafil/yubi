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
    take_screenshot_display(platform, target, out_path, None)
}

pub fn take_screenshot_display(
    platform: &str,
    target: &str,
    out_path: Option<&str>,
    display: Option<&str>,
) -> Result<String, String> {
    let t0 = Instant::now();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = out_path
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("/tmp/yubi-shot-{}-{}.png", safe_name(target), ts));

    if platform == "ios" {
        let mut args = vec!["simctl".to_string(), "io".to_string(), target.to_string(), "screenshot".to_string()];
        if let Some(d) = display {
            args.push(format!("--display={}", d));
        }
        args.push(path.clone());
        let mut out = Command::new("/usr/bin/xcrun")
            .args(&args)
            .output()
            .map_err(|e| format!("Failed running xcrun simctl io: {}", e))?;
        // Auto-fallback for dual-display iPhone Duo when no default display port exists
        if !out.status.success() && display.is_none() {
            let err_s = String::from_utf8_lossy(&out.stderr);
            if err_s.contains("default") && err_s.contains("display") {
                out = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenshot", "--display=primary", &path])
                    .output()
                    .map_err(|e| format!("Failed running xcrun simctl io: {}", e))?;
            }
        }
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

// MARK: - App Lifecycle & Clipboard (supports iOS Simulator + Android Emulator & Physical USB/Wi-Fi Devices)

pub fn install_app(platform: &str, target: &str, app_path: &str) -> Result<String, String> {
    let t0 = Instant::now();
    let out = if platform == "ios" {
        Command::new("/usr/bin/xcrun").args(["simctl", "install", target, app_path]).output()
    } else {
        Command::new(find_adb()).args(["-s", target, "install", "-r", app_path]).output()
    }.map_err(|e| format!("install_app failed: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(format!("Installed {} on {} in {} ms", app_path, target, t0.elapsed().as_millis()))
}

pub fn launch_app(platform: &str, target: &str, app_id: &str) -> Result<String, String> {
    let t0 = Instant::now();
    if platform == "ios" {
        let out = Command::new("/usr/bin/xcrun").args(["simctl", "launch", target, app_id]).output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    } else {
        crate::android::launch(target, app_id)?;
    }
    Ok(format!("Launched {} on {} in {} ms", app_id, target, t0.elapsed().as_millis()))
}

pub fn terminate_app(platform: &str, target: &str, app_id: &str) -> Result<String, String> {
    let out = if platform == "ios" {
        Command::new("/usr/bin/xcrun").args(["simctl", "terminate", target, app_id]).output()
    } else {
        Command::new(find_adb()).args(["-s", target, "shell", "am", "force-stop", app_id]).output()
    }.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(format!("Terminated {} on {}", app_id, target))
}

pub fn list_apps(platform: &str, target: &str) -> Result<String, String> {
    if platform == "ios" {
        let out = Command::new("/usr/bin/xcrun").args(["simctl", "listapps", target]).output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut ids: Vec<String> = Vec::new();
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("CFBundleIdentifier = ") {
                let id = t.trim_start_matches("CFBundleIdentifier = ").trim_end_matches(';').trim_matches('"');
                if !id.starts_with("com.apple.") {
                    ids.push(id.to_string());
                }
            }
        }
        ids.sort();
        ids.dedup();
        Ok(if ids.is_empty() { "(no 3rd-party apps installed)".into() } else { ids.join("\n") })
    } else {
        let out = Command::new(find_adb()).args(["-s", target, "shell", "pm", "list", "packages", "-3"]).output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let pkgs: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.to_string()))
            .collect();
        Ok(if pkgs.is_empty() { "(no 3rd-party packages installed)".into() } else { pkgs.join("\n") })
    }
}

pub fn clipboard(platform: &str, target: &str, set_text: Option<&str>) -> Result<String, String> {
    if platform == "ios" {
        if let Some(txt) = set_text {
            let mut child = Command::new("/usr/bin/xcrun")
                .args(["simctl", "pbcopy", target])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(txt.as_bytes());
            }
            let _ = child.wait();
            Ok(format!("Clipboard set ({} bytes)", txt.len()))
        } else {
            let out = Command::new("/usr/bin/xcrun").args(["simctl", "pbpaste", target]).output()
                .map_err(|e| e.to_string())?;
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        }
    } else if let Some(txt) = set_text {
        let _ = Command::new(find_adb())
            .args(["-s", target, "shell", "cmd", "clipboard", "set", "text", txt])
            .status();
        Ok(format!("Clipboard set ({} bytes)", txt.len()))
    } else {
        let out = Command::new(find_adb())
            .args(["-s", target, "shell", "cmd", "clipboard", "get"])
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

// MARK: - Foldable / Multi-Form-Factor Posture API (iPhone Duo + Android Foldables + Geometry Resize)

pub fn set_posture(
    platform: &str,
    target: &str,
    mode: &str,
    geometry: Option<&str>,
    display: Option<&str>,
) -> Result<String, String> {
    let t0 = Instant::now();
    let m = mode.to_lowercase();
    if platform == "ios" {
        match m.as_str() {
            "folded" | "closed" | "cover" => {
                // Turn cover screen ON first, then inner screen OFF (prevents SpringBoard crash)
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", "--display=primary", "power", "on"])
                    .status();
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", "--display=primary-1", "power", "off"])
                    .status();
                Ok(format!("iOS posture -> folded (primary cover display active) in {} ms", t0.elapsed().as_millis()))
            }
            "unfolded" | "open" | "flat" | "tablet" => {
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", "--display=primary-1", "power", "on"])
                    .status();
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", "--display=primary", "power", "off"])
                    .status();
                Ok(format!("iOS posture -> unfolded (primary-1 inner display active) in {} ms", t0.elapsed().as_millis()))
            }
            "half" | "tabletop" | "flex" => {
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", "--display=primary-1", "power", "on"])
                    .status();
                Ok(format!("iOS posture -> half (primary-1 active; exact hinge-angle is Android-native) in {} ms", t0.elapsed().as_millis()))
            }
            "geometry" | "resize" => {
                let geom = geometry.ok_or("Missing geometry (e.g. 1024x1366@2)")?;
                let disp = display.unwrap_or("resizable");
                let out = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "io", target, "screenConfig", &format!("--display={}", disp), "geometry", geom])
                    .output()
                    .map_err(|e| e.to_string())?;
                if !out.status.success() {
                    return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                }
                Ok(format!("iOS display '{}' geometry -> {} in {} ms", disp, geom, t0.elapsed().as_millis()))
            }
            _ => Err(format!("Unknown posture '{}'. Use: folded | unfolded | half | geometry <WxH[@scale]>", mode)),
        }
    } else {
        let adb = find_adb();
        match m.as_str() {
            "folded" | "closed" | "cover" => {
                let _ = Command::new(&adb).args(["-s", target, "emu", "fold"]).status();
                let _ = Command::new(&adb).args(["-s", target, "emu", "sensor", "set", "hinge-angle", "0"]).status();
                Ok(format!("Android posture -> folded (hinge 0°) in {} ms", t0.elapsed().as_millis()))
            }
            "unfolded" | "open" | "flat" | "tablet" => {
                let _ = Command::new(&adb).args(["-s", target, "emu", "unfold"]).status();
                let _ = Command::new(&adb).args(["-s", target, "emu", "sensor", "set", "hinge-angle", "180"]).status();
                Ok(format!("Android posture -> unfolded (hinge 180°) in {} ms", t0.elapsed().as_millis()))
            }
            "half" | "tabletop" | "flex" => {
                let _ = Command::new(&adb).args(["-s", target, "emu", "unfold"]).status();
                let _ = Command::new(&adb).args(["-s", target, "emu", "sensor", "set", "hinge-angle", "90"]).status();
                Ok(format!("Android posture -> half/tabletop (hinge 90°) in {} ms", t0.elapsed().as_millis()))
            }
            "geometry" | "resize" => {
                let geom = geometry.ok_or("Missing geometry (e.g. 1080x2400 or reset)")?;
                let out = Command::new(&adb).args(["-s", target, "shell", "wm", "size", geom]).output()
                    .map_err(|e| e.to_string())?;
                if !out.status.success() {
                    return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                }
                Ok(format!("Android wm size -> {} in {} ms", geom, t0.elapsed().as_millis()))
            }
            _ => Err(format!("Unknown posture '{}'. Use: folded | unfolded | half | geometry <WxH|reset>", mode)),
        }
    }
}
