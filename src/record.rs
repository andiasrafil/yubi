use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const SESSION_FILE: &str = "/tmp/yubi-record-session.tsv";

pub fn is_recording() -> bool {
    Path::new(SESSION_FILE).exists()
}

pub fn start(app_id: Option<&str>) -> Result<String, String> {
    let mut header = String::new();
    if let Some(id) = app_id.filter(|s| !s.trim().is_empty()) {
        header.push_str(&format!("APP_ID\t{}\n", id.trim()));
    }
    fs::write(SESSION_FILE, header).map_err(|e| format!("Failed starting record session: {}", e))?;
    Ok(format!(
        "Recording started (session: {}). All CLI & MCP actions will be captured until `yubi record export <file.yaml>`.",
        SESSION_FILE
    ))
}

pub fn stop() -> Result<String, String> {
    if Path::new(SESSION_FILE).exists() {
        let _ = fs::remove_file(SESSION_FILE);
        Ok("Recording stopped and session cleared.".into())
    } else {
        Ok("No active recording session.".into())
    }
}

pub fn status() -> String {
    if !is_recording() {
        return "Recording: inactive".into();
    }
    let text = fs::read_to_string(SESSION_FILE).unwrap_or_default();
    let count = text.lines().filter(|l| !l.starts_with("APP_ID\t") && !l.trim().is_empty()).count();
    format!("Recording: ACTIVE ({} steps captured in {})", count, SESSION_FILE)
}

/// Zero-overhead hook: returns immediately if no recording session is active.
pub fn log_step(kind: &str, payload: &str) {
    if !is_recording() {
        return;
    }
    let clean = payload.replace(['\n', '\r'], " ");
    if let Ok(mut f) = OpenOptions::new().append(true).open(SESSION_FILE) {
        let _ = writeln!(f, "{}\t{}", kind, clean);
    }
}

pub fn export_yaml(out_path: &str, keep_session: bool) -> Result<String, String> {
    if !is_recording() {
        return Err("No active recording session. Run `yubi record start` first.".into());
    }
    let raw = fs::read_to_string(SESSION_FILE).map_err(|e| e.to_string())?;
    let mut app_id = String::new();
    let mut steps_yaml: Vec<String> = Vec::new();

    for line in raw.lines() {
        let Some((kind, val)) = line.split_once('\t') else { continue };
        match kind {
            "APP_ID" => {
                if app_id.is_empty() { app_id = val.to_string(); }
            }
            "launch" => {
                if app_id.is_empty() { app_id = val.to_string(); }
                steps_yaml.push(format!("- launchApp: {}", val));
            }
            "tap_label" => steps_yaml.push(format!("- tapOn: \"{}\"", val.replace('"', "\\\""))),
            "tap_id" => steps_yaml.push(format!("- tapOn:\n    id: \"{}\"", val.replace('"', "\\\""))),
            "tap_xy" => steps_yaml.push(format!("- tapOn:\n    point: {}", val)),
            "type" => steps_yaml.push(format!("- inputText: \"{}\"", val.replace('"', "\\\""))),
            "button" => steps_yaml.push(format!("- pressKey: {}", val)),
            "open_url" => steps_yaml.push(format!("- openLink: \"{}\"", val)),
            "posture" => steps_yaml.push(format!("- posture: {}", val)),
            "screenshot" => steps_yaml.push(format!("- takeScreenshot: \"{}\"", val)),
            "swipe" => {
                let p: Vec<&str> = val.split(',').collect();
                if p.len() >= 5 {
                    steps_yaml.push(format!(
                        "- swipe:\n    start: {}, {}\n    end: {}, {}\n    duration: {}",
                        p[0], p[1], p[2], p[3], p[4]
                    ));
                }
            }
            _ => {}
        }
    }

    let mut yaml = String::new();
    if !app_id.is_empty() {
        yaml.push_str(&format!("appId: {}\n---\n", app_id));
    } else {
        yaml.push_str("---\n");
    }
    for s in &steps_yaml {
        yaml.push_str(s);
        yaml.push('\n');
    }

    if let Some(parent) = Path::new(out_path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    fs::write(out_path, &yaml).map_err(|e| format!("Failed writing {}: {}", out_path, e))?;
    if !keep_session {
        let _ = fs::remove_file(SESSION_FILE);
    }
    Ok(format!(
        "Exported deterministic Maestro YAML -> {} ({} steps, 0 LLM tokens on replay)",
        out_path,
        steps_yaml.len()
    ))
}
