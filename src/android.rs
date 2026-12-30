use std::collections::HashMap;
use std::env;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::refs::{self, UiRef};

const ADB_ADDR: &str = "127.0.0.1:5037";
const YUBI_AGENT_DEX: &[u8] = include_bytes!("yubi_agent.dex");
const AGENT_DEVICE_PORT: u16 = 29384;
const AGENT_DEVICE_PATH: &str = "/data/local/tmp/yubi_agent.dex";

// MARK: - Direct QEMU Android Emulator Console TCP (Zero ADB / Zero sh / Zero Binder / Zero ART JVM!)

pub struct QemuConsole {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
}

impl QemuConsole {
    pub fn port_for_serial(serial: &str) -> Option<u16> {
        serial.strip_prefix("emulator-")?.parse::<u16>().ok()
    }

    fn read_auth_token() -> Option<String> {
        let home = env::var("HOME").ok()?;
        let tok = fs::read_to_string(format!("{}/.emulator_console_auth_token", home)).ok()?;
        let t = tok.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    }

    fn read_until_ok(&mut self) -> Result<String, String> {
        let mut last = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("QEMU console EOF".to_string());
            }
            let t = line.trim();
            if t == "OK" {
                return Ok(last);
            }
            if t.starts_with("KO:") {
                return Err(t.to_string());
            }
            if !t.is_empty() {
                last = t.to_string();
            }
        }
    }

    pub fn connect(serial: &str) -> Option<Self> {
        let port = Self::port_for_serial(serial)?;
        let token = Self::read_auth_token()?;
        let stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let reader = BufReader::new(stream.try_clone().ok()?);
        let mut qc = QemuConsole { stream, reader };
        qc.read_until_ok().ok()?; // welcome banner
        qc.send_cmd(&format!("auth {}", token)).ok()?;
        Some(qc)
    }

    pub fn send_cmd(&mut self, cmd: &str) -> Result<String, String> {
        writeln!(self.stream, "{}", cmd).map_err(|e| e.to_string())?;
        self.stream.flush().map_err(|e| e.to_string())?;
        self.read_until_ok()
    }

    pub fn tap(&mut self, x: f64, y: f64) -> Result<(), String> {
        let ix = x.round() as i32;
        let iy = y.round() as i32;
        // Device 0 = touchscreen, buttonstate 1 = pressed, 0 = released (exact pixel coordinates!)
        self.send_cmd(&format!("event mouse {} {} 0 1", ix, iy))?;
        std::thread::sleep(Duration::from_millis(6));
        self.send_cmd(&format!("event mouse {} {} 0 0", ix, iy))?;
        Ok(())
    }

    pub fn swipe(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, dur_ms: i32) -> Result<(), String> {
        let steps = (dur_ms / 18).clamp(4, 16);
        let step_ms = (dur_ms.max(40) / steps).max(8) as u64;
        self.send_cmd(&format!("event mouse {} {} 0 1", x1.round() as i32, y1.round() as i32))?;
        for i in 1..=steps {
            std::thread::sleep(Duration::from_millis(step_ms));
            let t = (i as f64) / (steps as f64);
            let ix = (x1 + (x2 - x1) * t).round() as i32;
            let iy = (y1 + (y2 - y1) * t).round() as i32;
            self.send_cmd(&format!("event mouse {} {} 0 1", ix, iy))?;
        }
        self.send_cmd(&format!("event mouse {} {} 0 0", x2.round() as i32, y2.round() as i32))?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn type_text(&mut self, text: &str) -> Result<(), String> {
        // QEMU `event text` handles printable ASCII cleanly in ~1.6ms (no newlines)
        if !text.is_empty() && text.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            self.send_cmd(&format!("event text {}", text))?;
            Ok(())
        } else {
            Err("non-ascii".to_string())
        }
    }

    pub fn set_posture(&mut self, mode: &str) -> Result<(), String> {
        match mode {
            "folded" | "closed" | "cover" => {
                let _ = self.send_cmd("fold");
                let _ = self.send_cmd("sensor set hinge-angle 0");
                Ok(())
            }
            "unfolded" | "open" | "flat" | "tablet" => {
                let _ = self.send_cmd("unfold");
                let _ = self.send_cmd("sensor set hinge-angle 180");
                Ok(())
            }
            "half" | "tabletop" | "flex" => {
                let _ = self.send_cmd("unfold");
                let _ = self.send_cmd("sensor set hinge-angle 90");
                Ok(())
            }
            _ => Err("unsupported".to_string()),
        }
    }
}

