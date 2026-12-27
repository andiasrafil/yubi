use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

// Standard core allowlist (compatible with Xcode + XCTest)
const IOS_STANDARD_CORE: &[&str] = &[
    "com.apple.CoreSimulator.*",
    "com.apple.SpringBoard",
    "com.apple.backboardd",
    "com.apple.runningboardd",
    "com.apple.UserEventAgent-System",
    "com.apple.cfprefsd.*",
    "com.apple.distnoted.*",
    "com.apple.notifyd",
    "com.apple.syslogd",
    "com.apple.aslmanager",
    "com.apple.systemstatusd",
    "com.apple.xpc.launchd.*",
    "com.apple.mobile.installd",
    "com.apple.MobileInstallationHelperService",
    "com.apple.lsd",
    "com.apple.containermanagerd",
    "com.apple.pluginkit.pkd",
    "com.apple.InputUI",
    "com.apple.fontservicesd",
    "com.apple.iconservices.*",
    "com.apple.pasteboard.pasted",
    "com.apple.localizationswitcherd",
    "com.apple.usernotificationsd",
    "com.apple.configd_sim",
    "com.apple.nsurlsessiond",
    "com.apple.securityd",
    "com.apple.trustd",
    "com.apple.tccd",
    "com.apple.mDNSResponder*",
    "com.apple.AccessibilityUIServer",
    "com.apple.accessibility.*",
    "com.apple.testmanagerd*",
    "com.apple.dt.*",
];

// Ultra-slim profile tailored for yubi native IndigoHID (no XCTest / testmanagerd needed)
const IOS_YUBI_CORE: &[&str] = &[
    "com.apple.CoreSimulator.*",
    "com.apple.SpringBoard",
    "com.apple.backboardd",
    "com.apple.runningboardd",
    "com.apple.UserEventAgent-System",
    "com.apple.cfprefsd.*",
    "com.apple.distnoted.*",
    "com.apple.notifyd",
    "com.apple.syslogd",
    "com.apple.xpc.launchd.*",
    "com.apple.mobile.installd",
    "com.apple.MobileInstallationHelperService",
    "com.apple.lsd",
    "com.apple.containermanagerd",
    "com.apple.pluginkit.pkd",
    "com.apple.InputUI",
    "com.apple.fontservicesd",
    "com.apple.configd_sim",
    "com.apple.nsurlsessiond",
    "com.apple.securityd",
    "com.apple.trustd",
    "com.apple.tccd",
    "com.apple.mDNSResponder*",
    "com.apple.AccessibilityUIServer",
    "com.apple.accessibility.*",
];

// Curated safe-to-disable iOS Simulator bloatware groups (never touches SpringBoard/FrontBoard/UIKit/SimulatorBridge)
const IOS_GROUPS: &[(&str, &[&str])] = &[
    ("push", &["com.apple.apsd", "com.apple.apsd.sim"]),
    ("photos", &["com.apple.assetsd", "com.apple.photolibraryd", "com.apple.photoanalysisd", "com.apple.mediaanalysisd", "com.apple.medialibraryd", "com.apple.cloudphotod"]),
    ("maps", &["com.apple.locationd", "com.apple.geod", "com.apple.navd", "com.apple.routined", "com.apple.mapspushd"]),
    ("icloud", &["com.apple.cloudd", "com.apple.bird", "com.apple.accountsd", "com.apple.akd", "com.apple.syncdefaultsd", "com.apple.ckdiscretionaryd", "com.apple.ProtectedCloudKeySyncing"]),
    ("siri", &["com.apple.assistantd", "com.apple.assistant_service", "com.apple.siriactionsd", "com.apple.siriknowledged", "com.apple.siriinferenced", "com.apple.triald", "com.apple.proactived", "com.apple.duetexpertd", "com.apple.knowledge-agent", "com.apple.BiomeAgent"]),
    ("spotlight", &["com.apple.corespotlightd", "com.apple.searchd", "com.apple.suggestd", "com.apple.spotlightknowledged", "com.apple.parsec-fbf"]),
    ("comms", &["com.apple.imagent", "com.apple.identityservicesd", "com.apple.contactsd", "com.apple.calaccessd", "com.apple.remindd", "com.apple.homed", "com.apple.sharingd", "com.apple.rapportd"]),
    ("wallet", &["com.apple.passd", "com.apple.financed", "com.apple.nfcd"]),
    ("health", &["com.apple.healthd", "com.apple.fitnesscoachingd", "com.apple.healthappd"]),
    ("media", &["com.apple.mediaremoted", "com.apple.itunesstored", "com.apple.appstored", "com.apple.bookassetd", "com.apple.amsaccountsd", "com.apple.amsengagementd"]),
    ("widgets", &["com.apple.PosterBoard", "com.apple.chronod", "com.apple.weatherd", "com.apple.newsd", "com.apple.stocksd", "com.apple.tipsd", "com.apple.mobilecal"]),
    ("telemetry", &["com.apple.analyticsd", "com.apple.diagnosticd", "com.apple.symptomsd", "com.apple.osanalytics.osanalyticshelper", "com.apple.ReportCrash", "com.apple.gamed", "com.apple.ScreenTimeAgent", "com.apple.UsageTrackingAgent"]),
];

