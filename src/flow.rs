use crate::{android, ios, refs};
use std::fs;
use std::path::Path;
use std::process;
use std::time::{Duration, Instant};

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn take_screenshot_bytes(platform: &str, target: &str, out_path: &str) -> Result<Vec<u8>, String> {
    if platform == "ios" {
        let tmp = if out_path.is_empty() {
            format!("/tmp/yubi-shot-{}.png", process::id())
        } else {
            out_path.to_string()
        };
        let st = process::Command::new("xcrun")
            .args(["simctl", "io", target, "screenshot", &tmp])
            .stdout(process::Stdio::null())
            .stderr(process::Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("xcrun simctl io screenshot failed".to_string());
        }
        let bytes = fs::read(&tmp).map_err(|e| e.to_string())?;
        if out_path.is_empty() {
            let _ = fs::remove_file(&tmp);
        }
        Ok(bytes)
    } else {
        android::screenshot(target, out_path)
    }
}

pub fn wait_idle(platform: &str, target: &str, timeout_secs: u64, interval_ms: u64) -> Result<u64, String> {
    let start = Instant::now();
    let deadline = Duration::from_secs(timeout_secs);
    let mut prev_hash: Option<u64> = None;
    let mut stable_hits = 0u32;

    while start.elapsed() < deadline {
        let bytes = take_screenshot_bytes(platform, target, "")?;
        let h = fnv1a(&bytes);
        if prev_hash == Some(h) && bytes.len() > 20_000 {
            stable_hits += 1;
            if stable_hits >= 1 {
                return Ok(start.elapsed().as_millis() as u64);
            }
        } else {
            stable_hits = 0;
            prev_hash = Some(h);
        }
        std::thread::sleep(Duration::from_millis(interval_ms));
    }
    Err(format!("wait-idle timed out after {}s", timeout_secs))
}

pub fn wait_for(platform: &str, target: &str, needle: &str, timeout_secs: u64) -> Result<u64, String> {
    let start = Instant::now();
    let deadline = Duration::from_secs(timeout_secs);
    let q = needle.to_lowercase();
    while start.elapsed() < deadline {
        let tree = if platform == "ios" {
            ios::describe_ui(target)?
        } else {
            android::describe_ui(target, false)?
        };
        if tree.to_lowercase().contains(&q) {
            return Ok(start.elapsed().as_millis() as u64);
        }
        std::thread::sleep(Duration::from_millis(350));
    }
    Err(format!("wait-for '{}' timed out after {}s", needle, timeout_secs))
}

pub fn open_url(platform: &str, target: &str, url: &str) -> Result<(), String> {
    if platform == "ios" {
        let st = process::Command::new("xcrun")
            .args(["simctl", "openurl", target, url])
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() { return Err("simctl openurl failed".to_string()); }
        Ok(())
    } else {
        android::open_url(target, url)
    }
}

fn resolve_coord(raw: &str, max_dim: f64) -> f64 {
    let t = raw.trim();
    if let Some(pct) = t.strip_suffix('%') {
        let p: f64 = pct.trim().parse().unwrap_or(50.0);
        return (p / 100.0) * max_dim;
    }
    t.parse().unwrap_or(0.0)
}

fn default_screen_dims(platform: &str, target: &str) -> (f64, f64) {
    if platform == "ios" {
        if let Ok(j) = ios::list_devices_json() {
            if let Some(pos) = j.find(target) {
                let slice = &j[pos..];
                let get_i = |k: &str| -> Option<f64> {
                    let p = slice.find(k)?;
                    let rest = slice[p + k.len()..].trim_start();
                    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                    n.parse().ok()
                };
                if let (Some(w), Some(h)) = (get_i("\"width\":"), get_i("\"height\":")) {
                    if w > 100.0 && h > 100.0 { return (w, h); }
                }
            }
        }
        (393.0, 852.0)
    } else {
        (1080.0, 2400.0)
    }
}

