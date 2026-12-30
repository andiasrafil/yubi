use std::ffi::{CStr, CString};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::raw::{c_char, c_double, c_int};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
extern "C" {
    fn sim_prewarm(udid: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_list_devices_json(err_out: *mut *mut c_char) -> *mut c_char;
    fn sim_tap(udid: *const c_char, x: c_double, y: c_double, err_out: *mut *mut c_char) -> c_int;
    fn sim_swipe(
        udid: *const c_char,
        x1: c_double,
        y1: c_double,
        x2: c_double,
        y2: c_double,
        steps: c_int,
        duration_ms: c_int,
        err_out: *mut *mut c_char,
    ) -> c_int;
    fn sim_button(udid: *const c_char, key_code: c_int, err_out: *mut *mut c_char) -> c_int;
    fn sim_type(udid: *const c_char, text: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_list_apps_text(udid: *const c_char, err_out: *mut *mut c_char) -> *mut c_char;
    fn sim_launch_app(udid: *const c_char, bundle_id: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_terminate_app(udid: *const c_char, bundle_id: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_open_url(udid: *const c_char, url: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_install_app(udid: *const c_char, app_path: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_screenshot(udid: *const c_char, out_path: *const c_char, display_name: *const c_char, err_out: *mut *mut c_char) -> c_int;
    fn sim_describe_ui_json(udid: *const c_char, err_out: *mut *mut c_char) -> *mut c_char;
    fn sim_free_str(p: *mut c_char);
}

#[cfg(target_os = "macos")]
fn take_c_str(p: *mut c_char) -> String {
    if p.is_null() { return String::new(); }
    let s = unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() };
    unsafe { sim_free_str(p) };
    s
}

pub fn sock_path(udid: &str) -> String {
    format!("/tmp/yubi-{}.sock", udid)
}

fn try_daemon_path(sp: &str, line: &str) -> Option<Result<String, String>> {
    if !Path::new(sp).exists() { return None; }
    let mut stream = UnixStream::connect(sp).ok()?;
    writeln!(stream, "{}", line).ok()?;
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp).ok()?;
    let resp = resp.trim_end_matches(['\r', '\n']);
    if let Some(rest) = resp.strip_prefix("OK ") { Some(Ok(rest.to_string())) }
    else if resp == "OK" { Some(Ok(String::new())) }
    else if let Some(err) = resp.strip_prefix("ERR ") { Some(Err(err.to_string())) }
    else { Some(Ok(resp.to_string())) }
}

fn try_daemon(udid: &str, line: &str) -> Option<Result<String, String>> {
    try_daemon_path(&sock_path(udid), line)
}

fn try_any_ios_daemon(line: &str) -> Option<Result<String, String>> {
    let entries = fs::read_dir("/tmp").ok()?;
    for ent in entries.flatten() {
        let name = ent.file_name();
        let s = name.to_string_lossy();
        if let Some(inner) = s.strip_prefix("yubi-").and_then(|x| x.strip_suffix(".sock")) {
            if inner.len() == 36 && inner.chars().filter(|&c| c == '-').count() == 4 {
                if let Some(res) = try_daemon_path(&ent.path().to_string_lossy(), line) {
                    return Some(res);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub fn list_devices_json_direct() -> Result<String, String> {
    let mut err: *mut c_char = std::ptr::null_mut();
    let ptr = unsafe { sim_list_devices_json(&mut err) };
    if ptr.is_null() { return Err(take_c_str(err)); }
    Ok(take_c_str(ptr))
}

#[cfg(target_os = "macos")]
pub fn list_devices_json() -> Result<String, String> {
    if let Some(Ok(j)) = try_any_ios_daemon("DEVICES") {
        return Ok(j);
    }
    list_devices_json_direct()
}

#[cfg(not(target_os = "macos"))]
pub fn list_devices_json() -> Result<String, String> {
    Ok("[]".to_string())
}

#[cfg(target_os = "macos")]
pub fn prewarm_direct(udid: &str) -> Result<(), String> {
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_prewarm(c.as_ptr(), &mut err) } != 0 { return Err(take_c_str(err)); }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn list_apps_direct(udid: &str) -> Result<String, String> {
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    let ptr = unsafe { sim_list_apps_text(c.as_ptr(), &mut err) };
    if ptr.is_null() { return Err(take_c_str(err)); }
    Ok(take_c_str(ptr))
}

#[cfg(target_os = "macos")]
pub fn launch_app_direct(udid: &str, bundle_id: &str) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let cb = CString::new(bundle_id).map_err(|_| "invalid bundle_id".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_launch_app(cu.as_ptr(), cb.as_ptr(), &mut err) } != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn terminate_app_direct(udid: &str, bundle_id: &str) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let cb = CString::new(bundle_id).map_err(|_| "invalid bundle_id".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_terminate_app(cu.as_ptr(), cb.as_ptr(), &mut err) } != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn open_url_direct(udid: &str, url: &str) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let cl = CString::new(url).map_err(|_| "invalid url".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_open_url(cu.as_ptr(), cl.as_ptr(), &mut err) } != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn install_app_direct(udid: &str, app_path: &str) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let cp = CString::new(app_path).map_err(|_| "invalid app_path".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_install_app(cu.as_ptr(), cp.as_ptr(), &mut err) } != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn tap_direct(udid: &str, x: f64, y: f64) -> Result<(), String> {
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_tap(c.as_ptr(), x, y, &mut err) } != 0 { return Err(take_c_str(err)); }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn swipe_direct(udid: &str, x1: f64, y1: f64, x2: f64, y2: f64, steps: i32, dur_ms: i32) -> Result<(), String> {
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_swipe(c.as_ptr(), x1, y1, x2, y2, steps, dur_ms, &mut err) } != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn type_direct(udid: &str, text: &str) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let ct = CString::new(text).map_err(|_| "invalid text".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_type(cu.as_ptr(), ct.as_ptr(), &mut err) } != 0 { return Err(take_c_str(err)); }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn button_direct(udid: &str, name: &str) -> Result<(), String> {
    let code = match name {
        "home" => 1,
        "lock" | "power" => 2,
        "siri" => 3,
        "volume-up" => 4,
        "volume-down" => 5,
        _ => return Err(format!("Unknown iOS button '{}'", name)),
    };
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    if unsafe { sim_button(c.as_ptr(), code, &mut err) } != 0 { return Err(take_c_str(err)); }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn describe_direct(udid: &str) -> Result<String, String> {
    let c = CString::new(udid).map_err(|_| "invalid udid".to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    let ptr = unsafe { sim_describe_ui_json(c.as_ptr(), &mut err) };
    if ptr.is_null() { return Err(take_c_str(err)); }
    Ok(take_c_str(ptr))
}

pub fn screenshot_direct(udid: &str, out_path: &str, display: Option<&str>) -> Result<(), String> {
    let cu = CString::new(udid).map_err(|e| e.to_string())?;
    let cp = CString::new(out_path).map_err(|e| e.to_string())?;
    let cd = CString::new(display.unwrap_or("")).map_err(|e| e.to_string())?;
    let mut err: *mut c_char = std::ptr::null_mut();
    let rc = unsafe { sim_screenshot(cu.as_ptr(), cp.as_ptr(), cd.as_ptr(), &mut err) };
    if rc != 0 {
        return Err(take_c_str(err));
    }
    Ok(())
}

pub fn screenshot(udid: &str, out_path: &str, display: Option<&str>) -> Result<(), String> {
    let disp = display.unwrap_or("primary");
    if let Some(res) = try_daemon(udid, &format!("SHOT {} {}", disp, out_path)) {
        if res.is_ok() {
            return Ok(());
        }
    }
    screenshot_direct(udid, out_path, display)
}

pub fn tap(udid: &str, x: f64, y: f64) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("TAP {} {}", x, y)) { return res.map(|_| ()); }
    tap_direct(udid, x, y)
}

pub fn swipe(udid: &str, x1: f64, y1: f64, x2: f64, y2: f64, steps: i32, dur_ms: i32) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("SWIPE {} {} {} {} {} {}", x1, y1, x2, y2, steps, dur_ms)) {
        return res.map(|_| ());
    }
    swipe_direct(udid, x1, y1, x2, y2, steps, dur_ms)
}

pub fn type_text(udid: &str, text: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("TYPE {}", text)) { return res.map(|_| ()); }
    type_direct(udid, text)
}

pub fn button(udid: &str, name: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("BUTTON {}", name)) { return res.map(|_| ()); }
    button_direct(udid, name)
}

pub fn list_apps(udid: &str) -> Result<String, String> {
    if let Some(res) = try_daemon(udid, "LIST_APPS") {
        return res.map(|s| s.replace('\x1f', "\n"));
    }
    list_apps_direct(udid)
}

pub fn launch_app(udid: &str, bundle_id: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("LAUNCH {}", bundle_id)) { return res.map(|_| ()); }
    launch_app_direct(udid, bundle_id)
}

pub fn terminate_app(udid: &str, bundle_id: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("TERMINATE {}", bundle_id)) { return res.map(|_| ()); }
    terminate_app_direct(udid, bundle_id)
}

pub fn open_url(udid: &str, url: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("OPEN_URL {}", url)) { return res.map(|_| ()); }
    open_url_direct(udid, url)
}

pub fn install_app(udid: &str, app_path: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(udid, &format!("INSTALL {}", app_path)) { return res.map(|_| ()); }
    install_app_direct(udid, app_path)
}

pub fn describe_ui(udid: &str) -> Result<String, String> {
    let raw = if let Some(res) = try_daemon(udid, "DESCRIBE") {
        res?
    } else {
        describe_direct(udid)?
    };
    let refs_list = parse_ios_ax_json(&raw);
    if refs_list.is_empty() {
        return Ok(raw);
    }
    crate::refs::save_refs(udid, &refs_list);
    Ok(crate::refs::format_refs(&refs_list))
}

fn find_json_key(bytes: &[u8], key: &[u8]) -> Option<usize> {
    let mut i = 0;
    let klen = key.len();
    while i + klen + 3 < bytes.len() {
        if bytes[i] == b'"'
            && &bytes[i + 1..i + 1 + klen] == key
            && bytes[i + 1 + klen] == b'"'
            && bytes[i + 2 + klen] == b':'
        {
            return Some(i + 3 + klen);
        }
        i += 1;
    }
    None
}

fn json_str_field(obj: &str, key: &str) -> String {
    let bytes = obj.as_bytes();
    let Some(mut p) = find_json_key(bytes, key.as_bytes()) else { return String::new(); };
    if p >= bytes.len() || bytes[p] != b'"' { return String::new(); }
    p += 1;
    let rest = &obj[p..];
    let mut out = String::new();
    let mut esc = false;
    for c in rest.chars() {
        if esc {
            out.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn json_int_field(obj: &str, key: &str) -> i32 {
    let bytes = obj.as_bytes();
    let Some(mut p) = find_json_key(bytes, key.as_bytes()) else { return 0; };
    while p < bytes.len() && bytes[p] == b' ' { p += 1; }
    let neg = if p < bytes.len() && bytes[p] == b'-' { p += 1; true } else { false };
    let mut v: i32 = 0;
    while p < bytes.len() && bytes[p].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((bytes[p] - b'0') as i32);
        p += 1;
    }
    if neg { -v } else { v }
}

fn parse_ios_ax_json(json: &str) -> Vec<crate::refs::UiRef> {
    let mut out = Vec::new();
    let mut idx = 1usize;
    let bytes = json.as_bytes();
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        // Scan balanced top-level element object { ... } (handles nested "frame":{...} & strings)
        let start = i;
        let mut depth = 0i32;
        let mut in_str = false;
        let mut esc = false;
        while i < n {
            let b = bytes[i];
            if in_str {
                if esc {
                    esc = false;
                } else if b == b'\\' {
                    esc = true;
                } else if b == b'"' {
                    in_str = false;
                }
            } else if b == b'"' {
                in_str = true;
            } else if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            i += 1;
        }
        let chunk = &json[start..i];
        if !chunk.contains("\"frame\"") {
            continue;
        }
        let x = json_int_field(chunk, "x");
        let y = json_int_field(chunk, "y");
        let w = json_int_field(chunk, "width");
        let h = json_int_field(chunk, "height");
        if w <= 0 || h <= 0 { continue; }
        let role = json_str_field(chunk, "role");
        let id = json_str_field(chunk, "identifier");
        let label = json_str_field(chunk, "label");
        if id.is_empty() && label.is_empty() { continue; }
        let short_role = role.strip_prefix("AX").unwrap_or(&role).to_lowercase();
        out.push(crate::refs::UiRef {
            ref_id: format!("@e{}", idx),
            role: if short_role.is_empty() { "elem".into() } else { short_role },
            id,
            label,
            cx: x + w / 2,
            cy: y + h / 2,
            bounds: [x, y, x + w, y + h],
        });
        idx += 1;
    }
    out
}

pub fn stop_daemon(udid: &str) -> Result<String, String> {
    match try_daemon(udid, "STOP") {
        Some(Ok(_)) => Ok("stopped".to_string()),
        Some(Err(e)) => Err(e),
        None => Ok("not running".to_string()),
    }
}

pub fn serve(udid: &str) -> Result<(), String> {
    let sp = sock_path(udid);
    let _ = fs::remove_file(&sp);
    // Pre-warm CoreSimulator + SimDevice + screen points + IndigoHIDClient so 1st command is instant
    let _ = prewarm_direct(udid);
    let listener = UnixListener::bind(&sp).map_err(|e| format!("bind {}: {}", sp, e))?;
    println!("yubi daemon ready on {}", sp);
    'accept: for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let Ok(cloned) = stream.try_clone() else { continue };
        let mut reader = BufReader::new(cloned);
        let mut line = String::new();
        // Keep-alive loop: handles both single-command clients and pipelined multi-command clients
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.is_empty() { continue; }
            match parts[0] {
                "PING" => { let _ = writeln!(stream, "OK pong"); }
                "STOP" => { let _ = writeln!(stream, "OK stopping"); let _ = fs::remove_file(&sp); break 'accept; }
                "DEVICES" => match list_devices_json_direct() {
                    Ok(j) => { let _ = writeln!(stream, "OK {}", j); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                },
                "LIST_APPS" => match list_apps_direct(udid) {
                    Ok(txt) => { let _ = writeln!(stream, "OK {}", txt.replace('\n', "\x1f")); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                },
                "LAUNCH" if parts.len() >= 2 => match launch_app_direct(udid, parts[1]) {
                    Ok(()) => { let _ = writeln!(stream, "OK"); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                },
                "TERMINATE" if parts.len() >= 2 => match terminate_app_direct(udid, parts[1]) {
                    Ok(()) => { let _ = writeln!(stream, "OK"); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                },
                "OPEN_URL" if line.len() > 9 => {
                    let url = line[9..].trim();
                    match open_url_direct(udid, url) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "INSTALL" if line.len() > 8 => {
                    let p = line[8..].trim();
                    match install_app_direct(udid, p) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "TAP" if parts.len() >= 3 => {
                    let x = parts[1].parse().unwrap_or(0.0);
                    let y = parts[2].parse().unwrap_or(0.0);
                    match tap_direct(udid, x, y) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "SWIPE" if parts.len() >= 5 => {
                    let x1 = parts[1].parse().unwrap_or(0.0);
                    let y1 = parts[2].parse().unwrap_or(0.0);
                    let x2 = parts[3].parse().unwrap_or(0.0);
                    let y2 = parts[4].parse().unwrap_or(0.0);
                    let steps = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(8);
                    let dur = parts.get(6).and_then(|s| s.parse().ok()).unwrap_or(180);
                    match swipe_direct(udid, x1, y1, x2, y2, steps, dur) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "TYPE" if line.len() > 5 => {
                    let txt = line[5..].trim_end_matches(['\r', '\n']);
                    match type_direct(udid, txt) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "BUTTON" if parts.len() >= 2 => {
                    match button_direct(udid, parts[1]) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "SHOT" if parts.len() >= 3 => {
                    let disp = parts[1];
                    let path = line
                        .splitn(3, ' ')
                        .nth(2)
                        .unwrap_or("")
                        .trim_end_matches(['\r', '\n']);
                    match screenshot_direct(udid, path, if disp.is_empty() { None } else { Some(disp) }) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                }
                "DESCRIBE" => match describe_direct(udid) {
                    Ok(j) => { let _ = writeln!(stream, "OK {}", j); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                },
                _ => { let _ = writeln!(stream, "ERR unknown command"); }
            }
            let _ = stream.flush();
        }
    }
    Ok(())
}

#[allow(dead_code)]
pub fn run_flow(udid: &str, file: &str) -> Result<(), String> {
    let content = fs::read_to_string(file).map_err(|e| format!("Read {}: {}", file, e))?;
    let t0 = Instant::now();
    let mut step_no = 0usize;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        step_no += 1;
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "launch" if parts.len() >= 2 => {
                launch_app_direct(udid, parts[1]).map_err(|e| format!("step {} launch failed: {}", step_no, e))?;
            }
            "sleep" if parts.len() >= 2 => {
                let ms: u64 = parts[1].parse().unwrap_or(300);
                std::thread::sleep(Duration::from_millis(ms));
            }
            "tap" if parts.len() >= 3 => {
                tap_direct(udid, parts[1].parse().unwrap_or(0.0), parts[2].parse().unwrap_or(0.0))?;
            }
            "swipe" if parts.len() >= 5 => {
                let dur = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(250);
                swipe_direct(
                    udid,
                    parts[1].parse().unwrap_or(0.0),
                    parts[2].parse().unwrap_or(0.0),
                    parts[3].parse().unwrap_or(0.0),
                    parts[4].parse().unwrap_or(0.0),
                    10,
                    dur,
                )?;
            }
            "type" if line.len() > 5 => {
                type_direct(udid, &line[5..])?;
            }
            "button" if parts.len() >= 2 => {
                button_direct(udid, parts[1])?;
            }
            "describe" => {
                let j = describe_direct(udid)?;
                println!("  [step {}] describe-ui -> {} bytes", step_no, j.len());
            }
            _ => return Err(format!("step {} unknown op: {}", step_no, line)),
        }
        println!("  ✓ step {:2}: {}", step_no, line);
    }
    println!("yubi ios flow PASS ({} steps in {:.1} ms)", step_no, t0.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}