// Extra daemons safe to disable under `--profile yubi` (native IndigoHID doesn't need XCTest runner)
const IOS_YUBI_EXTRA_DISABLE: &[&str] = &[
    "com.apple.testmanagerd",
    "com.apple.dt.instruments.dtsecurity",
    "com.apple.dt.xctestd",
];

const ANDROID_GROUPS: &[(&str, &[&str])] = &[
    ("assistant", &["com.google.android.googlequicksearchbox", "com.google.android.as", "com.google.android.as.oss", "com.google.android.tts", "com.google.android.marvin.talkback", "com.google.android.projection.gearhead"]),
    ("photos", &["com.google.android.apps.photos", "com.android.camera2", "com.google.android.GoogleCamera", "com.android.gallery3d"]),
    ("media", &["com.google.android.youtube", "com.google.android.apps.youtube.music", "com.google.android.videos", "com.google.android.apps.books", "com.google.android.apps.magazines", "com.google.android.apps.podcasts", "com.android.musicfx"]),
    ("maps", &["com.google.android.apps.maps"]),
    ("browser", &["com.android.chrome"]),
    ("productivity", &["com.google.android.apps.docs", "com.google.android.calendar", "com.google.android.gm", "com.google.android.keep", "com.google.android.deskclock", "com.google.android.calculator", "com.google.android.apps.nbu.files"]),
    ("comms", &["com.google.android.apps.messaging", "com.google.android.dialer", "com.google.android.contacts", "com.google.android.apps.tachyon", "com.android.messaging", "com.android.dialer", "com.android.contacts", "com.android.calllogbackup", "com.android.cellbroadcastreceiver", "com.android.ims"]),
    ("playstore", &["com.android.vending", "com.google.android.gms.supervision", "com.google.android.play.games"]),
    ("wellbeing", &["com.google.android.apps.wellbeing", "com.google.android.apps.safetyhub", "com.google.android.apps.restore", "com.google.android.setupwizard"]),
    ("ui_extras", &["com.android.wallpaper.livepicker", "com.android.wallpapercropper", "com.android.dreams.basic", "com.android.dreams.phototable", "com.android.bips", "com.android.printspooler", "com.android.bookmarkprovider", "com.android.egg", "com.google.android.apps.wallpaper", "com.google.android.apps.pixel.agent"]),
    ("telemetry", &["com.google.android.feedback", "com.google.android.partnersetup", "com.google.android.onetimeinitializer", "com.google.android.configupdater", "com.google.mainline.telemetry", "com.android.traceur", "com.android.hotwordenrollment.okgoogle", "com.android.hotwordenrollment.xgoogle"]),
];

fn home_dir() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}

fn glob_match(pat: &str, text: &str) -> bool {
    if let Some(prefix) = pat.strip_suffix('*') {
        text.starts_with(prefix)
    } else {
        pat == text
    }
}

fn expand_ios_keep(keep_csv: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for tok in keep_csv.unwrap_or("").split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let low = tok.to_lowercase();
        if let Some((_, list)) = IOS_GROUPS.iter().find(|(g, _)| *g == low) {
            out.extend(list.iter().map(|s| s.to_string()));
        } else {
            out.push(tok.to_string());
        }
    }
    out
}

fn slim_record_path(udid: &str) -> PathBuf {
    home_dir().join(".cache/bonsai").join(format!("slim-{}.txt", udid))
}