// Persistent cached QEMU console connections (makes `yubi mcp` AND in-process flows zero-reconnect!)
fn qemu_pool() -> &'static Mutex<HashMap<String, QemuConsole>> {
    static POOL: OnceLock<Mutex<HashMap<String, QemuConsole>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_qemu<F, T>(serial: &str, mut f: F) -> Option<T>
where
    F: FnMut(&mut QemuConsole) -> Result<T, String>,
{
    QemuConsole::port_for_serial(serial)?;
    let mut map = qemu_pool().lock().ok()?;
    if let Some(qc) = map.get_mut(serial) {
        if let Ok(v) = f(qc) {
            return Some(v);
        }
        map.remove(serial);
    }
    let mut qc = QemuConsole::connect(serial)?;
    let res = f(&mut qc).ok()?;
    map.insert(serial.to_string(), qc);
    Some(res)
}

pub fn try_qemu_posture(serial: &str, mode: &str) -> bool {
    with_qemu(serial, |qc| qc.set_posture(mode)).is_some()
}

// MARK: - Raw ADB TCP :5037 Transport (TCP_NODELAY)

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
    let _ = s.set_nodelay(true);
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
    let mut out = Vec::with_capacity(64 * 1024);
    let _ = s.read_to_end(&mut out);
    Ok(out)
}

// MARK: - Micro Embedded Android UiAutomation Agent (~7 KB .dex, <25ms UI tree & <65ms screenshot)

struct AgentClient {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
}

