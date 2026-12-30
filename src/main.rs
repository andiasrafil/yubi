mod android;
mod diag;
mod flow;
mod ios;
mod map;
mod mcp;
mod record;
mod refs;
mod slim;

use std::env;
use std::fs;
use std::process;

fn flag_val(args: &[String], names: &[&str]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if names.contains(&args[i].as_str()) {
            return args.get(i + 1).cloned();
        }
        i += 1;
    }
    None
}

fn die(msg: &str) -> ! {
    eprintln!("yubi error: {}", msg);
    process::exit(1);
}

fn is_ios_udid(target: &str) -> bool {
    target.len() == 36 && target.chars().filter(|&c| c == '-').count() == 4
}

fn detect_platform(target: &str, explicit: Option<&str>) -> &'static str {
    if let Some(p) = explicit {
        if p.eq_ignore_ascii_case("ios") { return "ios"; }
        if p.eq_ignore_ascii_case("android") { return "android"; }
    }
    if is_ios_udid(target) { "ios" } else { "android" }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        println!("yubi 0.7.0 (指) — Zero-dependency native UI automation for iOS Simulator & Android Emulator");
        println!("Auto-detects platform from --target (<iOS-UDID> or <Android-Serial>), or pass --platform ios|android.");
        println!();
        println!("Commands:");
        println!("  devices                                                 List iOS Simulators & Android Emulators");
        println!("  tap    -t <TARGET> -x <X> -y <Y>                        Inject native tap (IndigoHID / ADB TCP)");
        println!("  swipe  -t <TARGET> --x1 .. --y1 .. --x2 .. --y2 ..      Inject native swipe");
        println!("  type   -t <TARGET> --text <TEXT>                        Type text");
        println!("  button -t <TARGET> <home|back|lock|siri|recents|enter>  Press hardware/nav button");
        println!("  describe-ui -t <TARGET> [--interactive]                 Dump UI accessibility tree with @e1 refs");
        println!("  screenshot  -t <TARGET> [-o out.png] [--display p]      Capture PNG screenshot (auto-handles iPhone Duo)");
        println!("  posture -t <TARGET> <folded|unfolded|half|geometry WxH> Switch foldable posture or resize display");
        println!("  map    <save|list|goto> [feature] [-t <TARGET>]         Save & replay semantic feature navigation maps");
        println!("  logs   -t <TARGET> [--app <NAME>] [--lines 40] [--all]  Fetch recent error/crash logs (lossless backup)");
        println!("  flow   -t <TARGET> <file.flow|file.yaml>                Run single E2E flow (.flow or Maestro .yaml)");
        println!("  test   -t <TARGET> <dir|file> [--junit x] [--markdown m] [--artifacts dir]");
        println!("  record <start|status|export out.yaml|stop> [--app id]   Record CLI/MCP actions -> deterministic .yaml");
        println!("  serve  -t <TARGET>                                      Start resident daemon (iOS HID / Android sh)");
        println!("  stop   -t <TARGET>                                      Stop resident daemon");
        println!("  slim   -t <TARGET> [--profile yubi|standard] [--off]    Sentei (剪定) simulator pruning (alias: sentei)");
        println!("  sentei clone -t <UDID|AVD> --name <NEW> [--shutdown]    APFS CoW clone simulator/AVD (keeps Passkeys & Keychain)");
        println!("  mcp                                                     Start native JSON-RPC 2.0 MCP stdio server");
        return;
    }

    let sub = args[0].as_str();
    let rest = &args[1..];
    let plat_flag = flag_val(rest, &["--platform", "-p"]);

    match sub {
        "version" | "--version" | "-v" => println!("yubi 0.7.0"),
        "mcp" => mcp::serve_stdio(),
        "record" => {
            let action = rest.first().map(|s| s.as_str()).unwrap_or("status");
            match action {
                "start" => {
                    let app = flag_val(rest, &["--app", "--app-id"]);
                    match record::start(app.as_deref()) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
                }
                "status" => println!("{}", record::status()),
                "stop" => match record::stop() { Ok(m) => println!("{}", m), Err(e) => die(&e) },
                "export" => {
                    let out = rest.get(1).cloned().unwrap_or_else(|| "recorded_flow.yaml".into());
                    let keep = rest.iter().any(|a| a == "--keep");
                    match record::export_yaml(&out, keep) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
                }
                _ => die("Usage: yubi record <start|status|export out.yaml|stop> [--app <id>]"),
            }
        }
        "install-app" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let path = rest.iter().find(|a| !a.starts_with('-') && *a != &target).unwrap_or_else(|| die("Missing app path"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::install_app(plat, &target, path) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
        }
        "launch-app" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let app_id = rest.iter().find(|a| !a.starts_with('-') && *a != &target).unwrap_or_else(|| die("Missing app_id"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::launch_app(plat, &target, app_id) { Ok(m) => { record::log_step("launch", app_id); println!("{}", m); } Err(e) => die(&e) }
        }
        "terminate-app" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let app_id = rest.iter().find(|a| !a.starts_with('-') && *a != &target).unwrap_or_else(|| die("Missing app_id"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::terminate_app(plat, &target, app_id) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
        }
        "list-apps" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::list_apps(plat, &target) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
        }
        "clipboard" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let txt = flag_val(rest, &["--set", "--text"]);
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::clipboard(plat, &target, txt.as_deref()) { Ok(m) => println!("{}", m), Err(e) => die(&e) }
        }
        "map" => {
            let action = rest.first().map(|s| s.as_str()).unwrap_or("list");
            match action {
                "list" => match map::list_features() {
                    Ok(m) => println!("{}", m),
                    Err(e) => die(&e),
                },
                "save" => {
                    let feature = rest.get(1).cloned().unwrap_or_else(|| die("Usage: yubi map save <feature> -t <TARGET> [--step tap_label:Foo] [--deep-link url]"));
                    let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
                    let dl = flag_val(rest, &["--deep-link", "--url"]);
                    let mut steps = Vec::new();
                    let mut k = 0;
                    while k < rest.len() {
                        if rest[k] == "--step" {
                            if let Some(v) = rest.get(k + 1) { steps.push(v.clone()); }
                            k += 2;
                        } else {
                            k += 1;
                        }
                    }
                    let plat = detect_platform(&target, plat_flag.as_deref());
                    match map::save_feature(plat, &target, &feature, &steps, dl.as_deref()) {
                        Ok(m) => println!("{}", m),
                        Err(e) => die(&e),
                    }
                }
                "goto" => {
                    let feature = rest.get(1).cloned().unwrap_or_else(|| die("Usage: yubi map goto <feature> -t <TARGET>"));
                    let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
                    let plat = detect_platform(&target, plat_flag.as_deref());
                    match map::goto_feature(plat, &target, &feature) {
                        Ok(m) => println!("{}", m),
                        Err(e) => die(&e),
                    }
                }
                _ => die("Usage: yubi map <save|list|goto> ..."),
            }
        }
        "screenshot" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let out = flag_val(rest, &["-o", "--out", "--path"]);
            let disp = flag_val(rest, &["--display", "-d"]);
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::take_screenshot_display(plat, &target, out.as_deref(), disp.as_deref()) {
                Ok(m) => println!("{}", m),
                Err(e) => die(&e),
            }
        }
        "posture" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let disp = flag_val(rest, &["--display", "-d"]);
            let pos: Vec<&String> = rest.iter().filter(|a| !a.starts_with('-') && *a != &target && disp.as_deref() != Some(a.as_str())).collect();
            let mode = pos.first().map(|s| s.as_str()).unwrap_or_else(|| die("Usage: yubi posture -t <TARGET> <folded|unfolded|half|geometry> [WxH]"));
            let geom = pos.get(1).map(|s| s.as_str());
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::set_posture(plat, &target, mode, geom, disp.as_deref()) {
                Ok(m) => { record::log_step("posture", mode); println!("{}", m); }
                Err(e) => die(&e),
            }
        }
        "logs" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let app = flag_val(rest, &["--app", "--bundle", "--pkg"]);
            let lines: usize = flag_val(rest, &["--lines", "-n"]).and_then(|s| s.parse().ok()).unwrap_or(40);
            let errors_only = !rest.iter().any(|a| a == "--all");
            let plat = detect_platform(&target, plat_flag.as_deref());
            match diag::fetch_logs(plat, &target, app.as_deref(), lines, errors_only) {
                Ok(m) => println!("{}", m),
                Err(e) => die(&e),
            }
        }
        "slim" | "sentei" => {
            if rest.first().map(|s| s.as_str()) == Some("clone") {
                let sub_rest = &rest[1..];
                let target = flag_val(sub_rest, &["--target", "-t", "--udid", "-u", "--avd"]).unwrap_or_else(|| die("Usage: yubi sentei clone -t <UDID|AVD> --name <NewName> [--platform ios|android] [--shutdown]"));
                let name = flag_val(sub_rest, &["--name", "-n"]).unwrap_or_else(|| die("Missing --name <NewName>"));
                let plat = detect_platform(&target, plat_flag.as_deref());
                let auto_sd = sub_rest.iter().any(|a| a == "--shutdown");
                match slim::clone_simulator(plat, &target, &name, auto_sd) {
                    Ok(m) => println!("{}", m),
                    Err(e) => die(&e),
                }
                return;
            }
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            let profile = flag_val(rest, &["--profile"]).unwrap_or_else(|| "yubi".into());
            let keep = flag_val(rest, &["--keep"]);
            let save_snap = flag_val(rest, &["--save-snapshot"]);
            let enable = !rest.iter().any(|a| a == "--off" || a == "off");
            let reboot = rest.iter().any(|a| a == "--reboot");
            let dry_run = rest.iter().any(|a| a == "--dry-run" || a == "-n");
            if let Err(e) = slim::run_slim(plat, &target, &profile, keep.as_deref(), enable, reboot, save_snap.as_deref(), dry_run) {
                die(&e);
            }
        }
        "devices" => {
            println!("=== iOS Simulators (CoreSimulator) ===");
            match ios::list_devices_json() {
                Ok(j) => println!("{}", j),
                Err(e) => println!("(unavailable: {})", e),
            }
            println!("=== Android Devices (ADB TCP :5037) ===");
            match android::list_devices() {
                Ok(s) if !s.trim().is_empty() => print!("{}", s),
                Ok(_) => println!("(no online devices)"),
                Err(e) => println!("(unavailable: {})", e),
            }
        }
        "serve" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::serve(&target)
            } else {
                android::serve(&target)
            };
            if let Err(e) = res { die(&e); }
        }
        "stop" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::stop_daemon(&target)
            } else {
                android::stop_daemon(&target)
            };
            match res {
                Ok(m) => println!("{}", m),
                Err(e) => die(&e),
            }
        }
        "tap" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let ref_arg = rest.iter().find(|a| a.starts_with("@e")).cloned();
            let id_arg = flag_val(rest, &["--id"]);
            let label_arg = flag_val(rest, &["--label", "--text"]);
            let (x, y) = if let Some(r) = ref_arg {
                let cached = refs::load_refs(&target);
                refs::find_by_ref(&cached, &r).unwrap_or_else(|| die(&format!("Ref '{}' not found in cache for {}", r, target)))
            } else if let Some(ref id_q) = id_arg {
                let mut cached = refs::load_refs(&target);
                if refs::find_by_id(&cached, &id_q).is_none() {
                    let _ = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                        ios::describe_ui(&target)
                    } else {
                        android::describe_ui(&target, false)
                    };
                    cached = refs::load_refs(&target);
                }
                refs::find_by_id(&cached, &id_q).unwrap_or_else(|| die(&format!("Element id='{}' not found", id_q)))
            } else if let Some(ref lbl_q) = label_arg {
                let mut cached = refs::load_refs(&target);
                if refs::find_by_label(&cached, &lbl_q).is_none() {
                    let _ = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                        ios::describe_ui(&target)
                    } else {
                        android::describe_ui(&target, false)
                    };
                    cached = refs::load_refs(&target);
                }
                refs::find_by_label(&cached, &lbl_q).unwrap_or_else(|| die(&format!("Element label='{}' not found", lbl_q)))
            } else {
                let x: f64 = flag_val(rest, &["-x", "--x"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing -x (or @eN / --id / --label)"));
                let y: f64 = flag_val(rest, &["-y", "--y"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing -y"));
                (x, y)
            };
            if rest.iter().any(|a| a == "--dry-run") {
                if let Some(ref l) = label_arg { record::log_step("tap_label", l); }
                else if let Some(ref id) = id_arg { record::log_step("tap_id", id); }
                else { record::log_step("tap_xy", &format!("{:.0}, {:.0}", x, y)); }
                println!("tap {} ({:.0}, {:.0})", target, x, y);
                return;
            }
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::tap(&target, x, y)
            } else {
                android::tap(&target, x, y)
            };
            if let Err(e) = res { die(&e); }
            if let Some(ref l) = label_arg { record::log_step("tap_label", l); }
            else if let Some(ref id) = id_arg { record::log_step("tap_id", id); }
            else { record::log_step("tap_xy", &format!("{:.0}, {:.0}", x, y)); }
        }
        "swipe" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let x1: f64 = flag_val(rest, &["--x1"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing --x1"));
            let y1: f64 = flag_val(rest, &["--y1"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing --y1"));
            let x2: f64 = flag_val(rest, &["--x2"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing --x2"));
            let y2: f64 = flag_val(rest, &["--y2"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| die("Missing --y2"));
            let steps: i32 = flag_val(rest, &["--steps"]).and_then(|s| s.parse().ok()).unwrap_or(10);
            let dur: i32 = flag_val(rest, &["--duration"]).and_then(|s| s.parse().ok()).unwrap_or(250);
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::swipe(&target, x1, y1, x2, y2, steps, dur)
            } else {
                android::swipe(&target, x1, y1, x2, y2, dur)
            };
            if let Err(e) = res { die(&e); }
        }
        "type" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let text = flag_val(rest, &["--text"]).unwrap_or_else(|| die("Missing --text"));
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::type_text(&target, &text)
            } else {
                android::type_text(&target, &text)
            };
            if let Err(e) = res { die(&e); }
        }
        "button" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let btn = rest.iter().find(|a| !a.starts_with('-') && *a != &target).map(|s| s.as_str()).unwrap_or("home");
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::button(&target, btn)
            } else {
                android::button(&target, btn)
            };
            if let Err(e) = res { die(&e); }
        }
        "describe-ui" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let interactive = rest.iter().any(|a| a == "--interactive" || a == "-i");
            if let Some(xml_path) = flag_val(rest, &["--from-xml"]) {
                let xml = fs::read_to_string(&xml_path).unwrap_or_else(|e| die(&e.to_string()));
                let elems = android::parse_xml_to_refs(&xml, interactive);
                refs::save_refs(&target, &elems);
                print!("{}", refs::format_refs(&elems));
                return;
            }
            let res = if detect_platform(&target, plat_flag.as_deref()) == "ios" {
                ios::describe_ui(&target)
            } else {
                android::describe_ui(&target, interactive)
            };
            match res {
                Ok(out) => print!("{}", out),
                Err(e) => die(&e),
            }
        }
        "open-url" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let url = rest.iter().find(|a| !a.starts_with('-') && *a != &target).unwrap_or_else(|| die("Missing URL"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            if let Err(e) = flow::open_url(plat, &target, url) { die(&e); }
            record::log_step("open_url", url);
        }
        "wait-idle" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let timeout: u64 = flag_val(rest, &["--timeout"]).and_then(|s| s.parse().ok()).unwrap_or(10);
            let interval: u64 = flag_val(rest, &["--interval"]).and_then(|s| s.parse().ok()).unwrap_or(300);
            let plat = detect_platform(&target, plat_flag.as_deref());
            match flow::wait_idle(plat, &target, timeout, interval) {
                Ok(ms) => println!("Idle after {} ms", ms),
                Err(e) => die(&e),
            }
        }
        "wait-for" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let needle = rest.iter().find(|a| !a.starts_with('-') && *a != &target).unwrap_or_else(|| die("Missing text to wait for"));
            let timeout: u64 = flag_val(rest, &["--timeout"]).and_then(|s| s.parse().ok()).unwrap_or(10);
            let plat = detect_platform(&target, plat_flag.as_deref());
            match flow::wait_for(plat, &target, needle, timeout) {
                Ok(ms) => println!("Found '{}' after {} ms", needle, ms),
                Err(e) => die(&e),
            }
        }
        "flow" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let file = flag_val(rest, &["--file", "-f"])
                .or_else(|| rest.iter().find(|a| !a.starts_with('-') && *a != &target).cloned())
                .unwrap_or_else(|| die("Missing flow file"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            if let Err(e) = flow::run_unified_flow(plat, &target, &file) { die(&e); }
        }
        "test" => {
            let target = flag_val(rest, &["--target", "-t", "--udid", "-u", "--serial", "-s"]).unwrap_or_else(|| die("Missing --target"));
            let junit = flag_val(rest, &["--junit"]);
            let markdown = flag_val(rest, &["--markdown", "--md"]);
            let artifacts = flag_val(rest, &["--artifacts", "--artifacts-dir"]);
            let dry_run = rest.iter().any(|a| a == "--dry-run");
            let path = rest
                .iter()
                .find(|a| {
                    !a.starts_with('-')
                        && *a != &target
                        && junit.as_deref() != Some(a.as_str())
                        && markdown.as_deref() != Some(a.as_str())
                        && artifacts.as_deref() != Some(a.as_str())
                })
                .cloned()
                .unwrap_or_else(|| die("Missing test file or directory"));
            let plat = detect_platform(&target, plat_flag.as_deref());
            if let Err(e) = flow::run_test_suite(
                plat,
                &target,
                &path,
                junit.as_deref(),
                markdown.as_deref(),
                artifacts.as_deref(),
                dry_run,
            ) {
                die(&e);
            }
        }
        _ => die(&format!("Unknown subcommand: {}", sub)),
    }
}