fn resolve_tap_coords(platform: &str, target: &str, rest: &str) -> Result<(f64, f64), String> {
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.is_empty() {
        return Err("tap missing target coords or selector".to_string());
    }
    if parts[0].starts_with("@e") {
        let cached = refs::load_refs(target);
        return refs::find_by_ref(&cached, parts[0])
            .ok_or_else(|| format!("Ref '{}' not found", parts[0]));
    }
    if parts[0] == "--id" && parts.len() >= 2 {
        for attempt in 0..3 {
            let mut cached = refs::load_refs(target);
            if refs::find_by_id(&cached, parts[1]).is_none() || attempt > 0 {
                let _ = if platform == "ios" { ios::describe_ui(target) } else { android::describe_ui(target, false) };
                cached = refs::load_refs(target);
            }
            if let Some(c) = refs::find_by_id(&cached, parts[1]) {
                return Ok(c);
            }
            if attempt < 2 { std::thread::sleep(Duration::from_millis(250)); }
        }
        return Err(format!("id='{}' not found", parts[1]));
    }
    if parts[0] == "--label" && parts.len() >= 2 {
        let lbl = rest.strip_prefix("--label").unwrap_or("").trim().trim_matches('"');
        for attempt in 0..3 {
            let mut cached = refs::load_refs(target);
            if refs::find_by_label(&cached, lbl).is_none() || attempt > 0 {
                let _ = if platform == "ios" { ios::describe_ui(target) } else { android::describe_ui(target, false) };
                cached = refs::load_refs(target);
            }
            if let Some(c) = refs::find_by_label(&cached, lbl) {
                return Ok(c);
            }
            if attempt < 2 { std::thread::sleep(Duration::from_millis(250)); }
        }
        return Err(format!("label='{}' not found", lbl));
    }
    if parts.len() >= 2 {
        let (sw, sh) = default_screen_dims(platform, target);
        let x = resolve_coord(parts[0], sw);
        let y = resolve_coord(parts[1], sh);
        return Ok((x, y));
    }
    Err(format!("Invalid tap args: {}", rest))
}

fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 2 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'{' {
            if let Some(end_rel) = input[i + 2..].find('}') {
                let var_name = &input[i + 2..i + 2 + end_rel];
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                } else {
                    out.push_str(&input[i..i + 2 + end_rel + 1]);
                }
                i += 2 + end_rel + 1;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')) {
        if t.len() >= 2 { return t[1..t.len() - 1].to_string(); }
    }
    t.to_string()
}

fn parse_xy_pair(raw: &str) -> Option<(String, String)> {
    let clean = unquote(raw);
    let parts: Vec<&str> = clean.split(',').map(|s| s.trim()).collect();
    if parts.len() == 2 {
        Some((parts[0].to_string(), parts[1].to_string()))
    } else {
        None
    }
}

