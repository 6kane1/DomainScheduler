//! The "NVIDIA driver" tool (2.1.0): the driver's 3D settings by sections, Apply with a backup first, Restore backup,
//! .nip import/export through the Downloads folder (like the Profiles tool). The logic is gpu::nv_drs.

use super::{did, s, task};
use crate::base::app_log::Sev;
use crate::base::l::L;
use crate::base::settings::Settings;
use crate::base::time::DateTime;
use crate::gpu::nv_drs::{self, Op, Target};
use crate::lf;
use serde_json::{json, Value};
use std::path::PathBuf;

fn ru() -> bool {
    L::lang() == "ru"
}

fn downloads() -> PathBuf {
    PathBuf::from(crate::ffi::win::downloads_dir())
}

/// Base + the games Toolbox knows (its watch list), for the "For" choice.
fn targets() -> Vec<Value> {
    let mut v = vec![json!({"key": "base", "label": L::t("All games (global profile)")})];
    let mut seen = Vec::new();
    for g in Settings::watch_list(&Settings::get("WatchList")) {
        let mut e = g.trim().to_lowercase();
        if e.is_empty() {
            continue;
        }
        if !e.ends_with(".exe") {
            e.push_str(".exe");
        }
        if !seen.contains(&e) {
            seen.push(e.clone());
            v.push(json!({"key": e, "label": e}));
        }
    }
    v
}

fn read(a: &Value) -> u64 {
    nv_drs::demo_backend_if_asked();
    let t = Target::from_key(&s(a, "target"));
    task(move || {
        let mut st = nv_drs::state_json(&t, ru());
        st["targets"] = Value::Array(targets());
        st["driver"] = json!(nv_drs::driver_version());
        st["files"] = json!(nv_drs::nip_files(&downloads()));
        st
    })
}