/// Measure total RSS (MB) and process count of simulator processes for a given platform/target.
pub fn measure_sim_ram_mb(platform: &str, udid: &str) -> (f64, usize) {
    if platform == "ios" {
        // Find all processes whose command line contains the simulator UDID or are children of its launchd_sim
        let out = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,rss=,command="])
            .output();
        let Ok(o) = out else { return (0.0, 0); };
        let text = String::from_utf8_lossy(&o.stdout);
        let mut procs: Vec<(i32, i32, f64, String)> = Vec::new();
        let mut root_pid: Option<i32> = None;

        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 4 { continue; }
            let pid = parts[0].parse::<i32>().unwrap_or(0);
            let ppid = parts[1].parse::<i32>().unwrap_or(0);
            let rss_kb = parts[2].parse::<f64>().unwrap_or(0.0);
            let cmd = parts[3..].join(" ");
            if cmd.contains("launchd_sim") && cmd.contains(udid) {
                root_pid = Some(pid);
            }
            procs.push((pid, ppid, rss_kb, cmd));
        }

        let mut total_kb = 0.0;
        let mut count = 0usize;
        if let Some(rpid) = root_pid {
            // Collect launchd_sim and all descendants (BFS)
            let mut matched = std::collections::HashSet::new();
            matched.insert(rpid);
            let mut changed = true;
            while changed {
                changed = false;
                for (pid, ppid, _, _) in &procs {
                    if matched.contains(ppid) && !matched.contains(pid) {
                        matched.insert(*pid);
                        changed = true;
                    }
                }
            }
            for (pid, _, rss_kb, _) in &procs {
                if matched.contains(pid) {
                    total_kb += rss_kb;
                    count += 1;
                }
            }
        } else {
            // Fallback: match any process referencing UDID
            for (_, _, rss_kb, cmd) in &procs {
                if cmd.contains(udid) {
                    total_kb += rss_kb;
                    count += 1;
                }
            }
        }
        (total_kb / 1024.0, count)
    } else {
        // Android: sum qemu-system processes
        let out = Command::new("/bin/ps").args(["-axo", "rss=,command="]).output();
        let Ok(o) = out else { return (0.0, 0); };
        let mut total_kb = 0.0;
        let mut count = 0usize;
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 2 { continue; }
            let rss_kb = parts[0].parse::<f64>().unwrap_or(0.0);
            let cmd = parts[1..].join(" ");
            if cmd.contains("qemu-system") {
                total_kb += rss_kb;
                count += 1;
            }
        }
        (total_kb / 1024.0, count)
    }
}

fn is_ios_booted(udid: &str) -> bool {
    let out = Command::new("/usr/bin/xcrun")
        .args(["simctl", "list", "devices", "booted"])
        .output();
    if let Ok(o) = out {
        String::from_utf8_lossy(&o.stdout).contains(udid)
    } else {
        false
    }
}

fn list_running_ios_daemons(udid: &str) -> Vec<String> {
    let out = Command::new("/usr/bin/xcrun")
        .args(["simctl", "spawn", udid, "launchctl", "list"])
        .output();
    let mut list = Vec::new();
    if let Ok(o) = out {
        for line in String::from_utf8_lossy(&o.stdout).lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 && parts[0] != "-" {
                list.push(parts[2].to_string());
            }
        }
    }
    list.sort();
    list.dedup();
    list
}

fn write_preboot_disabled_plist(udid: &str, labels: &[String]) -> Result<PathBuf, String> {
    let dir = home_dir()
        .join("Library/Developer/CoreSimulator/Devices")
        .join(udid)
        .join("data/var/db/com.apple.xpc.launchd");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating launchd db dir: {}", e))?;
    let plist_path = dir.join("disabled.plist");

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for l in labels {
        xml.push_str(&format!("\t<key>{}</key>\n\t<true/>\n", l));
    }
    xml.push_str("</dict>\n</plist>\n");
    fs::write(&plist_path, xml).map_err(|e| format!("Failed writing disabled.plist: {}", e))?;
    Ok(plist_path)
}

pub fn run_slim(
    platform: &str,
    target: &str,
    profile: &str,
    keep_csv: Option<&str>,
    enable: bool,
    reboot: bool,
    save_snapshot: Option<&str>,
    dry_run: bool,
) -> Result<(), String> {
    if platform == "ios" {
        run_ios_slim(target, profile, keep_csv, enable, reboot, dry_run)
    } else {
        run_android_slim(target, keep_csv, enable, save_snapshot, dry_run)
    }
}