fn adb_push_bytes(serial: &str, remote_path: &str, data: &[u8]) -> Result<(), String> {
    let mut s = adb_connect()?;
    adb_send(&mut s, &format!("host:transport:{}", serial))?;
    adb_send(&mut s, "sync:")?;

    let spec = format!("{},33188", remote_path);
    let mut hdr = Vec::with_capacity(8 + spec.len());
    hdr.extend_from_slice(b"SEND");
    hdr.extend_from_slice(&(spec.len() as u32).to_le_bytes());
    hdr.extend_from_slice(spec.as_bytes());
    s.write_all(&hdr).map_err(|e| e.to_string())?;

    for chunk in data.chunks(65536) {
        s.write_all(b"DATA").map_err(|e| e.to_string())?;
        s.write_all(&(chunk.len() as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        s.write_all(chunk).map_err(|e| e.to_string())?;
    }

    s.write_all(b"DONE").map_err(|e| e.to_string())?;
    s.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?;
    s.flush().map_err(|e| e.to_string())?;

    let mut resp = [0u8; 8];
    s.read_exact(&mut resp).map_err(|e| e.to_string())?;
    if &resp[0..4] != b"OKAY" {
        return Err("adb sync SEND failed".to_string());
    }
    Ok(())
}

impl AgentClient {
    fn try_connect(serial: &str) -> Option<Self> {
        // Direct ADB wire protocol TCP tunnel to YubiAgent inside device (zero port-forward collisions!)
        let mut stream = adb_connect().ok()?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
        adb_send(&mut stream, &format!("host:transport:{}", serial)).ok()?;
        adb_send(&mut stream, &format!("tcp:{}", AGENT_DEVICE_PORT)).ok()?;
        let reader = BufReader::new(stream.try_clone().ok()?);
        let mut c = AgentClient { stream, reader };
        c.stream.write_all(b"PING\n").ok()?;
        c.stream.flush().ok()?;
        let mut line = String::new();
        let n = c.reader.read_line(&mut line).ok()?;
        if n == 0 || line.trim() != "PONG" {
            return None;
        }
        let _ = c.stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = c.stream.set_write_timeout(Some(Duration::from_secs(5)));
        Some(c)
    }

    fn ensure(serial: &str) -> Option<Self> {
        // 1. Fast path: already running on device (~1 ms over ADB local TCP tunnel!)
        if let Some(c) = Self::try_connect(serial) {
            return Some(c);
        }
        // 2. Push micro 7.3 KB .dex via raw ADB sync & launch detached with setsid so it survives shell close
        adb_push_bytes(serial, AGENT_DEVICE_PATH, YUBI_AGENT_DEX).ok()?;
        let launch_cmd = format!(
            "CLASSPATH={} setsid app_process / YubiAgent {} </dev/null >/dev/null 2>&1 &",
            AGENT_DEVICE_PATH, AGENT_DEVICE_PORT
        );
        // Fire-and-forget over ADB shell without waiting for EOF (so setsid child stays alive!)
        if let Ok(mut s) = adb_connect() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
            let _ = adb_send(&mut s, &format!("host:transport:{}", serial));
            let _ = adb_send(&mut s, &format!("shell:{}", launch_cmd));
            let mut tmp = [0u8; 64];
            let _ = s.read(&mut tmp);
        }
        for _ in 0..35 {
            std::thread::sleep(Duration::from_millis(45));
            if let Some(c) = Self::try_connect(serial) {
                return Some(c);
            }
        }
        None
    }

    fn dump_ui(&mut self, interactive_only: bool) -> Result<Vec<UiRef>, String> {
        let cmd = if interactive_only { b"DUMP_INTER\n".as_slice() } else { b"DUMP\n".as_slice() };
        self.stream.write_all(cmd).map_err(|e| e.to_string())?;
        self.stream.flush().map_err(|e| e.to_string())?;

        let mut elems = Vec::with_capacity(64);
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("agent EOF".to_string());
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed == "__END__" {
                break;
            }
            let mut cols = trimmed.split('\t');
            let (Some(ref_id), Some(role), Some(id), Some(label), Some(cx_s), Some(cy_s), Some(b_s)) = (
                cols.next(), cols.next(), cols.next(), cols.next(), cols.next(), cols.next(), cols.next()
            ) else { continue };
            let mut bp = b_s.split(',');
            let bounds = [
                bp.next().and_then(|v| v.parse().ok()).unwrap_or(0),
                bp.next().and_then(|v| v.parse().ok()).unwrap_or(0),
                bp.next().and_then(|v| v.parse().ok()).unwrap_or(0),
                bp.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            ];
            elems.push(UiRef {
                ref_id: ref_id.to_string(),
                role: role.to_string(),
                id: id.to_string(),
                label: label.to_string(),
                cx: cx_s.parse().unwrap_or(0),
                cy: cy_s.parse().unwrap_or(0),
                bounds,
            });
        }
        Ok(elems)
    }

    fn screenshot(&mut self) -> Result<Vec<u8>, String> {
        self.stream.write_all(b"SHOT\n").map_err(|e| e.to_string())?;
        self.stream.flush().map_err(|e| e.to_string())?;
        let mut hdr = String::new();
        let n = self.reader.read_line(&mut hdr).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("agent EOF".to_string());
        }
        let h = hdr.trim();
        let len: usize = h
            .strip_prefix("OK ")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("agent screenshot error: {}", h))?;
        let mut buf = vec![0u8; len];
        self.reader.read_exact(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
}

static AGENT_CACHE: OnceLock<Mutex<HashMap<String, AgentClient>>> = OnceLock::new();

fn with_agent<T, F>(serial: &str, mut f: F) -> Option<T>
where
    F: FnMut(&mut AgentClient) -> Result<T, String>,
{
    let cache = AGENT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().ok()?;
    if let Some(c) = guard.get_mut(serial) {
        if let Ok(v) = f(c) {
            return Some(v);
        }
        guard.remove(serial);
    }
    let mut c = AgentClient::ensure(serial)?;
    let res = f(&mut c).ok()?;
    guard.insert(serial.to_string(), c);
    Some(res)
}