fn apply(a: &Value) -> u64 {
    let t = Target::from_key(&s(a, "target"));
    let changes: Vec<(u32, Op)> = a["changes"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|c| {
                    let id = nv_drs::parse_hex(c["id"].as_str()?)?;
                    Some((id, match c["value"].as_u64() {
                        Some(v) if v <= u32::MAX as u64 => Op::Set(v as u32),
                        Some(_) => return None,
                        None => Op::Delete,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    task(move || match nv_drs::apply(&t, &changes, &DateTime::utc_now().to_o()) {
        Ok(a) => {
            did(lf!("NVIDIA driver: {0} settings written ({1})", a.written, t.key()), Sev::Info);
            json!({"ok": true, "written": a.written, "unknown": unknown_text(&a.unknown)})
        }
        Err(e) => {
            did(lf!("NVIDIA driver: {0}", L::t(&e).to_string()), Sev::Error);
            json!({"ok": false, "error": L::t(&e)})
        }
    })
}

fn restore() -> u64 {
    task(|| match nv_drs::restore() {
        Ok(n) => {
            did(lf!("NVIDIA driver: {0} settings put back", n), Sev::Info);
            json!({"ok": true, "restored": n})
        }
        Err(e) => json!({"ok": false, "error": L::t(&e)}),
    })
}

fn export(a: &Value) -> u64 {
    let t = Target::from_key(&s(a, "target"));
    task(move || {
        let r = nv_drs::export_profile(&t, false).and_then(|p| {
            let n = p.settings.len();
            let name = match &t {
                Target::Base => "base".to_string(),
                Target::App(e) => e.trim_end_matches(".exe").to_string(),
            };
            let day = DateTime::utc_now().to_o().chars().take(10).collect::<String>();
            // a new file, never through a link and never over another one
            let path = crate::ffi::update_service::UpdateService::put_in_downloads(&format!("DomainOS-NVIDIA-{}-{}.nip", name, day), &nv_drs::nip_bytes(&nv_drs::write_nip(&[p])))
                .ok_or_else(|| L::t("The file could not be written to Downloads").to_string())?;
            Ok((PathBuf::from(path), n))
        });
        match r {
            Ok((p, n)) => {
                crate::ffi::update_service::UpdateService::show_file(&p.to_string_lossy());
                did(lf!("NVIDIA driver: {0} settings written to {1}", n, p.to_string_lossy().to_string()), Sev::Info);
                json!({"ok": true, "file": p.to_string_lossy(), "count": n})
            }
            Err(e) => json!({"ok": false, "error": L::t(&e)}),
        }
    })
}

/// The .nip file the user picked in the Open dialog (a full path), or a file name in Downloads.
fn load_plan(file: &str) -> Result<nv_drs::ImportPlan, String> {
    let p = std::path::Path::new(file);
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if name.is_empty() || !name.to_lowercase().ends_with(".nip") {
        return Err("Choose a .nip file".into());
    }
    let path = if p.is_absolute() { p.to_path_buf() } else { downloads().join(&name) };
    let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if len > 16 << 20 {
        return Err("The file is too large for a profile file".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    nv_drs::import_plan(&nv_drs::decode_text(&bytes))
}

/// "Left out, this driver does not know them: A, B, C" (empty when none).
fn unknown_text(ids: &[u32]) -> String {
    if ids.is_empty() {
        return String::new();
    }
    let ru = ru();
    let mut names: Vec<String> = ids.iter().take(10).map(|id| nv_drs::setting_name(*id, ru)).collect();
    if ids.len() > 10 {
        names.push(format!("+{}", ids.len() - 10));
    }
    lf!("Left out, this driver does not know them ({0}): {1}", ids.len(), names.join(", "))
}

fn file_name(file: &str) -> String {
    std::path::Path::new(file).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string())
}

fn import_preview(a: &Value) -> u64 {
    let file = s(a, "file");
    task(move || match load_plan(&file) {
        Ok(p) => {
            let ru = ru();
            let lines: Vec<Value> = p
                .lines
                .iter()
                .filter(|l| l.now.as_ref() != Some(&l.new))
                .map(|l| {
                    json!({
                        "profile": if l.target == Target::Base { L::t("Base").to_string() } else { l.target.key() },
                        "name": nv_drs::setting_name(l.id, ru), "known": l.known,
                        "now": l.now.as_ref().map(|v| nv_drs::val_label(l.id, v, ru)).unwrap_or_else(|| "\u{2014}".into()),
                        "new": nv_drs::val_label(l.id, &l.new, ru),
                    })
                })
                .collect();
            {
                let mut notes: Vec<String> = Vec::new();
                for nm in &p.to_base {
                    notes.push(if nm.is_empty() { L::t("A profile without a name and without programs goes to the base profile (all games).").to_string() } else { lf!("The profile \"{0}\" has no programs: it goes to the base profile (all games).", nm.clone()) });
                }
                if !p.skipped_ids.is_empty() {
                    let names: Vec<String> = p.skipped_ids.iter().take(8).map(|id| nv_drs::setting_name(*id, ru)).collect();
                    notes.push(lf!("Left out (a value type that cannot be written): {0}", names.join(", ")));
                }
                json!({"ok": true, "file": file, "name": file_name(&file), "profiles": p.profiles, "total": p.lines.len(), "unknown": p.unknown(), "skipped": p.skipped, "changes": p.changes(), "lines": lines, "notes": notes})
            }
        }
        Err(e) => json!({"ok": false, "error": L::t(&e)}),
    })
}

fn import_apply(a: &Value) -> u64 {
    let file = s(a, "file");
    task(move || match load_plan(&file).and_then(|p| nv_drs::import_apply(&p, &DateTime::utc_now().to_o())) {
        Ok(a) => {
            did(lf!("NVIDIA driver: {0} settings imported from {1}", a.written, file_name(&file)), Sev::Info);
            let u = unknown_text(&a.unknown);
            if !u.is_empty() {
                did(lf!("NVIDIA driver: {0}", u.clone()), Sev::Info);
            }
            json!({"ok": true, "written": a.written, "unknown": u})
        }
        Err(e) => {
            did(lf!("NVIDIA driver: {0}", L::t(&e).to_string()), Sev::Error);
            json!({"ok": false, "error": L::t(&e)})
        }
    })
}

pub fn start(name: &str, a: &Value) -> Option<u64> {
    Some(match name {
        "nvd_read" => read(a),
        "nvd_apply" => apply(a),
        "nvd_restore" => restore(),
        "nvd_export" => export(a),
        "nvd_import_preview" => import_preview(a),
        "nvd_import_apply" => import_apply(a),
        _ => return None,
    })
}
