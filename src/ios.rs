use std::ffi::{CStr, CString};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::raw::{c_char, c_double, c_int};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
extern "C" {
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

fn try_daemon(udid: &str, line: &str) -> Option<Result<String, String>> {
    let sp = sock_path(udid);
    if !Path::new(&sp).exists() { return None; }
    let mut stream = UnixStream::connect(&sp).ok()?;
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

#[cfg(target_os = "macos")]
pub fn list_devices_json() -> Result<String, String> {
    let mut err: *mut c_char = std::ptr::null_mut();
    let ptr = unsafe { sim_list_devices_json(&mut err) };
    if ptr.is_null() { return Err(take_c_str(err)); }
    Ok(take_c_str(ptr))
}

#[cfg(not(target_os = "macos"))]
pub fn list_devices_json() -> Result<String, String> {
    Ok("[]".to_string())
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

fn json_str_field(obj: &str, key: &str) -> String {
    let needle = format!("\"{}\":\"", key);
    let Some(pos) = obj.find(&needle) else { return String::new(); };
    let rest = &obj[pos + needle.len()..];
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
    let needle = format!("\"{}\":", key);
    let Some(pos) = obj.find(&needle) else { return 0; };
    let rest = obj[pos + needle.len()..].trim_start();
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    num.parse().unwrap_or(0)
}

fn parse_ios_ax_json(json: &str) -> Vec<crate::refs::UiRef> {
    let mut out = Vec::new();
    let mut idx = 1usize;
    for chunk in json.split("{\"frame\":") {
        if !chunk.contains("\"role\"") && !chunk.contains("\"label\"") {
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
    let _ = list_devices_json()?;
    let listener = UnixListener::bind(&sp).map_err(|e| format!("bind {}: {}", sp, e))?;
    println!("yubi daemon ready on {}", sp);
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() { continue; }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() { continue; }
        match parts[0] {
            "PING" => { let _ = writeln!(stream, "OK pong"); }
            "STOP" => { let _ = writeln!(stream, "OK stopping"); let _ = fs::remove_file(&sp); break; }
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
                let steps = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(10);
                let dur = parts.get(6).and_then(|s| s.parse().ok()).unwrap_or(250);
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
            "DESCRIBE" => match describe_direct(udid) {
                Ok(j) => { let _ = writeln!(stream, "OK {}", j); }
                Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
            },
            _ => { let _ = writeln!(stream, "ERR unknown command"); }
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
                let st = process::Command::new("xcrun")
                    .args(["simctl", "launch", udid, parts[1]])
                    .status()
                    .map_err(|e| e.to_string())?;
                if !st.success() { return Err(format!("step {} launch failed", step_no)); }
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