pub fn screenshot(serial: &str, out_path: &str) -> Result<Vec<u8>, String> {
    let bytes = if let Some(b) = with_agent(serial, |a| a.screenshot()) {
        b
    } else {
        shell_bytes(serial, "screencap -p")?
    };
    if !out_path.is_empty() {
        fs::write(out_path, &bytes).map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

pub fn shell(serial: &str, cmd: &str) -> Result<String, String> {
    let mut s = adb_connect()?;
    adb_send(&mut s, &format!("host:transport:{}", serial))?;
    adb_send(&mut s, &format!("shell:{}", cmd))?;
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    Ok(out)
}

pub fn shell_fast(serial: &str, cmd: &str) -> Result<String, String> {
    if let Some(res) = try_daemon(serial, &format!("SH_OUT {}", cmd)) {
        return res.map(|s| s.replace('\x1f', "\n"));
    }
    shell(serial, cmd)
}

pub fn open_url(serial: &str, url: &str) -> Result<(), String> {
    let cmd = format!("cmd activity start-activity -a android.intent.action.VIEW -d '{}'", url);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn clear_state(serial: &str, pkg: &str) -> Result<(), String> {
    let cmd = format!("cmd package clear {}", pkg);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn terminate_app(serial: &str, pkg: &str) -> Result<(), String> {
    let cmd = format!("cmd activity force-stop {}", pkg);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn launch(serial: &str, pkg: &str) -> Result<(), String> {
    let cmd = format!("monkey -p {} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1", pkg);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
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

fn run_adb_sh_capture(adb: &mut TcpStream, reader: &mut BufReader<TcpStream>, cmd: &str) -> Result<String, String> {
    writeln!(adb, "{}; echo __YUBI_\"\"DONE__", cmd).map_err(|e| e.to_string())?;
    adb.flush().map_err(|e| e.to_string())?;
    let mut out = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("adb stream closed".to_string());
        }
        if line.trim() == "__YUBI_DONE__" {
            break;
        }
        out.push_str(&line);
    }
    Ok(out)
}

pub fn serve(serial: &str) -> Result<(), String> {
    let sp = sock_path(serial);
    let _ = fs::remove_file(&sp);

    // Open ONE persistent ADB interactive shell stream (TCP_NODELAY)
    let mut adb = adb_connect()?;
    adb_send(&mut adb, &format!("host:transport:{}", serial))?;
    adb_send(&mut adb, "shell:")?;
    let mut adb_reader = BufReader::new(adb.try_clone().map_err(|e| e.to_string())?);

    // Disable PTY echo & flush initial shell prompt cleanly
    let _ = writeln!(adb, "stty -echo 2>/dev/null; echo __YUBI_\"\"READY__");
    let _ = adb.flush();
    let mut line_buf = String::new();
    while adb_reader.read_line(&mut line_buf).unwrap_or(0) > 0 {
        if line_buf.trim() == "__YUBI_READY__" { break; }
        line_buf.clear();
    }

    // Open persistent QEMU Emulator Console TCP connection for < 8ms hardware-level touch/type/swipe/posture!
    let mut qemu = QemuConsole::connect(serial);

    let listener = UnixListener::bind(&sp).map_err(|e| format!("bind {}: {}", sp, e))?;
    if qemu.is_some() {
        println!("yubi android daemon ready on {} (QEMU direct TCP fast-path + persistent sh)", sp);
    } else {
        println!("yubi android daemon ready on {} (persistent cmd sh mode)", sp);
    }

    'accept: for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let Ok(cloned) = stream.try_clone() else { continue };
        let mut req_reader = BufReader::new(cloned);
        let mut req = String::new();
        loop {
            req.clear();
            match req_reader.read_line(&mut req) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let cmd_line = req.trim();
            if cmd_line.is_empty() { continue; }
            if cmd_line == "STOP" {
                let _ = writeln!(stream, "OK stopping");
                let _ = fs::remove_file(&sp);
                break 'accept;
            }
            if cmd_line == "PING" {
                let _ = writeln!(stream, "OK pong");
                let _ = stream.flush();
                continue;
            }
            if let Some(rest) = cmd_line.strip_prefix("TAP ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() >= 2 {
                    let x: f64 = parts[0].parse().unwrap_or(0.0);
                    let y: f64 = parts[1].parse().unwrap_or(0.0);
                    let mut done = false;
                    if let Some(ref mut qc) = qemu {
                        if qc.tap(x, y).is_ok() {
                            let _ = writeln!(stream, "OK");
                            done = true;
                        } else {
                            qemu = QemuConsole::connect(serial);
                        }
                    }
                    if !done {
                        let sh_cmd = format!("cmd input tap {} {}", x as i32, y as i32);
                        match run_adb_sh_capture(&mut adb, &mut adb_reader, &sh_cmd) {
                            Ok(_) => { let _ = writeln!(stream, "OK"); }
                            Err(e) => { let _ = writeln!(stream, "ERR {}", e); break 'accept; }
                        }
                    }
                } else {
                    let _ = writeln!(stream, "ERR bad tap args");
                }
            } else if let Some(rest) = cmd_line.strip_prefix("SWIPE ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() >= 5 {
                    let x1: f64 = parts[0].parse().unwrap_or(0.0);
                    let y1: f64 = parts[1].parse().unwrap_or(0.0);
                    let x2: f64 = parts[2].parse().unwrap_or(0.0);
                    let y2: f64 = parts[3].parse().unwrap_or(0.0);
                    let dur: i32 = parts[4].parse().unwrap_or(200);
                    let mut done = false;
                    if let Some(ref mut qc) = qemu {
                        if qc.swipe(x1, y1, x2, y2, dur).is_ok() {
                            let _ = writeln!(stream, "OK");
                            done = true;
                        } else {
                            qemu = QemuConsole::connect(serial);
                        }
                    }
                    if !done {
                        let sh_cmd = format!("cmd input swipe {} {} {} {} {}", x1 as i32, y1 as i32, x2 as i32, y2 as i32, dur);
                        match run_adb_sh_capture(&mut adb, &mut adb_reader, &sh_cmd) {
                            Ok(_) => { let _ = writeln!(stream, "OK"); }
                            Err(e) => { let _ = writeln!(stream, "ERR {}", e); break 'accept; }
                        }
                    }
                } else {
                    let _ = writeln!(stream, "ERR bad swipe args");
                }
            } else if let Some(txt) = cmd_line.strip_prefix("TYPE ") {
                // Use `cmd input text` (injects directly into Android InputMethod/InputManager reliably across all views)
                let sh_cmd = format!("cmd input text '{}'", escape_text(txt));
                match run_adb_sh_capture(&mut adb, &mut adb_reader, &sh_cmd) {
                    Ok(_) => { let _ = writeln!(stream, "OK"); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); break 'accept; }
                }
            } else if let Some(mode) = cmd_line.strip_prefix("POSTURE ") {
                if let Some(ref mut qc) = qemu {
                    match qc.set_posture(mode) {
                        Ok(()) => { let _ = writeln!(stream, "OK"); }
                        Err(e) => { let _ = writeln!(stream, "ERR {}", e); }
                    }
                } else {
                    let _ = writeln!(stream, "ERR no qemu console");
                }
            } else if let Some(sh_cmd) = cmd_line.strip_prefix("SH_OUT ") {
                match run_adb_sh_capture(&mut adb, &mut adb_reader, sh_cmd) {
                    Ok(out) => {
                        let encoded = out.replace('\r', "").replace('\n', "\x1f");
                        let _ = writeln!(stream, "OK {}", encoded);
                    }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); break 'accept; }
                }
            } else if let Some(sh_cmd) = cmd_line.strip_prefix("SH ") {
                match run_adb_sh_capture(&mut adb, &mut adb_reader, sh_cmd) {
                    Ok(_) => { let _ = writeln!(stream, "OK"); }
                    Err(e) => { let _ = writeln!(stream, "ERR {}", e); break 'accept; }
                }
            } else {
                let _ = writeln!(stream, "ERR unknown");
            }
            let _ = stream.flush();
        }
    }
    Ok(())
}

pub fn tap(serial: &str, x: f64, y: f64) -> Result<(), String> {
    if let Some(res) = try_daemon(serial, &format!("TAP {} {}", x as i32, y as i32)) {
        return res.map(|_| ());
    }
    if with_qemu(serial, |qc| qc.tap(x, y)).is_some() {
        return Ok(());
    }
    shell(serial, &format!("cmd input tap {} {}", x as i32, y as i32)).map(|_| ())
}

pub fn swipe(serial: &str, x1: f64, y1: f64, x2: f64, y2: f64, dur_ms: i32) -> Result<(), String> {
    if let Some(res) = try_daemon(
        serial,
        &format!("SWIPE {} {} {} {} {}", x1 as i32, y1 as i32, x2 as i32, y2 as i32, dur_ms),
    ) {
        return res.map(|_| ());
    }
    if with_qemu(serial, |qc| qc.swipe(x1, y1, x2, y2, dur_ms)).is_some() {
        return Ok(());
    }
    let cmd = format!("cmd input swipe {} {} {} {} {}", x1 as i32, y1 as i32, x2 as i32, y2 as i32, dur_ms);
    shell(serial, &cmd).map(|_| ())
}

pub fn type_text(serial: &str, text: &str) -> Result<(), String> {
    if let Some(res) = try_daemon(serial, &format!("TYPE {}", text)) {
        return res.map(|_| ());
    }
    let cmd = format!("cmd input text '{}'", escape_text(text));
    shell(serial, &cmd).map(|_| ())
}

pub fn button(serial: &str, name: &str) -> Result<(), String> {
    let code = keycode_for(name)?;
    let cmd = format!("cmd input keyevent {}", code);
    if let Some(res) = try_daemon(serial, &format!("SH {}", cmd)) { return res.map(|_| ()); }
    shell(serial, &cmd).map(|_| ())
}

pub fn posture_fast(serial: &str, mode: &str) -> bool {
    if let Some(Ok(_)) = try_daemon(serial, &format!("POSTURE {}", mode)) {
        return true;
    }
    try_qemu_posture(serial, mode)
}

// MARK: - Zero-Allocation Byte-Slice Android XML Parser

#[inline]
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    let max_start = haystack.len() - needle.len();
    let mut i = 0;
    while i <= max_start {
        if haystack[i] == first && &haystack[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
fn parse_bounds_bytes(b: &[u8]) -> Option<[i32; 4]> {
    let mut nums = [0i32; 4];
    let mut count = 0usize;
    let mut i = 0usize;
    let n = b.len();
    while i < n && count < 4 {
        while i < n && !b[i].is_ascii_digit() && b[i] != b'-' {
            i += 1;
        }
        if i >= n { break; }
        let neg = if b[i] == b'-' { i += 1; true } else { false };
        let start = i;
        let mut val: i32 = 0;
        while i < n && b[i].is_ascii_digit() {
            val = val.wrapping_mul(10).wrapping_add((b[i] - b'0') as i32);
            i += 1;
        }
        if i == start { break; }
        nums[count] = if neg { -val } else { val };
        count += 1;
    }
    if count == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
        Some(nums)
    } else {
        None
    }
}

fn unescape_xml(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    if !raw.contains(&b'&') {
        return s.into_owned();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = bytes[i..].iter().position(|&b| b == b';') {
                if semi_rel <= 10 {
                    let ent = &s[i + 1..i + semi_rel];
                    let rep = match ent {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                            u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                        }
                        _ if ent.starts_with('#') => {
                            ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                        }
                        _ => None,
                    };
                    if let Some(ch) = rep {
                        out.push(ch);
                        i += semi_rel + 1;
                        continue;
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn parse_xml_to_refs(xml: &str, interactive_only: bool) -> Vec<UiRef> {
    let bytes = xml.as_bytes();
    let mut elems = Vec::with_capacity(bytes.len() / 200 + 16);
    let mut idx = 1usize;
    let mut pos = 0usize;
    let n = bytes.len();

    while pos + 6 < n {
        let Some(rel) = find_subslice(&bytes[pos..], b"<node ") else { break };
        let start = pos + rel + 6;
        let mut end = start;
        while end < n && bytes[end] != b'>' {
            end += 1;
        }
        if end >= n { break; }
        pos = end + 1;

        let mut res_id: &[u8] = b"";
        let mut text: &[u8] = b"";
        let mut desc: &[u8] = b"";
        let mut cls: &[u8] = b"";
        let mut bounds_raw: &[u8] = b"";
        let mut clickable = false;
        let mut focusable = false;

        let mut p = start;
        while p < end {
            while p < end && bytes[p].is_ascii_whitespace() { p += 1; }
            let k_start = p;
            while p < end && bytes[p] != b'=' && bytes[p] != b'/' && !bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let key = &bytes[k_start..p];
            if p + 1 >= end || bytes[p] != b'=' {
                p += 1;
                continue;
            }
            p += 1;
            if bytes[p] != b'"' { continue; }
            p += 1;
            let v_start = p;
            while p < end && bytes[p] != b'"' { p += 1; }
            let val = &bytes[v_start..p];
            if p < end { p += 1; }

            match key {
                b"bounds" => bounds_raw = val,
                b"resource-id" => res_id = val,
                b"text" => text = val,
                b"content-desc" => desc = val,
                b"class" => cls = val,
                b"clickable" => clickable = val == b"true",
                b"focusable" => focusable = val == b"true",
                _ => {}
            }
        }

        let Some(b) = parse_bounds_bytes(bounds_raw) else { continue };
        let short_id = if let Some(p_id) = find_subslice(res_id, b":id/") {
            &res_id[p_id + 4..]
        } else {
            res_id
        };
        let label = if !desc.is_empty() { desc } else { text };
        let editable = find_subslice(cls, b"EditText").is_some();
        let is_inter = clickable || editable || (focusable && (!short_id.is_empty() || !label.is_empty()));

        if interactive_only && !is_inter { continue; }
        if !interactive_only && !(is_inter || !short_id.is_empty() || !label.is_empty()) { continue; }

        let role = if editable {
            "input"
        } else if clickable || find_subslice(cls, b"Button").is_some() {
            "button"
        } else {
            "text"
        };
        let mut ref_id = String::with_capacity(8);
        let _ = write!(ref_id, "@e{}", idx);
        elems.push(UiRef {
            ref_id,
            role: role.to_string(),
            id: unescape_xml(short_id),
            label: unescape_xml(label),
            cx: (b[0] + b[2]) / 2,
            cy: (b[1] + b[3]) / 2,
            bounds: b,
        });
        idx += 1;
    }
    elems
}

pub fn describe_ui(serial: &str, interactive_only: bool) -> Result<String, String> {
    if let Some(elems) = with_agent(serial, |a| a.dump_ui(interactive_only)) {
        if !elems.is_empty() {
            refs::save_refs(serial, &elems);
            return Ok(refs::format_refs(&elems));
        }
    }
    let xml = shell_fast(serial, "uiautomator dump /dev/tty")?;
    let elems = parse_xml_to_refs(&xml, interactive_only);
    refs::save_refs(serial, &elems);
    Ok(refs::format_refs(&elems))
}

pub fn run_flow_lines(serial: &str, lines: &[String]) -> Result<(), String> {
    let t0 = Instant::now();
    // 1. Fast-path: if daemon is running OR QEMU console is reachable, execute taps/swipes/types directly over QEMU TCP!
    let sp = sock_path(serial);
    if Path::new(&sp).exists() {
        if let Ok(mut stream) = UnixStream::connect(&sp) {
            let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
            let mut steps = 0usize;
            let mut resp = String::new();
            for raw in lines {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') { continue; }
                steps += 1;
                let parts: Vec<&str> = line.split_whitespace().collect();
                let wire = match parts[0] {
                    "launch" if parts.len() >= 2 => {
                        format!("SH monkey -p {} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1", parts[1])
                    }
                    "tap" if parts.len() >= 3 => format!("TAP {} {}", parts[1], parts[2]),
                    "swipe" if parts.len() >= 5 => {
                        let dur = parts.get(5).copied().unwrap_or("200");
                        format!("SWIPE {} {} {} {} {}", parts[1], parts[2], parts[3], parts[4], dur)
                    }
                    "type" if line.len() > 5 => format!("TYPE {}", &line[5..]),
                    "button" if parts.len() >= 2 => {
                        let code = keycode_for(parts[1])?;
                        format!("SH cmd input keyevent {}", code)
                    }
                    "sleep" if parts.len() >= 2 => {
                        let ms: u64 = parts[1].parse().unwrap_or(300);
                        std::thread::sleep(Duration::from_millis(ms));
                        continue;
                    }
                    _ => return Err(format!("Unknown Android flow op: {}", line)),
                };
                writeln!(stream, "{}", wire).map_err(|e| e.to_string())?;
                stream.flush().map_err(|e| e.to_string())?;
                resp.clear();
                reader.read_line(&mut resp).map_err(|e| e.to_string())?;
                if let Some(err) = resp.trim().strip_prefix("ERR ") {
                    return Err(err.to_string());
                }
            }
            println!(
                "yubi android flow PASS ({} steps in {:.1} ms via QEMU TCP daemon keep-alive)",
                steps,
                t0.elapsed().as_secs_f64() * 1000.0
            );
            return Ok(());
        }
    }

    // 2. Cold fast-path for emulator: direct QEMU console connection for pure gesture flows (ZERO ADB shell!)
    let all_qemu = QemuConsole::port_for_serial(serial).is_some()
        && lines.iter().all(|raw| {
            let l = raw.trim();
            l.is_empty() || l.starts_with('#') || matches!(l.split_whitespace().next().unwrap_or(""), "tap" | "swipe" | "type" | "sleep")
        });
    if all_qemu {
        if let Some(mut qc) = QemuConsole::connect(serial) {
            let mut steps = 0usize;
            for raw in lines {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') { continue; }
                steps += 1;
                let parts: Vec<&str> = line.split_whitespace().collect();
                match parts[0] {
                    "tap" if parts.len() >= 3 => {
                        qc.tap(parts[1].parse().unwrap_or(0.0), parts[2].parse().unwrap_or(0.0))?;
                    }
                    "swipe" if parts.len() >= 5 => {
                        let dur = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(200);
                        qc.swipe(
                            parts[1].parse().unwrap_or(0.0),
                            parts[2].parse().unwrap_or(0.0),
                            parts[3].parse().unwrap_or(0.0),
                            parts[4].parse().unwrap_or(0.0),
                            dur,
                        )?;
                    }
                    "type" if line.len() > 5 => {
                        shell(serial, &format!("cmd input text '{}'", escape_text(&line[5..])))?;
                    }
                    "sleep" if parts.len() >= 2 => {
                        let ms: u64 = parts[1].parse().unwrap_or(300);
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                    _ => {}
                }
            }
            println!(
                "yubi android flow PASS ({} steps in {:.1} ms via direct QEMU TCP)",
                steps,
                t0.elapsed().as_secs_f64() * 1000.0
            );
            return Ok(());
        }
    }

    // 3. Physical device fallback: single ADB TCP stream using direct `cmd input`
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
                batch.push(format!("cmd input tap {} {}", parts[1], parts[2]));
            }
            "swipe" if parts.len() >= 5 => {
                let dur = parts.get(5).copied().unwrap_or("250");
                batch.push(format!("cmd input swipe {} {} {} {} {}", parts[1], parts[2], parts[3], parts[4], dur));
            }
            "type" if line.len() > 5 => {
                batch.push(format!("cmd input text '{}'", escape_text(&line[5..])));
            }
            "button" if parts.len() >= 2 => {
                let code = keycode_for(parts[1])?;
                batch.push(format!("cmd input keyevent {}", code));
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