fn parse_maestro_yaml(content: &str, base_dir: &Path, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    let mut app_id = String::new();
    let lines: Vec<String> = content.lines().map(|l| expand_env_vars(l)).collect();
    let mut i = 0;

    // Parse optional header before `---`
    if let Some(sep) = lines.iter().position(|l| l.trim() == "---") {
        for h in &lines[..sep] {
            let t = h.trim();
            if let Some(v) = t.strip_prefix("appId:") {
                app_id = unquote(v);
            }
        }
        i = sep + 1;
    }

    while i < lines.len() {
        let trimmed = lines[i].trim();
        i += 1;
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        let Some(item) = trimmed.strip_prefix("- ") else {
            if let Some(v) = trimmed.strip_prefix("appId:") { app_id = unquote(v); }
            continue;
        };
        let item = item.trim();

        // Collect any indented child lines belonging to this list item
        let mut children: Vec<(String, String)> = Vec::new();
        let mut nested_cmds: Vec<String> = Vec::new();
        let mut in_commands = false;
        while i < lines.len() {
            let raw = &lines[i];
            let ct = raw.trim();
            if ct.is_empty() || ct.starts_with('#') { i += 1; continue; }
            if raw.starts_with("  ") || raw.starts_with('\t') {
                if ct == "commands:" {
                    in_commands = true;
                    i += 1;
                    continue;
                }
                if in_commands {
                    nested_cmds.push(raw.trim_start().to_string());
                    i += 1;
                    continue;
                }
                if !ct.starts_with("- ") {
                    if let Some((k, v)) = ct.split_once(':') {
                        children.push((k.trim().to_string(), unquote(v)));
                    }
                    i += 1;
                    continue;
                }
                break;
            } else {
                break;
            }
        }

        let child_val = |key: &str| -> Option<String> {
            children.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        };

        if item == "launchApp" {
            let id = child_val("appId").unwrap_or_else(|| app_id.clone());
            if !id.is_empty() { out.push(format!("launch {}", id)); }
        } else if let Some(v) = item.strip_prefix("launchApp:") {
            let id = unquote(v);
            let id = if id.is_empty() { app_id.clone() } else { id };
            if !id.is_empty() { out.push(format!("launch {}", id)); }
        } else if item == "clearState" {
            let id = child_val("appId").unwrap_or_else(|| app_id.clone());
            if !id.is_empty() { out.push(format!("clear-state {}", id)); }
        } else if let Some(v) = item.strip_prefix("clearState:") {
            let id = unquote(v);
            let id = if id.is_empty() { app_id.clone() } else { id };
            if !id.is_empty() { out.push(format!("clear-state {}", id)); }
        } else if item == "waitForAnimationToEnd" || item.starts_with("waitForAnimationToEnd:") {
            out.push("wait-idle 10".to_string());
        } else if item == "scroll" {
            out.push("swipe 50% 75% 50% 25% 250".to_string());
        } else if item == "back" {
            out.push("button back".to_string());
        } else if item == "stopApp" {
            let id = child_val("appId").unwrap_or_else(|| app_id.clone());
            if !id.is_empty() { out.push(format!("stop-app {}", id)); }
        } else if let Some(v) = item.strip_prefix("stopApp:") {
            let id = unquote(v);
            let id = if id.is_empty() { app_id.clone() } else { id };
            if !id.is_empty() { out.push(format!("stop-app {}", id)); }
        } else if item == "scrollUntilVisible:" {
            let needle = child_val("element")
                .or_else(|| child_val("text"))
                .or_else(|| child_val("id"))
                .unwrap_or_default();
            let dir = child_val("direction").unwrap_or_else(|| "DOWN".into()).to_uppercase();
            if !needle.is_empty() {
                out.push(format!("scroll-until {} {}", dir, needle));
            }
        } else if item == "extendedWaitUntil:" {
            let timeout_ms: u64 = child_val("timeout").and_then(|s| s.parse().ok()).unwrap_or(10000);
            let secs = (timeout_ms / 1000).max(1);
            if let Some(vis) = child_val("visible") {
                if !vis.is_empty() { out.push(format!("wait-for-secs {} {}", secs, vis)); }
            } else if let Some(nvis) = child_val("notVisible") {
                if !nvis.is_empty() { out.push(format!("wait-not-visible {} {}", secs, nvis)); }
            }
        } else if item == "repeat:" {
            let times: usize = child_val("times").and_then(|s| s.parse().ok()).unwrap_or(1).min(50);
            if !nested_cmds.is_empty() {
                let sub_yaml = nested_cmds.join("\n");
                let mut sub_ops = Vec::new();
                parse_maestro_yaml(&sub_yaml, base_dir, depth + 1, &mut sub_ops)?;
                for _ in 0..times {
                    out.extend(sub_ops.iter().cloned());
                }
            }
        } else if let Some(v) = item.strip_prefix("tapOn:") {
            let v = unquote(v);
            if !v.is_empty() {
                if v.starts_with("@e") { out.push(format!("tap {}", v)); }
                else { out.push(format!("tap --label \"{}\"", v)); }
            } else if let Some(id) = child_val("id") {
                out.push(format!("tap --id {}", id));
            } else if let Some(txt) = child_val("text") {
                out.push(format!("tap --label \"{}\"", txt));
            } else if let Some(pt) = child_val("point") {
                if let Some((x, y)) = parse_xy_pair(&pt) {
                    out.push(format!("tap {} {}", x, y));
                }
            }
        } else if let Some(v) = item.strip_prefix("inputText:") {
            out.push(format!("type {}", unquote(v)));
        } else if let Some(v) = item.strip_prefix("pressKey:") {
            out.push(format!("button {}", unquote(v).to_lowercase()));
        } else if let Some(v) = item.strip_prefix("openLink:") {
            out.push(format!("open-url {}", unquote(v)));
        } else if let Some(v) = item.strip_prefix("assertVisible:") {
            let v = unquote(v);
            let needle = if !v.is_empty() { v } else { child_val("text").or_else(|| child_val("id")).unwrap_or_default() };
            if !needle.is_empty() { out.push(format!("assert-visible {}", needle)); }
        } else if let Some(v) = item.strip_prefix("assertNotVisible:") {
            let v = unquote(v);
            let needle = if !v.is_empty() { v } else { child_val("text").or_else(|| child_val("id")).unwrap_or_default() };
            if !needle.is_empty() { out.push(format!("assert-not-visible {}", needle)); }
        } else if let Some(v) = item.strip_prefix("waitFor:") {
            out.push(format!("wait-for {}", unquote(v)));
        } else if let Some(v) = item.strip_prefix("takeScreenshot:") {
            let p = unquote(v);
            let p = if p.ends_with(".png") { p } else { format!("{}.png", p) };
            out.push(format!("screenshot {}", p));
        } else if let Some(v) = item.strip_prefix("sleep:") {
            out.push(format!("sleep {}", unquote(v)));
        } else if let Some(v) = item.strip_prefix("posture:") {
            let p = unquote(v);
            if !p.is_empty() { out.push(format!("posture {}", p)); }
        } else if item == "swipe:" {
            if let (Some(st), Some(en)) = (child_val("start"), child_val("end")) {
                if let (Some((x1, y1)), Some((x2, y2))) = (parse_xy_pair(&st), parse_xy_pair(&en)) {
                    let dur = child_val("duration").unwrap_or_else(|| "250".to_string());
                    out.push(format!("swipe {} {} {} {} {}", x1, y1, x2, y2, dur));
                }
            }
        } else if let Some(v) = item.strip_prefix("runFlow:") {
            let sub = unquote(v);
            let sub = if !sub.is_empty() { sub } else { child_val("file").unwrap_or_default() };
            if !sub.is_empty() {
                let sub_path = base_dir.join(sub);
                expand_flow(&sub_path.to_string_lossy(), depth + 1, out)?;
            }
        } else {
            return Err(format!("Unsupported Maestro YAML op: '{}'", item));
        }
    }
    Ok(())
}

