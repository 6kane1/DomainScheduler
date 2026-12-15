//! 2.1.2-test6 (owner 15.12.2026): the priority class of Valorant and Fortnite from their profile, set by Windows itself.
//! Toolbox never opens a game under Vanguard or Easy Anti-Cheat; instead it writes the class Windows gives the process
//! when it starts: Image File Execution Options\<exe>\PerfOptions, CpuPriorityClass (documented by Microsoft for
//! per-program performance options). Only values Toolbox wrote itself are changed or removed (the list "IfeoOwned"):
//! a value the user or another program put there is left alone. The factory profile of both games says Above normal.
//! Turned off (Game threads off, the class set back to "as the game sets it", the factory reset): the value goes.

use crate::auto::games::Games;
use crate::base::ci;
use crate::base::settings::Settings;

pub const IFEO: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
/// The games this is for: no process access for them, so the class can only come this way.
pub const GAMES: [&str; 2] = ["VALORANT-Win64-Shipping.exe", "FortniteClient-Win64-Shipping.exe"];
const OWNED: &str = "IfeoOwned";

/// CpuPriorityClass for a profile class (Windows' PerfOptions numbers); None = nothing to write. High is never written
/// (2.0.2: it can take time from sound, input and system services).
pub fn class_value(class: &str) -> Option<u32> {
    match ci::lower(class.trim()).as_str() {
        "above" => Some(6),
        "below" => Some(5),
        "idle" => Some(1),
        _ => None,
    }
}

fn owned() -> Vec<String> {
    Settings::get(OWNED).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}
fn set_owned(list: &[String]) {
    let _ = if list.is_empty() { Settings::reset(OWNED) } else { Settings::set(OWNED, &list.join(",")) };
}

/// What should be written now for each game: its profile's class while Game threads is on.
pub fn wanted() -> Vec<(&'static str, Option<u32>)> {
    let on = Settings::get_bool_or("AutoThreads", true);
    GAMES.iter().map(|&exe| (exe, if on { class_value(&Games::profile(exe).class) } else { None })).collect()
}

/// Brings the registry in line with `wanted()`. Lines for the journal (empty when nothing changed).
pub fn sync() -> Vec<String> {
    apply(&wanted())
}

/// Removes every value Toolbox wrote (factory reset, Undo Domain OS).
pub fn reset() -> Vec<String> {
    apply(&GAMES.iter().map(|&exe| (exe, None)).collect::<Vec<_>>())
}

#[cfg(windows)]
fn apply(want: &[(&str, Option<u32>)]) -> Vec<String> {
    use crate::native::reg::{Hive, Key};
    let mut lines = Vec::new();
    let mut own = owned();
    for (exe, v) in want {
        let path = format!(r"{}\{}\PerfOptions", IFEO, exe);
        let ours = own.iter().any(|o| ci::eq(o, exe));
        let cur = Key::open(Hive::LocalMachine, &path, false).and_then(|k| k.get_dword("CpuPriorityClass"));
        match v {
            Some(v) => {
                if cur == Some(*v) && ours {
                    continue;
                }
                if cur.is_some() && !ours {
                    lines.push(format!("{exe}: a priority class set by someone else is left as it is"));
                    continue;
                }
                match Key::create(Hive::LocalMachine, &path).and_then(|k| k.set(
                    "CpuPriorityClass", &crate::native::reg::RegValue::Dword(*v))) {
                    Ok(()) => {
                        if !ours {
                            own.push(exe.to_string());
                        }
                        lines.push(format!("{exe}: Windows starts it with priority class {v}"));
                    }
                    Err(e) => lines.push(format!("{exe}: priority class not written: {e}")),
                }
            }
            None => {
                if !ours {
                    continue;
                }
                if let Some(k) = Key::open(Hive::LocalMachine, &path, true) {
                    let _ = k.delete_value("CpuPriorityClass", false);
                    let empty = k.value_names().is_empty() && k.subkey_names().is_empty();
                    drop(k);
                    if empty {
                        if let Some(p) = Key::open(Hive::LocalMachine, &format!(r"{}\{}", IFEO, exe), true) {
                            let _ = p.delete_subkey("PerfOptions");
                        }
                    }
                }
                own.retain(|o| !ci::eq(o, exe));
                lines.push(format!("{exe}: the priority class at start is back to the game's own"));
            }
        }
    }
    set_owned(&own);
    lines
}

#[cfg(not(windows))]
fn apply(_want: &[(&str, Option<u32>)]) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ifeo_class_values_never_high() {
        assert_eq!(class_value("above"), Some(6));
        assert_eq!(class_value("below"), Some(5));
        assert_eq!(class_value("idle"), Some(1));
        assert_eq!(class_value("high"), None);
        assert_eq!(class_value("normal"), None);
        assert_eq!(class_value(""), None);
    }

    #[test]
    fn ifeo_factory_profiles_of_both_games_say_above() {
        for exe in GAMES {
            assert_eq!(Games::factory(exe).map(|p| p.class), Some("above".to_string()), "{exe}");
        }
    }
}
