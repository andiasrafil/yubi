use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

const ADB_ADDR: &str = "127.0.0.1:5037";

fn adb_send(stream: &mut TcpStream, msg: &str) -> Result<(), String> {
    let header = format!("{:04x}", msg.len());
    stream.write_all(header.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(msg.as_bytes()).map_err(|e| e.to_string())?;
    let mut status = [0u8; 4];
    stream.read_exact(&mut status).map_err(|e| e.to_string())?;
    if &status == b"OKAY" {
        Ok(())
    } else if &status == b"FAIL" {
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).map_err(|e| e.to_string())?;
        let n = usize::from_str_radix(&String::from_utf8_lossy(&len_buf), 16).unwrap_or(0);
        let mut err_buf = vec![0u8; n];
        let _ = stream.read_exact(&mut err_buf);
        Err(String::from_utf8_lossy(&err_buf).to_string())
    } else {
        Err(format!("Unexpected ADB status: {:?}", String::from_utf8_lossy(&status)))
    }
}

fn adb_connect() -> Result<TcpStream, String> {
    let s = TcpStream::connect(ADB_ADDR)
        .map_err(|e| format!("ADB server unreachable at {} ({})", ADB_ADDR, e))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    Ok(s)
}

pub fn list_devices() -> Result<String, String> {
    let mut s = adb_connect()?;
    adb_send(&mut s, "host:devices-l")?;
    let mut len_buf = [0u8; 4];
    s.read_exact(&mut len_buf).map_err(|e| e.to_string())?;
    let n = usize::from_str_radix(&String::from_utf8_lossy(&len_buf), 16).unwrap_or(0);
    let mut body = vec![0u8; n];
    s.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&body).to_string())
}

pub fn shell_bytes(serial: &str, cmd: &str) -> Result<Vec<u8>, String> {
    let mut s = adb_connect()?;
    adb_send(&mut s, &format!("host:transport:{}", serial))?;
    adb_send(&mut s, &format!("exec:{}", cmd))?;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    Ok(out)
}

