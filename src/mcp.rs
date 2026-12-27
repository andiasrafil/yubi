use crate::{android, diag, flow, ios, map, record, refs, slim};
use std::io::{self, BufRead, Write};

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn extract_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let pos = json.find(&needle)?;
    let rest = &json[pos + needle.len()..];
    let colon = rest.find(':')?;
    let val = rest[colon + 1..].trim_start();
    let stripped = val.strip_prefix('"')?;
    let mut out = String::new();
    let mut esc = false;
    for c in stripped.chars() {
        if esc {
            match c {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                o => out.push(o),
            }
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

fn extract_num(json: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{}\"", key);
    let pos = json.find(&needle)?;
    let rest = &json[pos + needle.len()..];
    let colon = rest.find(':')?;
    let val = rest[colon + 1..].trim_start();
    let num: String = val.chars().take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.').collect();
    num.parse::<f64>().ok()
}

fn extract_id(json: &str) -> String {
    if let Some(s) = extract_str(json, "id") {
        return format!("\"{}\"", json_escape(&s));
    }
    if let Some(n) = extract_num(json, "id") {
        return format!("{}", n as i64);
    }
    "null".to_string()
}

fn is_ios(target: &str) -> bool {
    target.len() == 36 && target.chars().filter(|&c| c == '-').count() == 4
}

fn tools_schema() -> &'static str {
    r#"{"tools":[
{"name":"yubi_devices","description":"List connected iOS Simulators and Android Emulators","inputSchema":{"type":"object","properties":{}}},
{"name":"yubi_tap","description":"Tap by x/y coordinates, @eN ref, or element label on iOS Simulator or Android Emulator","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"},"ref":{"type":"string"},"label":{"type":"string"}},"required":["target"]}},
{"name":"yubi_swipe","description":"Swipe on iOS Simulator or Android Emulator","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"x1":{"type":"number"},"y1":{"type":"number"},"x2":{"type":"number"},"y2":{"type":"number"},"duration":{"type":"number"}},"required":["target","x1","y1","x2","y2"]}},
{"name":"yubi_type","description":"Type text on iOS Simulator or Android Emulator","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"text":{"type":"string"}},"required":["target","text"]}},
{"name":"yubi_button","description":"Press hardware/nav button (home, back, lock, recents, enter)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"button":{"type":"string"}},"required":["target","button"]}},
{"name":"yubi_describe_ui","description":"Capture UI accessibility tree with compact @e1 refs","inputSchema":{"type":"object","properties":{"target":{"type":"string"}},"required":["target"]}},
{"name":"yubi_screenshot","description":"Capture PNG screenshot of iOS Simulator or Android Emulator","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"path":{"type":"string"}},"required":["target"]}},
{"name":"yubi_map","description":"Save, list, or navigate to a saved semantic feature map (.yubi/maps)","inputSchema":{"type":"object","properties":{"action":{"type":"string"},"feature":{"type":"string"},"target":{"type":"string"},"deep_link":{"type":"string"}},"required":["action"]}},
{"name":"yubi_logs","description":"Fetch recent error/crash logs for target simulator or emulator (saves full lossless log to /tmp)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"app":{"type":"string"},"lines":{"type":"number"},"errors_only":{"type":"boolean"}},"required":["target"]}},
{"name":"yubi_sentei","description":"Prune non-core simulator daemons or Android bloatware to cut RAM, or APFS CoW clone a simulator/AVD preserving Keychain & Passkeys (set clone_name)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"profile":{"type":"string"},"keep":{"type":"string"},"off":{"type":"boolean"},"clone_name":{"type":"string"},"shutdown":{"type":"boolean"}},"required":["target"]}},
{"name":"yubi_wait_idle","description":"Wait until screen pixels stabilize","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"timeout":{"type":"number"}},"required":["target"]}},
{"name":"yubi_open_url","description":"Open deep link URL on target","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"url":{"type":"string"}},"required":["target","url"]}},
{"name":"yubi_install_app","description":"Install .app bundle (iOS) or .apk (Android emulator / USB/Wi-Fi device)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"path":{"type":"string"}},"required":["target","path"]}},
{"name":"yubi_launch_app","description":"Launch app by bundleId (iOS) or package name (Android)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"app_id":{"type":"string"}},"required":["target","app_id"]}},
{"name":"yubi_terminate_app","description":"Force-stop / terminate an app on target","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"app_id":{"type":"string"}},"required":["target","app_id"]}},
{"name":"yubi_list_apps","description":"List installed 3rd-party apps on target","inputSchema":{"type":"object","properties":{"target":{"type":"string"}},"required":["target"]}},
{"name":"yubi_flow","description":"Execute a Maestro-compatible .yaml or .flow E2E script (supports scrollUntilVisible, repeat, extendedWaitUntil)","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"file":{"type":"string"}},"required":["target","file"]}},
{"name":"yubi_clipboard","description":"Get or set device clipboard text","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"text":{"type":"string"}},"required":["target"]}},
{"name":"yubi_posture","description":"Change foldable device posture (folded, unfolded, half) or screen geometry (WxH[@scale]) for responsive UI validation","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"mode":{"type":"string"},"geometry":{"type":"string"},"display":{"type":"string"}},"required":["target","mode"]}},
{"name":"yubi_record","description":"Record agent UI actions and export as a deterministic zero-LLM Maestro .yaml flow (action: start | status | export | stop)","inputSchema":{"type":"object","properties":{"action":{"type":"string"},"app_id":{"type":"string"},"path":{"type":"string"}},"required":["action"]}}
]}"#
}

fn handle_tool_call(req: &str) -> Result<String, String> {
    let name = extract_str(req, "name").ok_or_else(|| "missing tool name".to_string())?;
    let target = extract_str(req, "target").unwrap_or_default();
    let plat = if is_ios(&target) { "ios" } else { "android" };

    match name.as_str() {
        "yubi_devices" => {
            let ios_d = ios::list_devices_json().unwrap_or_else(|e| e);
            let and_d = android::list_devices().unwrap_or_else(|e| e);
            Ok(format!("iOS: {}\nAndroid:\n{}", ios_d, and_d))
        }
        "yubi_tap" => {
            let (x, y, rec_kind, rec_val) = if let Some(ref_id) = extract_str(req, "ref") {
                let cached = refs::load_refs(&target);
                let (cx, cy) = refs::find_by_ref(&cached, &ref_id).ok_or_else(|| format!("Ref '{}' not found", ref_id))?;
                let meta = cached.iter().find(|e| e.ref_id == ref_id);
                if let Some(m) = meta {
                    if !m.id.is_empty() { (cx, cy, "tap_id", m.id.clone()) }
                    else if !m.label.is_empty() { (cx, cy, "tap_label", m.label.clone()) }
                    else { (cx, cy, "tap_xy", format!("{:.0}, {:.0}", cx, cy)) }
                } else {
                    (cx, cy, "tap_xy", format!("{:.0}, {:.0}", cx, cy))
                }
            } else if let Some(lbl) = extract_str(req, "label") {
                let mut cached = refs::load_refs(&target);
                if refs::find_by_label(&cached, &lbl).is_none() {
                    let _ = if plat == "ios" { ios::describe_ui(&target) } else { android::describe_ui(&target, true) };
                    cached = refs::load_refs(&target);
                }
                let (cx, cy) = refs::find_by_label(&cached, &lbl).ok_or_else(|| format!("Label '{}' not found", lbl))?;
                (cx, cy, "tap_label", lbl)
            } else {
                let x = extract_num(req, "x").ok_or("missing x (or ref/label)")?;
                let y = extract_num(req, "y").ok_or("missing y")?;
                (x, y, "tap_xy", format!("{:.0}, {:.0}", x, y))
            };
            if plat == "ios" { ios::tap(&target, x, y)?; } else { android::tap(&target, x, y)?; }
            record::log_step(rec_kind, &rec_val);
            Ok(format!("Tapped ({:.0}, {:.0}) on {}", x, y, target))
        }
        "yubi_swipe" => {
            let x1 = extract_num(req, "x1").ok_or("missing x1")?;
            let y1 = extract_num(req, "y1").ok_or("missing y1")?;
            let x2 = extract_num(req, "x2").ok_or("missing x2")?;
            let y2 = extract_num(req, "y2").ok_or("missing y2")?;
            let dur = extract_num(req, "duration").unwrap_or(250.0) as i32;
            if plat == "ios" { ios::swipe(&target, x1, y1, x2, y2, 10, dur)?; }
            else { android::swipe(&target, x1, y1, x2, y2, dur)?; }
            record::log_step("swipe", &format!("{:.0},{:.0},{:.0},{:.0},{}", x1, y1, x2, y2, dur));
            Ok("Swiped".to_string())
        }
        "yubi_type" => {
            let txt = extract_str(req, "text").ok_or("missing text")?;
            if plat == "ios" { ios::type_text(&target, &txt)?; } else { android::type_text(&target, &txt)?; }
            record::log_step("type", &txt);
            Ok(format!("Typed '{}'", txt))
        }
        "yubi_button" => {
            let btn = extract_str(req, "button").unwrap_or_else(|| "home".to_string());
            if plat == "ios" { ios::button(&target, &btn)?; } else { android::button(&target, &btn)?; }
            record::log_step("button", &btn);
            Ok(format!("Pressed {}", btn))
        }
        "yubi_describe_ui" => {
            if plat == "ios" { ios::describe_ui(&target) } else { android::describe_ui(&target, true) }
        }
        "yubi_screenshot" => {
            let path = extract_str(req, "path");
            diag::take_screenshot(plat, &target, path.as_deref())
        }
        "yubi_map" => {
            let action = extract_str(req, "action").unwrap_or_else(|| "list".into());
            let feature = extract_str(req, "feature").unwrap_or_default();
            let dl = extract_str(req, "deep_link");
            match action.as_str() {
                "list" => map::list_features(),
                "save" => map::save_feature(plat, &target, &feature, &[], dl.as_deref()),
                "goto" => map::goto_feature(plat, &target, &feature),
                _ => Err(format!("Unknown yubi_map action '{}'", action)),
            }
        }
        "yubi_logs" => {
            let app = extract_str(req, "app");
            let lines = extract_num(req, "lines").unwrap_or(40.0) as usize;
            let errors_only = !req.contains("\"errors_only\":false");
            diag::fetch_logs(plat, &target, app.as_deref(), lines, errors_only)
        }
        "yubi_sentei" => {
            if let Some(cname) = extract_str(req, "clone_name") {
                let sd = req.contains("\"shutdown\":true");
                return slim::clone_simulator(plat, &target, &cname, sd);
            }
            let profile = extract_str(req, "profile").unwrap_or_else(|| "yubi".into());
            let keep = extract_str(req, "keep");
            let off = req.contains("\"off\":true");
            slim::run_slim(plat, &target, &profile, keep.as_deref(), !off, false, None, false)?;
            Ok(format!("Sentei ({}) applied to {} [profile={}]", if off { "off" } else { "on" }, target, profile))
        }
        "yubi_wait_idle" => {
            let secs = extract_num(req, "timeout").unwrap_or(10.0) as u64;
            let ms = flow::wait_idle(plat, &target, secs, 300)?;
            Ok(format!("Screen idle after {} ms", ms))
        }
        "yubi_open_url" => {
            let url = extract_str(req, "url").ok_or("missing url")?;
            flow::open_url(plat, &target, &url)?;
            Ok(format!("Opened {}", url))
        }
        "yubi_install_app" => {
            let path = extract_str(req, "path").ok_or("missing path")?;
            diag::install_app(plat, &target, &path)
        }
        "yubi_launch_app" => {
            let app_id = extract_str(req, "app_id").ok_or("missing app_id")?;
            let res = diag::launch_app(plat, &target, &app_id)?;
            record::log_step("launch", &app_id);
            Ok(res)
        }
        "yubi_terminate_app" => {
            let app_id = extract_str(req, "app_id").ok_or("missing app_id")?;
            diag::terminate_app(plat, &target, &app_id)
        }
        "yubi_list_apps" => diag::list_apps(plat, &target),
        "yubi_flow" => {
            let file = extract_str(req, "file").ok_or("missing file")?;
            flow::run_unified_flow(plat, &target, &file)?;
            Ok(format!("Flow PASS: {}", file))
        }
        "yubi_clipboard" => {
            let txt = extract_str(req, "text");
            diag::clipboard(plat, &target, txt.as_deref())
        }
        "yubi_posture" => {
            let mode = extract_str(req, "mode").ok_or("missing mode (folded|unfolded|half|geometry)")?;
            let geom = extract_str(req, "geometry");
            let disp = extract_str(req, "display");
            let res = diag::set_posture(plat, &target, &mode, geom.as_deref(), disp.as_deref())?;
            record::log_step("posture", &mode);
            Ok(res)
        }
        "yubi_record" => {
            let action = extract_str(req, "action").unwrap_or_else(|| "status".into());
            match action.as_str() {
                "start" => record::start(extract_str(req, "app_id").as_deref()),
                "status" => Ok(record::status()),
                "stop" => record::stop(),
                "export" => {
                    let path = extract_str(req, "path").unwrap_or_else(|| "recorded_flow.yaml".into());
                    record::export_yaml(&path, false)
                }
                _ => Err(format!("Unknown yubi_record action '{}'", action)),
            }
        }
        _ => Err(format!("Unknown tool '{}'", name)),
    }
}

pub fn serve_stdio() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() { continue; }

        let method = extract_str(trimmed, "method").unwrap_or_default();
        let id = extract_id(trimmed);

        let resp = match method.as_str() {
            "initialize" => format!(
                r#"{{"jsonrpc":"2.0","id":{},"result":{{"protocolVersion":"2024-11-05","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"yubi","version":"0.5.0"}}}}}}"#,
                id
            ),
            "notifications/initialized" => continue,
            "tools/list" => format!(
                r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#,
                id,
                tools_schema().replace('\n', "")
            ),
            "tools/call" => match handle_tool_call(trimmed) {
                Ok(text) => format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"content":[{{"type":"text","text":"{}"}}]}}}}"#,
                    id,
                    json_escape(&text)
                ),
                Err(e) => format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"isError":true,"content":[{{"type":"text","text":"{}"}}]}}}}"#,
                    id,
                    json_escape(&e)
                ),
            },
            _ => format!(
                r#"{{"jsonrpc":"2.0","id":{},"error":{{"code":-32601,"message":"Method not found"}}}}"#,
                id
            ),
        };
        let _ = writeln!(stdout, "{}", resp);
        let _ = stdout.flush();
    }
}
