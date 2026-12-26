use crate::{android, flow, ios, refs};
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

// Simple, human-readable line format in `.yubi/maps/<feature>.map`:
//   deep_link=<optional>
//   step=<tap_label|tap_id|open_url|wait>:<value>
//   elem=<id>|<label>|<role>

fn map_dir() -> PathBuf {
    PathBuf::from(".yubi/maps")
}

fn map_path(feature: &str) -> PathBuf {
    let safe: String = feature
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    map_dir().join(format!("{}.map", safe))
}

pub fn save_feature(
    platform: &str,
    target: &str,
    feature: &str,
    steps: &[String],
    deep_link: Option<&str>,
) -> Result<String, String> {
    let t0 = Instant::now();
    fs::create_dir_all(map_dir()).map_err(|e| format!("Failed creating .yubi/maps: {}", e))?;

    // Capture current screen semantic selectors (id + label + role, never brittle pixel coords)
    let _ = if platform == "ios" {
        ios::describe_ui(target)
    } else {
        android::describe_ui(target, false)
    };
    let elems = refs::load_refs(target);

    let mut out = String::new();
    out.push_str(&format!("feature={}\n", feature));
    out.push_str(&format!("platform={}\n", platform));
    if let Some(dl) = deep_link {
        out.push_str(&format!("deep_link={}\n", dl));
    }
    for s in steps {
        out.push_str(&format!("step={}\n", s));
    }
    for e in &elems {
        if !e.id.is_empty() || !e.label.is_empty() {
            out.push_str(&format!(
                "elem={}|{}|{}\n",
                e.id.replace('|', " "),
                e.label.replace('|', " "),
                e.role
            ));
        }
    }

    let path = map_path(feature);
    fs::write(&path, out).map_err(|e| format!("Failed writing {}: {}", path.display(), e))?;
    Ok(format!(
        "Saved feature map '{}' -> {} ({} steps, {} semantic elements, {} ms)",
        feature,
        path.display(),
        steps.len(),
        elems.len(),
        t0.elapsed().as_millis()
    ))
}

pub fn list_features() -> Result<String, String> {
    let dir = map_dir();
    if !dir.exists() {
        return Ok("(no saved feature maps in .yubi/maps)".into());
    }
    let mut lines = Vec::new();
    let entries = fs::read_dir(&dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("map") {
            let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let content = fs::read_to_string(&p).unwrap_or_default();
            let steps = content.lines().filter(|l| l.starts_with("step=")).count();
            let elems = content.lines().filter(|l| l.starts_with("elem=")).count();
            let has_dl = content.lines().any(|l| l.starts_with("deep_link="));
            lines.push(format!(
                "  {:<18} steps={} elems={} deep_link={}",
                name,
                steps,
                elems,
                if has_dl { "yes" } else { "no" }
            ));
        }
    }
    lines.sort();
    if lines.is_empty() {
        Ok("(no saved feature maps in .yubi/maps)".into())
    } else {
        Ok(format!("Saved feature maps (.yubi/maps):\n{}", lines.join("\n")))
    }
}

pub fn goto_feature(platform: &str, target: &str, feature: &str) -> Result<String, String> {
    let t0 = Instant::now();
    let path = map_path(feature);
    let content = fs::read_to_string(&path)
        .map_err(|_| format!("Feature map '{}' not found at {}", feature, path.display()))?;

    // Fast path: deep link if available
    if let Some(dl_line) = content.lines().find(|l| l.starts_with("deep_link=")) {
        let url = dl_line.trim_start_matches("deep_link=").trim();
        if !url.is_empty() {
            flow::open_url(platform, target, url)?;
            return Ok(format!(
                "Navigated to '{}' via deep_link '{}' in {} ms",
                feature,
                url,
                t0.elapsed().as_millis()
            ));
        }
    }

    let steps: Vec<String> = content
        .lines()
        .filter_map(|l| l.strip_prefix("step=").map(|s| s.to_string()))
        .collect();
    if steps.is_empty() {
        return Err(format!("Feature map '{}' has no steps or deep_link", feature));
    }

    let mut healed = 0usize;
    for step in &steps {
        let (kind, val) = step.split_once(':').unwrap_or(("tap_label", step.as_str()));
        match kind {
            "open_url" => flow::open_url(platform, target, val)?,
            "wait" => {
                let ms: u64 = val.parse().unwrap_or(300);
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            "tap_id" | "tap_label" => {
                let mut cached = refs::load_refs(target);
                let find = |list: &[refs::UiRef]| {
                    if kind == "tap_id" {
                        refs::find_by_id(list, val)
                    } else {
                        refs::find_by_label(list, val)
                    }
                };
                let coords = if let Some(c) = find(&cached) {
                    c
                } else {
                    // Self-heal: refresh live accessibility tree when cached ref is stale
                    healed += 1;
                    let _ = if platform == "ios" {
                        ios::describe_ui(target)
                    } else {
                        android::describe_ui(target, true)
                    };
                    cached = refs::load_refs(target);
                    find(&cached).ok_or_else(|| {
                        format!("Self-heal failed: '{}' not found on live screen", val)
                    })?
                };
                if platform == "ios" {
                    ios::tap(target, coords.0, coords.1)?;
                } else {
                    android::tap(target, coords.0, coords.1)?;
                }
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
            _ => {}
        }
    }

    Ok(format!(
        "Navigated to '{}' ({} steps, self_healed={}) in {} ms",
        feature,
        steps.len(),
        healed,
        t0.elapsed().as_millis()
    ))
}