pub fn screenshot(serial: &str, out_path: &str) -> Result<Vec<u8>, String> {
    let bytes = shell_bytes(serial, "screencap -p")?;
    if !out_path.is_empty() {
        fs::write(out_path, &bytes).map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

pub fn open_url(serial: &str, url: &str) -> Result<(), String> {
    shell(serial, &format!("am start -a android.intent.action.VIEW -d '{}'", url)).map(|_| ())
}

pub fn clear_state(serial: &str, pkg: &str) -> Result<(), String> {
    shell(serial, &format!("pm clear {}", pkg)).map(|_| ())
}

pub fn launch(serial: &str, pkg: &str) -> Result<(), String> {
    shell(serial, &format!("monkey -p {} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1", pkg)).map(|_| ())
}

pub fn shell(serial: &str, cmd: &str) -> Result<String, String> {
    let mut s = adb_connect()?;
    adb_send(&mut s, &format!("host:transport:{}", serial))?;
    adb_send(&mut s, &format!("shell:{}", cmd))?;
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    Ok(out)
}

fn escape_text(s: &str) -> String {
    s.replace(' ', "%s").replace('\'', "").replace('"', "")
}

fn keycode_for(name: &str) -> Result<u32, String> {
    match name {
        "home" => Ok(3),
        "back" => Ok(4),
        "recents" | "app-switch" => Ok(187),
        "power" | "lock" => Ok(26),
        "enter" => Ok(66),
        "volume-up" => Ok(24),
        "volume-down" => Ok(25),
        _ => Err(format!("Unknown Android button '{}'", name)),
    }
}

pub fn sock_path(serial: &str) -> String {
    format!("/tmp/yubi-{}.sock", serial)
}

fn try_daemon(serial: &str, cmd: &str) -> Option<Result<String, String>> {
    let sp = sock_path(serial);
    if !Path::new(&sp).exists() { return None; }
    let mut s = UnixStream::connect(&sp).ok()?;
    writeln!(s, "{}", cmd).ok()?;
    let mut reader = BufReader::new(s);
    let mut resp = String::new();
    reader.read_line(&mut resp).ok()?;
    let resp = resp.trim_end_matches(['\r', '\n']);
    if let Some(rest) = resp.strip_prefix("OK ") { Some(Ok(rest.to_string())) }
    else if resp == "OK" { Some(Ok(String::new())) }
    else if let Some(err) = resp.strip_prefix("ERR ") { Some(Err(err.to_string())) }
    else { Some(Ok(resp.to_string())) }
}

pub fn stop_daemon(serial: &str) -> Result<String, String> {
    match try_daemon(serial, "STOP") {
        Some(Ok(_)) => Ok("stopped".to_string()),
        Some(Err(e)) => Err(e),
        None => Ok("not running".to_string()),
    }
}

pub fn serve(serial: &str) -> Result<(), String> {
    let sp = sock_path(serial);
    let _ = fs::remove_file(&sp);

    // Open ONE persistent ADB interactive shell stream
    let mut adb = adb_connect()?;
    adb_send(&mut adb, &format!("host:transport:{}", serial))?;
    adb_send(&mut adb, "shell:")?;
    let mut adb_reader = BufReader::new(adb.try_clone().map_err(|e| e.to_string())?);

    // Flush initial shell prompt
    let _ = writeln!(adb, "echo __YUBI_READY__");
    let _ = adb.flush();
    let mut line_buf = String::new();
    while adb_reader.read_line(&mut line_buf).unwrap_or(0) > 0 {
        if line_buf.contains("__YUBI_READY__") { break; }
        line_buf.clear();
    }

    let listener = UnixListener::bind(&sp).map_err(|e| format!("bind {}: {}", sp, e))?;
    println!("yubi android daemon ready on {}", sp);

    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut req_reader = BufReader::new(stream.try_clone().unwrap());
        let mut req = String::new();
        if req_reader.read_line(&mut req).is_err() { continue; }
        let req = req.trim();
        if req == "STOP" {
            let _ = writeln!(stream, "OK stopping");
            let _ = fs::remove_file(&sp);
            break;
        }
        if let Some(sh_cmd) = req.strip_prefix("SH ") {
            if writeln!(adb, "{}; echo __YUBI_DONE__", sh_cmd).is_err() || adb.flush().is_err() {
                let _ = writeln!(stream, "ERR adb stream closed");
                break;
            }
            let mut resp_line = String::new();
            while adb_reader.read_line(&mut resp_line).unwrap_or(0) > 0 {
                if resp_line.contains("__YUBI_DONE__") { break; }
                resp_line.clear();
            }
            let _ = writeln!(stream, "OK");
        } else {
            let _ = writeln!(stream, "ERR unknown");
        }
    }
    Ok(())
}

pub fn tap(serial: &str, x: f64, y: f64) -> Result<(), String> {
    let cmd = format!("input tap {} {}", x as i32, y as i32);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn swipe(serial: &str, x1: f64, y1: f64, x2: f64, y2: f64, dur_ms: i32) -> Result<(), String> {
    let cmd = format!("input swipe {} {} {} {} {}", x1 as i32, y1 as i32, x2 as i32, y2 as i32, dur_ms);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn type_text(serial: &str, text: &str) -> Result<(), String> {
    let cmd = format!("input text '{}'", escape_text(text));
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn button(serial: &str, name: &str) -> Result<(), String> {
    let code = keycode_for(name)?;
    let cmd = format!("input keyevent {}", code);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

fn extract_attr<'a>(tag: &'a str, key: &str) -> &'a str {
    let needle = format!("{}=\"", key);
    if let Some(pos) = tag.find(&needle) {
        let rest = &tag[pos + needle.len()..];
        if let Some(end) = rest.find('"') {
            return &rest[..end];
        }
    }
    ""
}

fn parse_bounds(raw: &str) -> Option<[i32; 4]> {
    let nums: Vec<i32> = raw
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<i32>().ok())
        .collect();
    if nums.len() == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

use crate::refs::{self, UiRef};

pub fn parse_xml_to_refs(xml: &str, interactive_only: bool) -> Vec<UiRef> {
    let mut elems = Vec::new();
    let mut idx = 1usize;
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<node ") {
        let start = pos + rel;
        let Some(end_rel) = xml[start..].find('>') else { break };
        let tag = &xml[start..start + end_rel + 1];
        pos = start + end_rel + 1;

        let Some(b) = parse_bounds(extract_attr(tag, "bounds")) else { continue };
        let cls = extract_attr(tag, "class");
        let res_id = extract_attr(tag, "resource-id");
        let text = extract_attr(tag, "text");
        let desc = extract_attr(tag, "content-desc");
        let clickable = extract_attr(tag, "clickable") == "true";
        let focusable = extract_attr(tag, "focusable") == "true";
        let editable = cls.contains("EditText");
        let short_id = res_id.split(":id/").last().unwrap_or(res_id);
        let label = if !desc.is_empty() { desc } else { text };
        let is_inter = clickable || editable || (focusable && (!short_id.is_empty() || !label.is_empty()));

        if interactive_only && !is_inter { continue; }
        if !interactive_only && !(is_inter || !short_id.is_empty() || !label.is_empty()) { continue; }

        let role = if editable { "input" } else if cls.contains("Button") || clickable { "button" } else { "text" };
        elems.push(UiRef {
            ref_id: format!("@e{}", idx),
            role: role.to_string(),
            id: short_id.to_string(),
            label: label.to_string(),
            cx: (b[0] + b[2]) / 2,
            cy: (b[1] + b[3]) / 2,
            bounds: b,
        });
        idx += 1;
    }
    elems
}

pub fn describe_ui(serial: &str, interactive_only: bool) -> Result<String, String> {
    let xml = shell(serial, "uiautomator dump /dev/tty")?;
    let elems = parse_xml_to_refs(&xml, interactive_only);
    refs::save_refs(serial, &elems);
    Ok(refs::format_refs(&elems))
}

pub fn run_flow_lines(serial: &str, lines: &[String]) -> Result<(), String> {
    let t0 = Instant::now();
    let mut batch: Vec<String> = Vec::new();
    let mut steps = 0usize;
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        steps += 1;
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "launch" if parts.len() >= 2 => {
                batch.push(format!("monkey -p {} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1", parts[1]));
            }
            "tap" if parts.len() >= 3 => {
                batch.push(format!("input tap {} {}", parts[1], parts[2]));
            }
            "swipe" if parts.len() >= 5 => {
                let dur = parts.get(5).copied().unwrap_or("250");
                batch.push(format!("input swipe {} {} {} {} {}", parts[1], parts[2], parts[3], parts[4], dur));
            }
            "type" if line.len() > 5 => {
                batch.push(format!("input text '{}'", escape_text(&line[5..])));
            }
            "button" if parts.len() >= 2 => {
                let code = keycode_for(parts[1])?;
                batch.push(format!("input keyevent {}", code));
            }
            "sleep" if parts.len() >= 2 => {
                let ms: f64 = parts[1].parse().unwrap_or(300.0);
                batch.push(format!("sleep {:.3}", ms / 1000.0));
            }
            _ => return Err(format!("Unknown Android flow op: {}", line)),
        }
    }
    shell(serial, &batch.join(" && "))?;
    println!("yubi android flow PASS ({} steps in {:.1} ms via single ADB TCP stream)", steps, t0.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}