fn parallel_simctl_launchctl(udid: &str, daemons: &[String], disable_and_remove: bool) {
    let workers = 4usize.min(daemons.len().max(1));
    let chunk_size = (daemons.len() + workers - 1) / workers;
    thread::scope(|s| {
        for chunk in daemons.chunks(chunk_size) {
            s.spawn(move || {
                for label in chunk {
                    let target = format!("system/{}", label);
                    if disable_and_remove {
                        let _ = Command::new("/usr/bin/xcrun")
                            .args(["simctl", "spawn", udid, "launchctl", "disable", &target])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                        let _ = Command::new("/usr/bin/xcrun")
                            .args(["simctl", "spawn", udid, "launchctl", "remove", label])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    } else {
                        let _ = Command::new("/usr/bin/xcrun")
                            .args(["simctl", "spawn", udid, "launchctl", "enable", &target])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                }
            });
        }
    });
}

fn run_ios_slim(
    udid: &str,
    profile: &str,
    keep_csv: Option<&str>,
    enable: bool,
    reboot: bool,
    dry_run: bool,
) -> Result<(), String> {
    let t0 = Instant::now();
    let core = if profile == "yubi" { IOS_YUBI_CORE } else { IOS_STANDARD_CORE };
    let kept = expand_ios_keep(keep_csv);
    let rec = slim_record_path(udid);
    let booted = is_ios_booted(udid);

    if dry_run {
        println!(
            "[dry-run] iOS slim ({}) target={} profile={} booted={} core_patterns={} kept={}",
            if enable { "on" } else { "off" },
            udid,
            profile,
            booted,
            core.len(),
            kept.len()
        );
        return Ok(());
    }

    if !enable {
        let daemons: Vec<String> = fs::read_to_string(&rec)
            .unwrap_or_default()
            .lines()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if booted && !daemons.is_empty() {
            parallel_simctl_launchctl(udid, &daemons, false);
        }
        let plist = home_dir()
            .join("Library/Developer/CoreSimulator/Devices")
            .join(udid)
            .join("data/var/db/com.apple.xpc.launchd/disabled.plist");
        let _ = fs::remove_file(plist);
        let _ = fs::remove_file(&rec);
        if reboot && booted {
            let _ = Command::new("/usr/bin/xcrun").args(["simctl", "shutdown", udid]).status();
            let _ = Command::new("/usr/bin/xcrun").args(["simctl", "boot", udid]).status();
        }
        println!("Restored iOS simulator {} ({} daemons re-enabled) in {} ms", udid, daemons.len(), t0.elapsed().as_millis());
        return Ok(());
    }

    // If shutdown and we already have a cached daemon list (or default groups), write pre-boot disabled.plist
    if !booted {
        let mut preboot_labels: Vec<String> = Vec::new();
        for (g, list) in IOS_GROUPS {
            if !kept.iter().any(|k| k == g) {
                preboot_labels.extend(list.iter().map(|s| s.to_string()));
            }
        }
        if profile == "yubi" {
            preboot_labels.push("com.apple.testmanagerd".into());
            preboot_labels.push("com.apple.PosterBoard".into());
            preboot_labels.push("com.apple.chronod".into());
            preboot_labels.push("com.apple.weatherd".into());
            preboot_labels.push("com.apple.suggestd".into());
        }
        preboot_labels.sort();
        preboot_labels.dedup();
        let path = write_preboot_disabled_plist(udid, &preboot_labels)?;
        if let Some(p) = rec.parent() { let _ = fs::create_dir_all(p); }
        let _ = fs::write(&rec, preboot_labels.join("\n"));
        println!(
            "Pre-boot slimmed iOS {} ({} daemons written to {}) in {} ms — boot headlessly with `xcrun simctl boot {}`",
            udid,
            preboot_labels.len(),
            path.display(),
            t0.elapsed().as_millis(),
            udid
        );
        return Ok(());
    }

    // Live booted simulator: disable+remove ONLY curated safe bloatware that is currently running
    let (ram_before, proc_before) = measure_sim_ram_mb("ios", udid);
    let running: std::collections::HashSet<String> = list_running_ios_daemons(udid).into_iter().collect();
    let keep_groups: Vec<String> = keep_csv
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut candidates: Vec<String> = Vec::new();
    for (g, list) in IOS_GROUPS {
        if keep_groups.iter().any(|k| k == g) { continue; }
        for svc in *list {
            if !kept.iter().any(|p| glob_match(p, svc)) {
                candidates.push((*svc).to_string());
            }
        }
    }
    if profile == "yubi" {
        for svc in IOS_YUBI_EXTRA_DISABLE {
            if !kept.iter().any(|p| glob_match(p, svc)) {
                candidates.push((*svc).to_string());
            }
        }
    }
    let mut to_disable: Vec<String> = candidates
        .into_iter()
        .filter(|s| running.contains(s))
        .collect();
    to_disable.sort();
    to_disable.dedup();

    if let Some(p) = rec.parent() { let _ = fs::create_dir_all(p); }
    let _ = fs::write(&rec, to_disable.join("\n"));

    if !to_disable.is_empty() {
        // Direct simulator-native `launchctl disable` + `launchctl remove` across 16 parallel threads
        // (avoids host `/bin/sh` Abort trap: 6 and drops RAM immediately without reboot)
        parallel_simctl_launchctl(udid, &to_disable, true);
    }

    if reboot {
        let _ = Command::new("/usr/bin/xcrun").args(["simctl", "shutdown", udid]).status();
        let _ = Command::new("/usr/bin/xcrun").args(["simctl", "boot", udid]).status();
        let _ = Command::new("/usr/bin/xcrun").args(["simctl", "bootstatus", udid, "-b"]).status();
    } else {
        // Brief settle for booted-out processes to exit
        thread::sleep(Duration::from_millis(1200));
    }

    let (ram_after, proc_after) = measure_sim_ram_mb("ios", udid);
    let saved = (ram_before - ram_after).max(0.0);
    let pct = if ram_before > 0.0 { (saved / ram_before) * 100.0 } else { 0.0 };

    println!(
        "Slimmed iOS {} [profile={}] ({} daemons disabled+booted-out) in {} ms",
        udid,
        profile,
        to_disable.len(),
        t0.elapsed().as_millis()
    );
    println!(
        "  RAM: {:.0} MB -> {:.0} MB (-{:.1}%, saved {:.0} MB) | Procs: {} -> {}",
        ram_before, ram_after, pct, saved, proc_before, proc_after
    );
    Ok(())
}

fn run_android_slim(
    serial: &str,
    keep_csv: Option<&str>,
    enable: bool,
    save_snapshot: Option<&str>,
    dry_run: bool,
) -> Result<(), String> {
    let t0 = Instant::now();
    let keeps: Vec<String> = keep_csv
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut pkgs = Vec::new();
    for (g, list) in ANDROID_GROUPS {
        if keeps.iter().any(|k| k == g) { continue; }
        pkgs.extend(list.iter().copied());
    }

    if dry_run {
        println!(
            "[dry-run] Android slim ({}) target={} packages={} snapshot={:?}",
            if enable { "on" } else { "off" },
            serial,
            pkgs.len(),
            save_snapshot
        );
        return Ok(());
    }

    let (ram_before, _) = measure_sim_ram_mb("android", serial);
    let list = pkgs.join(" ");
    let sh = if enable {
        format!(
            "for p in {list}; do pm disable-user --user 0 $p >/dev/null 2>&1 || true; am force-stop $p >/dev/null 2>&1 || true; done; \
             settings put global window_animation_scale 0; settings put global transition_animation_scale 0; \
             settings put global animator_duration_scale 0; settings put global background_process_limit 2; \
             pm trim-caches 256M >/dev/null 2>&1 || true"
        )
    } else {
        format!(
            "for p in {list}; do pm enable $p >/dev/null 2>&1 || true; done; \
             settings put global window_animation_scale 1; settings put global transition_animation_scale 1; \
             settings put global animator_duration_scale 1; settings delete global background_process_limit >/dev/null 2>&1 || true"
        )
    };
    let status = Command::new("adb")
        .args(["-s", serial, "shell", &sh])
        .status()
        .map_err(|e| format!("Failed running adb: {}", e))?;
    if !status.success() {
        return Err(format!("adb shell failed on {}", serial));
    }

    if let Some(snap) = save_snapshot {
        let _ = Command::new("adb")
            .args(["-s", serial, "emu", "avd", "snapshot", "save", snap])
            .status();
        println!("  Saved golden QuickBoot snapshot '{}' (launch with -snapshot {} -read-only -no-snapshot-save)", snap, snap);
    }

    thread::sleep(Duration::from_millis(800));
    let (ram_after, _) = measure_sim_ram_mb("android", serial);
    let saved = (ram_before - ram_after).max(0.0);
    println!(
        "{} Android {} ({} packages) in {} ms | Host QEMU RAM: {:.0} MB -> {:.0} MB (saved {:.0} MB)",
        if enable { "Slimmed" } else { "Restored" },
        serial,
        pkgs.len(),
        t0.elapsed().as_millis(),
        ram_before,
        ram_after,
        saved
    );
    Ok(())
}

// MARK: - Sentei Clone (APFS Copy-on-Write Simulator & AVD Cloning — preserves Keychain, Passkeys & Sessions)

pub fn clone_simulator(
    platform: &str,
    target: &str,
    new_name: &str,
    auto_shutdown: bool,
) -> Result<String, String> {
    let t0 = Instant::now();
    if new_name.trim().is_empty() {
        return Err("Missing --name for cloned simulator/AVD".into());
    }

    if platform == "ios" {
        if is_ios_booted(target) {
            if auto_shutdown {
                let _ = Command::new("/usr/bin/xcrun")
                    .args(["simctl", "shutdown", target])
                    .status();
            } else {
                return Err(format!(
                    "Source simulator {} is currently Booted. Shut it down first or pass --shutdown.",
                    target
                ));
            }
        }
        let out = Command::new("/usr/bin/xcrun")
            .args(["simctl", "clone", target, new_name])
            .output()
            .map_err(|e| format!("Failed running xcrun simctl clone: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "simctl clone failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let new_udid = String::from_utf8_lossy(&out.stdout).trim().to_string();

        // Also copy Sentei slim record so `--off` restore works identically on the clone
        let src_rec = slim_record_path(target);
        if src_rec.exists() && !new_udid.is_empty() {
            let _ = fs::copy(&src_rec, slim_record_path(&new_udid));
        }

        Ok(format!(
            "Cloned iOS simulator '{}' -> '{}' (UDID: {}) via APFS CoW in {} ms (preserves Keychain, Passkeys, installed apps & Sentei state)",
            target,
            new_name,
            new_udid,
            t0.elapsed().as_millis()
        ))
    } else {
        // Android AVD clone via macOS APFS CoW (`cp -cR`)
        let avd_root = home_dir().join(".android/avd");
        let src_dir = avd_root.join(format!("{}.avd", target));
        let src_ini = avd_root.join(format!("{}.ini", target));
        if !src_dir.exists() || !src_ini.exists() {
            return Err(format!(
                "Source Android AVD '{}' not found in {}",
                target,
                avd_root.display()
            ));
        }
        let safe_new: String = new_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let dst_dir = avd_root.join(format!("{}.avd", safe_new));
        let dst_ini = avd_root.join(format!("{}.ini", safe_new));
        if dst_dir.exists() || dst_ini.exists() {
            return Err(format!("Target AVD '{}' already exists", safe_new));
        }

        // APFS Copy-on-Write clone on macOS (`cp -cR`), fallback to standard `cp -R` on non-APFS
        let st = Command::new("/bin/cp")
            .args(["-cR", &src_dir.to_string_lossy(), &dst_dir.to_string_lossy()])
            .status()
            .map_err(|e| format!("Failed cloning AVD directory: {}", e))?;
        if !st.success() {
            let st2 = Command::new("/bin/cp")
                .args(["-R", &src_dir.to_string_lossy(), &dst_dir.to_string_lossy()])
                .status()
                .map_err(|e| format!("Fallback cp -R failed: {}", e))?;
            if !st2.success() {
                return Err("Failed copying Android AVD directory".into());
            }
        }

        // Write updated <new>.ini pointing to cloned .avd directory
        let ini_text = fs::read_to_string(&src_ini).map_err(|e| e.to_string())?;
        let patched_ini = ini_text.replace(
            &format!("{}.avd", target),
            &format!("{}.avd", safe_new),
        );
        fs::write(&dst_ini, patched_ini).map_err(|e| e.to_string())?;

        // Patch avd.ini.displayname / AvdId inside config.ini
        let cfg_path = dst_dir.join("config.ini");
        if let Ok(cfg) = fs::read_to_string(&cfg_path) {
            let patched = cfg
                .lines()
                .map(|l| {
                    if l.starts_with("AvdId=") {
                        format!("AvdId={}", safe_new)
                    } else if l.starts_with("avd.ini.displayname=") {
                        format!("avd.ini.displayname={}", new_name)
                    } else {
                        l.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n") + "\n";
            let _ = fs::write(&cfg_path, patched);
        }

        // Remove stale lock files so cloned AVD boots immediately
        for lock in ["hardware-qemu.ini.lock", "multiinstance.lock", "read-snapshot.txt"] {
            let _ = fs::remove_file(dst_dir.join(lock));
        }

        Ok(format!(
            "Cloned Android AVD '{}' -> '{}' ({}) via APFS CoW in {} ms (preserves accounts, passkeys, apps & QuickBoot snapshots)",
            target,
            safe_new,
            dst_dir.display(),
            t0.elapsed().as_millis()
        ))
    }
}