fn expand_flow(file: &str, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    if depth > 8 {
        return Err("include depth limit exceeded (circular include?)".to_string());
    }
    let content = fs::read_to_string(file).map_err(|e| format!("Read {}: {}", file, e))?;
    let base_dir = Path::new(file).parent().unwrap_or_else(|| Path::new("."));
    if file.ends_with(".yaml") || file.ends_with(".yml") {
        return parse_maestro_yaml(&content, base_dir, depth, out);
    }
    for raw in content.lines() {
        let expanded = expand_env_vars(raw);
        let line = expanded.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        if let Some(sub) = line.strip_prefix("include ") {
            let sub_path = base_dir.join(sub.trim());
            expand_flow(&sub_path.to_string_lossy(), depth + 1, out)?;
        } else {
            out.push(line.to_string());
        }
    }
    Ok(())
}

pub fn run_unified_flow(platform: &str, target: &str, file: &str) -> Result<(), String> {
    let mut lines = Vec::new();
    expand_flow(file, 0, &mut lines)?;

    // Fast path for Android pure-input flows (no assertions/waits/screenshots): single ADB TCP stream!
    let can_batch_android = platform == "android"
        && lines.iter().all(|l| {
            let op = l.split_whitespace().next().unwrap_or("");
            matches!(op, "launch" | "swipe" | "type" | "button" | "sleep")
                || (op == "tap" && !l.contains("@e") && !l.contains("--"))
        });
    if can_batch_android {
        return android::run_flow_lines(target, &lines);
    }

    let t0 = Instant::now();
    for (idx, line) in lines.iter().enumerate() {
        let step = idx + 1;
        let parts: Vec<&str> = line.split_whitespace().collect();
        let op = parts[0];
        match op {
            "launch" if parts.len() >= 2 => {
                if platform == "ios" {
                    let st = process::Command::new("xcrun")
                        .args(["simctl", "launch", target, parts[1]])
                        .status()
                        .map_err(|e| e.to_string())?;
                    if !st.success() { return Err(format!("step {} launch failed", step)); }
                } else {
                    android::launch(target, parts[1])?;
                }
            }
            "clear-state" if parts.len() >= 2 => {
                if platform == "ios" {
                    let _ = process::Command::new("xcrun").args(["simctl", "terminate", target, parts[1]]).status();
                } else {
                    android::clear_state(target, parts[1])?;
                }
            }
            "open-url" if parts.len() >= 2 => open_url(platform, target, parts[1])?,
            "screenshot" if parts.len() >= 2 => { let _ = take_screenshot_bytes(platform, target, parts[1])?; }
            "sleep" if parts.len() >= 2 => {
                let ms: u64 = parts[1].parse().unwrap_or(300);
                std::thread::sleep(Duration::from_millis(ms));
            }
            "wait-idle" => {
                let secs: u64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
                let _ = wait_idle(platform, target, secs, 300)?;
            }
            "wait-for" if line.len() > 9 => {
                let needle = line[9..].trim().trim_matches('"');
                let _ = wait_for(platform, target, needle, 10)?;
            }
            "tap" if line.len() > 4 => {
                let (x, y) = resolve_tap_coords(platform, target, &line[4..])?;
                if platform == "ios" { ios::tap(target, x, y)?; } else { android::tap(target, x, y)?; }
            }
            "stop-app" if parts.len() >= 2 => {
                crate::diag::terminate_app(platform, target, parts[1])?;
            }
            "posture" if parts.len() >= 2 => {
                let geom = parts.get(2).copied();
                let _ = crate::diag::set_posture(platform, target, parts[1], geom, None)?;
            }
            "wait-for-secs" if parts.len() >= 3 => {
                let secs: u64 = parts[1].parse().unwrap_or(10);
                let prefix_len = "wait-for-secs ".len() + parts[1].len() + 1;
                let needle = line[prefix_len..].trim().trim_matches('"');
                let _ = wait_for(platform, target, needle, secs)?;
            }
            "wait-not-visible" if parts.len() >= 3 => {
                let secs: u64 = parts[1].parse().unwrap_or(10);
                let prefix_len = "wait-not-visible ".len() + parts[1].len() + 1;
                let needle = line[prefix_len..].trim().trim_matches('"').to_lowercase();
                let start = Instant::now();
                let mut gone = false;
                while start.elapsed() < Duration::from_secs(secs) {
                    let tree = if platform == "ios" { ios::describe_ui(target)? } else { android::describe_ui(target, false)? };
                    if !tree.to_lowercase().contains(&needle) { gone = true; break; }
                    std::thread::sleep(Duration::from_millis(300));
                }
                if !gone { return Err(format!("step {} wait-not-visible '{}' timed out", step, needle)); }
            }
            "scroll-until" if parts.len() >= 3 => {
                let dir = parts[1];
                let prefix_len = "scroll-until ".len() + dir.len() + 1;
                let needle = line[prefix_len..].trim().trim_matches('"').to_lowercase();
                let (sw, sh) = default_screen_dims(platform, target);
                let (x1, y1, x2, y2) = match dir {
                    "UP" => (sw * 0.5, sh * 0.25, sw * 0.5, sh * 0.75),
                    "LEFT" => (sw * 0.8, sh * 0.5, sw * 0.2, sh * 0.5),
                    "RIGHT" => (sw * 0.2, sh * 0.5, sw * 0.8, sh * 0.5),
                    _ => (sw * 0.5, sh * 0.75, sw * 0.5, sh * 0.25),
                };
                let mut found = false;
                for _ in 0..10 {
                    let tree = if platform == "ios" { ios::describe_ui(target)? } else { android::describe_ui(target, false)? };
                    if tree.to_lowercase().contains(&needle) { found = true; break; }
                    if platform == "ios" { ios::swipe(target, x1, y1, x2, y2, 10, 260)?; }
                    else { android::swipe(target, x1, y1, x2, y2, 260)?; }
                    std::thread::sleep(Duration::from_millis(300));
                }
                if !found { return Err(format!("step {} scrollUntilVisible '{}' not found after 10 scrolls", step, needle)); }
            }
            "swipe" if parts.len() >= 5 => {
                let (sw, sh) = default_screen_dims(platform, target);
                let x1 = resolve_coord(parts[1], sw);
                let y1 = resolve_coord(parts[2], sh);
                let x2 = resolve_coord(parts[3], sw);
                let y2 = resolve_coord(parts[4], sh);
                let dur = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(250);
                if platform == "ios" { ios::swipe(target, x1, y1, x2, y2, 10, dur)?; }
                else { android::swipe(target, x1, y1, x2, y2, dur)?; }
            }
            "type" if line.len() > 5 => {
                let txt = &line[5..];
                if platform == "ios" { ios::type_text(target, txt)?; } else { android::type_text(target, txt)?; }
            }
            "button" if parts.len() >= 2 => {
                if platform == "ios" { ios::button(target, parts[1])?; } else { android::button(target, parts[1])?; }
            }
            "describe" => {
                let tree = if platform == "ios" { ios::describe_ui(target)? } else { android::describe_ui(target, false)? };
                println!("  [step {}] describe-ui -> {} bytes", step, tree.len());
            }
            "assert-visible" if line.len() > 15 => {
                let needle = line[15..].trim().trim_matches('"');
                let q = needle.to_lowercase();
                let mut ok = false;
                for attempt in 0..3 {
                    let tree = if platform == "ios" { ios::describe_ui(target)? } else { android::describe_ui(target, false)? };
                    if tree.to_lowercase().contains(&q) { ok = true; break; }
                    if attempt < 2 { std::thread::sleep(Duration::from_millis(250)); }
                }
                if !ok {
                    return Err(format!("step {} assert-visible '{}' FAILED", step, needle));
                }
            }
            "assert-not-visible" if line.len() > 19 => {
                let needle = line[19..].trim().trim_matches('"');
                let tree = if platform == "ios" { ios::describe_ui(target)? } else { android::describe_ui(target, false)? };
                if tree.to_lowercase().contains(&needle.to_lowercase()) {
                    return Err(format!("step {} assert-not-visible '{}' FAILED", step, needle));
                }
            }
            _ => return Err(format!("step {} unknown op: {}", step, line)),
        }
        println!("  ✓ step {:2}: {}", step, line);
    }
    println!("yubi {} flow PASS ({} steps in {:.1} ms)", platform, lines.len(), t0.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn run_test_suite(
    platform: &str,
    target: &str,
    path: &str,
    junit_path: Option<&str>,
    markdown_path: Option<&str>,
    artifacts_dir: Option<&str>,
    dry_run: bool,
) -> Result<(), String> {
    let p = Path::new(path);
    let mut files: Vec<String> = Vec::new();
    if p.is_dir() {
        let entries = fs::read_dir(p).map_err(|e| format!("Read dir {}: {}", path, e))?;
        for ent in entries.flatten() {
            let fp = ent.path();
            if fp.is_file() {
                if let Some(ext) = fp.extension().and_then(|s| s.to_str()) {
                    if matches!(ext, "flow" | "yaml" | "yml") {
                        files.push(fp.to_string_lossy().to_string());
                    }
                }
            }
        }
        files.sort();
    } else if p.is_file() {
        files.push(path.to_string());
    } else {
        return Err(format!("Test path not found: {}", path));
    }

    if files.is_empty() {
        return Err(format!("No .flow/.yaml/.yml test files found in {}", path));
    }

    let suite_start = Instant::now();
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut junit_cases = String::new();
    let mut md_rows = String::new();

    for f in &files {
        let name = Path::new(f).file_name().and_then(|s| s.to_str()).unwrap_or(f);
        let stem = Path::new(f).file_stem().and_then(|s| s.to_str()).unwrap_or("flow");
        let t0 = Instant::now();
        let res = if dry_run {
            let mut expanded = Vec::new();
            expand_flow(f, 0, &mut expanded).map(|_| {
                println!("  [dry-run] {} -> {} expanded steps", name, expanded.len());
                for (i, s) in expanded.iter().enumerate() {
                    println!("    {:2}. {}", i + 1, s);
                }
            })
        } else {
            run_unified_flow(platform, target, f)
        };
        let dt_s = t0.elapsed().as_secs_f64();
        match res {
            Ok(()) => {
                passed += 1;
                println!("PASS  {:<36} ({:.2}s)", name, dt_s);
                junit_cases.push_str(&format!(
                    "  <testcase name=\"{}\" time=\"{:.3}\"/>\n",
                    xml_esc(name),
                    dt_s
                ));
                md_rows.push_str(&format!("| `{}` | ✅ PASS | `{:.2}s` | — |\n", name, dt_s));
            }
            Err(e) => {
                failed += 1;
                eprintln!("FAIL  {:<36} ({:.2}s): {}", name, dt_s, e);
                let mut artifact_note = String::new();
                if let Some(adir) = artifacts_dir {
                    let fdir = Path::new(adir).join(stem);
                    if fs::create_dir_all(&fdir).is_ok() {
                        let shot_p = fdir.join("failure.png");
                        let log_p = fdir.join("logs.txt");
                        let ui_p = fdir.join("ui_tree.txt");
                        if !dry_run {
                            let _ = crate::diag::take_screenshot(platform, target, Some(&shot_p.to_string_lossy()));
                            if let Ok(logs) = crate::diag::fetch_logs(platform, target, None, 40, true) {
                                let _ = fs::write(&log_p, logs);
                            }
                            let tree = if platform == "ios" { ios::describe_ui(target) } else { android::describe_ui(target, false) };
                            if let Ok(t) = tree {
                                let _ = fs::write(&ui_p, t);
                            }
                        }
                        let _ = fs::write(fdir.join("error.txt"), &e);
                        artifact_note = format!(" (artifacts: `{}`)", fdir.display());
                        eprintln!("  ↳ saved failure bundle to {}", fdir.display());
                    }
                }
                junit_cases.push_str(&format!(
                    "  <testcase name=\"{}\" time=\"{:.3}\"><failure message=\"{}\"/></testcase>\n",
                    xml_esc(name),
                    dt_s,
                    xml_esc(&e)
                ));
                md_rows.push_str(&format!(
                    "| `{}` | ❌ FAIL | `{:.2}s` | {}{} |\n",
                    name,
                    dt_s,
                    e.replace('|', "/").replace('\n', " "),
                    artifact_note
                ));
            }
        }
    }

    let total_s = suite_start.elapsed().as_secs_f64();
    println!("----------------------------------------------------");
    println!("yubi test: {}/{} passed, {} failed ({:.2}s)", passed, files.len(), failed, total_s);

    if let Some(jp) = junit_path {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"yubi\" tests=\"{}\" failures=\"{}\" time=\"{:.3}\">\n{}</testsuite>\n",
            files.len(),
            failed,
            total_s,
            junit_cases
        );
        fs::write(jp, xml).map_err(|e| format!("Write JUnit {}: {}", jp, e))?;
        println!("JUnit report saved: {}", jp);
    }

    if let Some(mp) = markdown_path {
        let badge = if failed == 0 { "✅ ALL PASSED" } else { "❌ FAILURES DETECTED" };
        let md = format!(
            "### 指 yubi E2E Report — {} ({}/{} passed in `{:.2}s`)\n\n| Flow | Status | Duration | Notes |\n|---|---|---:|---|\n{}",
            badge, passed, files.len(), total_s, md_rows
        );
        fs::write(mp, md).map_err(|e| format!("Write Markdown {}: {}", mp, e))?;
        println!("PR Markdown report saved: {}", mp);
    }

    if failed > 0 {
        Err(format!("{} test(s) failed", failed))
    } else {
        Ok(())
    }
}
