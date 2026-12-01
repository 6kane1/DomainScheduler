//! The automatic interrupt layout of "Optimize devices": the Toolbox's own rules ("Domain layout"). A pure planner:
//! it gets the processor model and the devices and says which processor each device's interrupts go to. Nothing is
//! read from Windows and nothing is written here (the etw area's `IrqAuto` does that, with its backup).
//!
//! The rules:
//!  - Few changes. Only three devices are moved: the graphics card, the USB controller of the mouse and the wired
//!    network card (the first one of each kind). Keyboard and game controllers, audio and everything else stay where
//!    Windows put them. Storage never reaches this planner.
//!  - Game cores first. The game's leading threads take the processors `Top5::slot_candidates` returns (one
//!    processor per physical core, the V-Cache half first on a dual-CCD X3D, P-cores on a hybrid, processor 0 skipped
//!    on 6+ cores). The first five of those physical cores are the game cores: no device goes onto a game core or its
//!    SMT sibling.
//!  - Physical core 0 is never a target: Windows' own timer and default interrupt work already lives there.
//!  - Device cores come from what is left:
//!      dual-CCD X3D: the cores of the half without V-Cache, from the highest core downwards;
//!      Intel hybrid: the graphics card and the network card on E-cores (one each, in different 4-core E-clusters
//!      when two exist); the mouse controller on a P-core that is not a game core, else on an E-core of its own;
//!      everything else: the cores after the game cores, from the highest core downwards.
//!  - One physical core per device, its first logical processor only; two devices never share a physical core.
//!  - When cores run short the order is graphics card, mouse controller, network card. A device without a core is
//!    left alone (Windows places its interrupts); it is never squeezed onto a shared core or a game core.
//!  - 6 physical cores or fewer: no device is moved at all.
//!  - A final check takes back any placement that breaks one of the rules above (it cannot happen; it is the net).

use super::model::Topo;
use crate::auto::top5::Top5;
use crate::base::l::L;
use crate::lf;
use indexmap::{IndexMap, IndexSet};

/// `AutoLogic.SmallCpuCores` (engine area): no device cores on 6 cores or fewer.
const SMALL_CPU_CORES: usize = 6;
/// How many physical cores the game's leading threads keep for themselves (`Top5Policy::SLOTS`).
const GAME_CORES: usize = 5;
/// E-cores share their L2 cache in clusters of four.
const E_CLUSTER: usize = 4;

/// What a device is for the automatic interrupt layout. The declaration order is the importance of an input role on
/// a USB controller (mouse, game controller, keyboard: `IrqAuto::discover`), not the order of placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IrqRole {
    Mouse,
    Controller,
    Gpu,
    Net,
    Keyboard,
}

/// A device that takes part in the layout, with the role that decides its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrqSlot {
    /// device instance id
    pub key: String,
    pub name: String,
    pub role: IrqRole,
    /// The result: the processor its interrupts go to (0 = no core: the device is left alone).
    pub mask: u64,
    /// Placed, but taken back by the final check.
    pub blocked: bool,
    /// The result in words: "moved to processor N: ..." or "left alone: ...".
    pub why: String,
}

impl IrqSlot {
    pub fn new(key: &str, name: &str, role: IrqRole) -> Self {
        IrqSlot { key: key.into(), name: name.into(), role, mask: 0, blocked: false, why: String::new() }
    }
}

/// One physical core.
#[derive(Clone, Debug)]
struct Unit {
    /// first logical processor
    lp: u8,
    /// all its logical processors
    mask: u64,
    llc: u8,
    /// an E-core of a hybrid processor
    e: bool,
    /// its 4-core E-cluster (E-cores only)
    cluster: usize,
    core0: bool,
    game: bool,
    used: bool,
}

/// Where a device core came from (decides the words of the result).
#[derive(Clone, Copy)]
enum Pool {
    Plain,
    NoVCache,
    ECore,
    PCore,
}

/// `IrqLayout` (static class).
pub struct IrqLayout;

impl IrqLayout {
    /// The order in which the three devices get their cores.
    pub const ORDER: [IrqRole; 3] = [IrqRole::Gpu, IrqRole::Mouse, IrqRole::Net];

    /// The game cores of a processor as a mask of whole physical cores (both SMT threads): the first five physical
    /// cores of `Top5::slot_candidates`. `game_mask` is the game's processor mask (0 = every processor).
    pub fn game_cores(t: &Topo, game_mask: u64) -> u64 {
        let cores: IndexSet<u8> = Top5::slot_candidates(t, game_mask).iter().map(|c| c.core).collect();
        let game: IndexSet<u8> = cores.into_iter().take(GAME_CORES).collect();
        t.sets.iter().filter(|s| s.group == 0 && s.lp < 64 && game.contains(&s.core)).fold(0u64, |m, s| m | 1u64 << s.lp)
    }

    /// Plans the layout. The slots come back in the order they were given, each with its processor (`mask`, 0 = left
    /// alone) and the reason in words (`why`). `game_mask`: the game's processor mask, 0 = every processor.
    pub fn plan(t: Option<&Topo>, devices: Vec<IrqSlot>, game_mask: u64) -> Vec<IrqSlot> {
        let mut slots = devices;
        for s in slots.iter_mut() {
            s.mask = 0;
            s.blocked = false;
            s.why.clear();
        }
        if slots.is_empty() {
            return slots;
        }
        let t = match t {
            Some(t) if !t.sets.is_empty() => t,
            _ => {
                for s in slots.iter_mut() {
                    s.why = L::t("left alone: the processor layout could not be read").to_string();
                }
                return slots;
            }
        };

        // ---- the physical cores --------------------------------------------------------------------------------
        let hybrid = t.hybrid();
        let top_eff = t.sets.iter().map(|s| s.eff).max().unwrap_or(0);
        let game = Self::game_cores(t, game_mask);
        let mut groups: IndexMap<u8, Vec<crate::base::model::CpuSet>> = IndexMap::new();
        for s in t.sets.iter().filter(|s| s.group == 0 && s.lp < 64) {
            groups.entry(s.core).or_default().push(*s);
        }
        let mut units: Vec<Unit> = groups
            .values()
            .map(|g| {
                let mask = g.iter().fold(0u64, |m, s| m | 1u64 << s.lp);
                Unit {
                    lp: g.iter().map(|s| s.lp).min().unwrap_or(0),
                    mask,
                    llc: g[0].llc,
                    e: hybrid && g[0].eff != top_eff,
                    cluster: 0,
                    core0: mask & 1 != 0,
                    game: mask & game != 0,
                    used: false,
                }
            })
            .collect();
        units.sort_by_key(|u| u.lp);
        let mut e_seen = 0;
        for u in units.iter_mut().filter(|u| u.e) {
            u.cluster = e_seen / E_CLUSTER;
            e_seen += 1;
        }
        if units.len() <= SMALL_CPU_CORES {
            for s in slots.iter_mut() {
                s.why = lf!("left alone: a processor with {0} cores gives every core to the game; Windows places the interrupts", units.len() as i32);
            }
            return slots;
        }
        // The V-Cache half of a dual-CCD X3D (the same test `Masks::ideal_candidates` uses to put it first).
        let vcache = if !hybrid && t.split().family == "x3d" { t.big_cache_llc } else { None };

        // ---- placement -----------------------------------------------------------------------------------------
        // The highest free core that passes `ok`; never core 0, never a game core.
        fn pick(units: &[Unit], ok: &dyn Fn(&Unit) -> bool) -> Option<usize> {
            (0..units.len()).rev().find(|i| {
                let u = &units[*i];
                !u.used && !u.core0 && !u.game && ok(u)
            })
        }
        let mut gpu_cluster: Option<usize> = None;
        let mut first_seen: IndexSet<IrqRole> = IndexSet::new();
        let mut order: Vec<usize> = Vec::new();
        for role in Self::ORDER {
            order.extend((0..slots.len()).filter(|i| slots[*i].role == role));
        }
        order.extend((0..slots.len()).filter(|i| !Self::ORDER.contains(&slots[*i].role)));
        let mut unit_of: Vec<Option<usize>> = vec![None; slots.len()];
        for si in order {
            let role = slots[si].role;
            if !Self::ORDER.contains(&role) {
                slots[si].why = L::t("left alone: only the graphics card, the mouse controller and the wired network card are moved").to_string();
                continue;
            }
            if !first_seen.insert(role) {
                slots[si].why = L::t("left alone: only one device of each kind gets a core").to_string();
                continue;
            }
            let found: Option<(usize, Pool)> = if hybrid {
                let e_core = |units: &[Unit], avoid: Option<usize>| {
                    avoid.and_then(|c| pick(units, &|u| u.e && u.cluster != c)).or_else(|| pick(units, &|u| u.e)).map(|u| (u, Pool::ECore))
                };
                match role {
                    IrqRole::Gpu => e_core(&units, None),
                    IrqRole::Net => e_core(&units, gpu_cluster),
                    _ => pick(&units, &|u| !u.e).map(|u| (u, Pool::PCore)).or_else(|| {
                        // An E-core of its own: first in a cluster no device sits in yet.
                        let taken: IndexSet<usize> = units.iter().filter(|u| u.e && u.used).map(|u| u.cluster).collect();
                        pick(&units, &|u| u.e && !taken.contains(&u.cluster)).or_else(|| pick(&units, &|u| u.e)).map(|u| (u, Pool::ECore))
                    }),
                }
            } else if let Some(big) = vcache {
                pick(&units, &|u| u.llc != big).map(|u| (u, Pool::NoVCache))
            } else {
                pick(&units, &|_| true).map(|u| (u, Pool::Plain))
            };
            let Some((u, pool)) = found else {
                slots[si].why = L::t("left alone: no free core next to the game's cores; Windows places the interrupts").to_string();
                continue;
            };
            units[u].used = true;
            if role == IrqRole::Gpu && units[u].e {
                gpu_cluster = Some(units[u].cluster);
            }
            unit_of[si] = Some(u);
            let lp = units[u].lp as i32;
            slots[si].mask = 1u64 << units[u].lp;
            slots[si].why = match pool {
                Pool::Plain => lf!("moved to processor {0}: a core of its own behind the game's cores", lp),
                Pool::NoVCache => lf!("moved to processor {0}: a core of its own on the half without V-Cache; the V-Cache half stays with the game", lp),
                Pool::ECore => lf!("moved to processor {0}: an E-core of its own; the P-cores stay with the game", lp),
                Pool::PCore => lf!("moved to processor {0}: a P-core of its own that the game's leading threads do not use", lp),
            };
        }

        // ---- final check ---------------------------------------------------------------------------------------
        let mut seen: IndexSet<usize> = IndexSet::new();
        for (si, s) in slots.iter_mut().enumerate() {
            let Some(u) = unit_of[si] else { continue };
            let unit = &units[u];
            if !unit.core0 && !unit.game && s.mask.count_ones() == 1 && s.mask & unit.mask != 0 && seen.insert(u) {
                continue;
            }
            s.mask = 0;
            s.blocked = true;
            s.why = L::t("left alone: the planned core is not free; Windows places the interrupts").to_string();
        }
        slots
    }

    /// One line for each of the three devices the PC does not have (nothing was found to move).
    pub fn not_found(slots: &[IrqSlot]) -> Vec<String> {
        let mut lines = Vec::new();
        for role in Self::ORDER {
            if slots.iter().any(|s| s.role == role) {
                continue;
            }
            lines.push(
                match role {
                    IrqRole::Gpu => L::t("Graphics card: no separate graphics card was found; nothing to move"),
                    IrqRole::Mouse => L::t("Mouse: its USB controller was not found; nothing to move"),
                    _ => L::t("Network card: no wired network card was found; nothing to move"),
                }
                .to_string(),
            );
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::model::{CpuSet, L3Cache};
    use crate::topo::builder::TopoBuilder;
    use crate::topo::synth::{self, MB};
    use std::collections::HashMap;

    fn s(r: IrqRole) -> IrqSlot {
        let n = format!("{:?}", r);
        IrqSlot::new(&n, &n, r)
    }

    fn three() -> Vec<IrqSlot> {
        vec![s(IrqRole::Mouse), s(IrqRole::Gpu), s(IrqRole::Net)]
    }

    /// name -> processor (-1 = left alone)
    fn plan(t: &Topo, slots: Vec<IrqSlot>) -> HashMap<String, i32> {
        IrqLayout::plan(Some(t), slots, 0).into_iter().map(|s| (s.name, if s.mask == 0 { -1 } else { s.mask.trailing_zeros() as i32 })).collect()
    }

    /// p P-cores with SMT (processors 0..2p, class 1), then e E-cores (class 0), one L3.
    fn hybrid(p: u32, e: u32, name: &str) -> Topo {
        let mut sets = Vec::new();
        for c in 0..p {
            sets.push(CpuSet { id: 256 + 2 * c, lp: (2 * c) as u8, core: (2 * c) as u8, eff: 1, ..Default::default() });
            sets.push(CpuSet { id: 257 + 2 * c, lp: (2 * c + 1) as u8, core: (2 * c) as u8, eff: 1, ..Default::default() });
        }
        for i in 0..e {
            let lp = 2 * p + i;
            sets.push(CpuSet { id: 256 + lp, lp: lp as u8, core: lp as u8, eff: 0, ..Default::default() });
        }
        let n = 2 * p + e;
        let c3 = L3Cache { size: 30 * MB, masks: vec![(0, (1u64 << n) - 1)] };
        TopoBuilder::build(sets, &[c3], name, n as i32)
    }

    fn x7900x3d() -> Topo {
        synth::symmetric(12, true, 6, &[96 * MB, 32 * MB], "AMD Ryzen 9 7900X3D 12-Core Processor", 0)
    }
    fn eight_no_smt() -> Topo {
        synth::symmetric(8, false, 8, &[16 * MB], "8-core no SMT", 0)
    }
    /// V-Cache on the second CCD (the upper half of the processor numbers).
    fn x3d_upper() -> Topo {
        synth::symmetric(16, true, 8, &[32 * MB, 96 * MB], "AMD Ryzen 9 7950X3D 16-Core Processor", 0)
    }

    fn all_topologies() -> Vec<Topo> {
        vec![
            synth::x7800x3d(),
            x7900x3d(),
            synth::x7950x3d(),
            x3d_upper(),
            synth::x7950x(),
            synth::i13900k(),
            hybrid(6, 8, "13th Gen Intel(R) Core(TM) i5-13600K"),
            hybrid(4, 8, "12th Gen Intel(R) Core(TM) i5-12500H-like 4P+8E"),
            hybrid(8, 4, "8P+4E"),
            hybrid(2, 8, "2P+8E"),
            synth::i12400(),
            synth::six(),
            eight_no_smt(),
            synth::symmetric(7, true, 7, &[16 * MB], "7 cores", 0),
            synth::symmetric(4, true, 4, &[8 * MB], "4 cores", 0),
        ]
    }

    #[test]
    fn eight_cores_one_ccd_game_cores_1_to_5_gpu_on_core_7_mouse_on_core_6_network_card_left_alone() {
        let _g = crate::base::hooks::static_hooks(); // the texts are compared in English
        let t = synth::x7800x3d();
        // the game cores: physical cores 1-5 = processors 2-11
        assert_eq!(0xFFC, IrqLayout::game_cores(&t, 0));
        let m = plan(&t, three());
        assert_eq!(14, m["Gpu"]); // core 7, first thread
        assert_eq!(12, m["Mouse"]); // core 6, first thread
        assert_eq!(-1, m["Net"]); // cores 6 and 7 are taken, core 0 is never a target
        let slots = IrqLayout::plan(Some(&t), three(), 0);
        assert!(slots.iter().find(|x| x.role == IrqRole::Gpu).unwrap().why.starts_with("moved to processor 14: a core of its own"));
        assert!(slots.iter().find(|x| x.role == IrqRole::Net).unwrap().why.starts_with("left alone: no free core"));
        // the slots come back in the order they were given
        assert_eq!(vec![IrqRole::Mouse, IrqRole::Gpu, IrqRole::Net], slots.iter().map(|x| x.role).collect::<Vec<_>>());
    }

    #[test]
    fn eight_cores_without_smt_gpu_on_core_7_mouse_on_core_6_network_card_left_alone() {
        let m = plan(&eight_no_smt(), three());
        assert_eq!((7, 6, -1), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    #[test]
    fn twelve_core_dual_ccd_x3d_devices_go_to_the_top_cores_of_the_half_without_vcache() {
        let t = x7900x3d();
        assert_eq!(0xFFC, IrqLayout::game_cores(&t, 0)); // cores 1-5 of the V-Cache half
        let m = plan(&t, three());
        assert_eq!((22, 20, 18), (m["Gpu"], m["Mouse"], m["Net"])); // cores 11, 10, 9
    }

    #[test]
    fn sixteen_core_dual_ccd_x3d_devices_go_to_the_top_cores_of_the_half_without_vcache() {
        let _g = crate::base::hooks::static_hooks();
        let m = plan(&synth::x7950x3d(), three());
        assert_eq!((30, 28, 26), (m["Gpu"], m["Mouse"], m["Net"])); // cores 15, 14, 13
        let slots = IrqLayout::plan(Some(&synth::x7950x3d()), three(), 0);
        assert!(slots.iter().all(|x| x.why.contains("half without V-Cache")));
    }

    #[test]
    fn x3d_with_vcache_on_the_upper_half_keeps_the_devices_on_the_lower_half_without_core_0() {
        let t = x3d_upper();
        assert_eq!(0x03FF_0000, IrqLayout::game_cores(&t, 0)); // cores 8-12
        let m = plan(&t, three());
        assert_eq!((14, 12, 10), (m["Gpu"], m["Mouse"], m["Net"])); // cores 7, 6, 5
    }

    #[test]
    fn sixteen_core_dual_ccd_without_vcache_takes_the_cores_from_the_top() {
        let m = plan(&synth::x7950x(), three());
        assert_eq!((30, 28, 26), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    #[test]
    fn intel_8p_16e_gpu_and_network_card_on_e_cores_of_different_clusters_mouse_on_a_free_p_core() {
        let _g = crate::base::hooks::static_hooks();
        let t = synth::i13900k();
        assert_eq!(0xFFC, IrqLayout::game_cores(&t, 0)); // P-cores 1-5
        let m = plan(&t, three());
        assert_eq!(31, m["Gpu"]); // the last E-core (cluster 28-31)
        assert_eq!(27, m["Net"]); // the last E-core of the next cluster (24-27)
        assert_eq!(14, m["Mouse"]); // P-core 7: not a game core
        let slots = IrqLayout::plan(Some(&t), three(), 0);
        assert!(slots.iter().find(|x| x.role == IrqRole::Mouse).unwrap().why.contains("a P-core of its own"));
        assert!(slots.iter().find(|x| x.role == IrqRole::Gpu).unwrap().why.contains("an E-core of its own"));
    }

    #[test]
    fn intel_6p_8e_has_no_free_p_core_so_the_mouse_takes_an_e_core_of_its_own() {
        let t = hybrid(6, 8, "13th Gen Intel(R) Core(TM) i5-13600K");
        assert_eq!(0xFFC, IrqLayout::game_cores(&t, 0)); // P-cores 1-5; P-core 0 is core 0
        let m = plan(&t, three());
        assert_eq!(19, m["Gpu"]); // E-cluster 16-19
        assert_eq!(15, m["Mouse"]); // the cluster no device sits in yet (12-15)
        assert_eq!(14, m["Net"]); // not the graphics card's cluster
    }

    #[test]
    fn intel_4p_8e_every_p_core_is_a_game_core_and_the_devices_take_e_cores() {
        let t = hybrid(4, 8, "4P+8E");
        assert_eq!(0xFF, IrqLayout::game_cores(&t, 0)); // all four P-cores (processor 0 is not skipped under 6 cores)
        let m = plan(&t, three());
        assert_eq!((15, 11, 10), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    #[test]
    fn one_e_cluster_gives_the_network_card_another_core_of_the_same_cluster() {
        let m = plan(&hybrid(8, 4, "8P+4E"), three());
        assert_eq!((19, 14, 18), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    #[test]
    fn six_cores_or_fewer_move_no_device() {
        let _g = crate::base::hooks::static_hooks();
        for t in [synth::i12400(), synth::six(), synth::symmetric(4, true, 4, &[8 * MB], "4 cores", 0)] {
            let slots = IrqLayout::plan(Some(&t), vec![s(IrqRole::Mouse), s(IrqRole::Gpu), s(IrqRole::Net), s(IrqRole::Keyboard)], 0);
            assert!(slots.iter().all(|x| x.mask == 0));
            assert!(slots.iter().all(|x| x.why.starts_with("left alone: a processor with")));
        }
    }

    #[test]
    fn seven_cores_leave_one_core_and_the_graphics_card_gets_it() {
        let m = plan(&synth::symmetric(7, true, 7, &[16 * MB], "7 cores", 0), three());
        assert_eq!((12, -1, -1), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    #[test]
    fn a_pc_without_a_discrete_graphics_card_moves_the_mouse_and_the_network_card_and_says_so() {
        let _g = crate::base::hooks::static_hooks();
        let slots = IrqLayout::plan(Some(&synth::x7800x3d()), vec![s(IrqRole::Mouse), s(IrqRole::Net)], 0);
        assert_eq!(1u64 << 14, slots[0].mask); // the mouse is first in line now: core 7
        assert_eq!(1u64 << 12, slots[1].mask); // the network card: core 6
        let lines = IrqLayout::not_found(&slots);
        assert_eq!(1, lines.len());
        assert!(lines[0].starts_with("Graphics card: no separate graphics card was found"));
        assert_eq!(3, IrqLayout::not_found(&[]).len());
        assert!(IrqLayout::not_found(&three()).is_empty());
    }

    #[test]
    fn two_network_cards_only_the_first_wired_one_gets_a_core() {
        let _g = crate::base::hooks::static_hooks();
        let devs = vec![IrqSlot::new("N1", "N1", IrqRole::Net), IrqSlot::new("N2", "N2", IrqRole::Net), s(IrqRole::Gpu), s(IrqRole::Mouse)];
        let slots = IrqLayout::plan(Some(&synth::x7950x3d()), devs, 0);
        assert_eq!(1u64 << 26, slots[0].mask);
        assert_eq!(0, slots[1].mask);
        assert_eq!("left alone: only one device of each kind gets a core", slots[1].why);
    }

    #[test]
    fn keyboard_and_game_controllers_are_never_moved() {
        let _g = crate::base::hooks::static_hooks();
        let slots = IrqLayout::plan(Some(&synth::x7950x3d()), vec![s(IrqRole::Keyboard), s(IrqRole::Controller), s(IrqRole::Mouse)], 0);
        assert_eq!((0, 0), (slots[0].mask, slots[1].mask));
        assert!(slots[0].why.starts_with("left alone: only the graphics card"));
        assert_eq!(1u64 << 30, slots[2].mask);
    }

    #[test]
    fn a_game_mask_moves_the_game_cores_and_the_devices_stay_off_them() {
        // the game on processors 4-15 (cores 2-7): its five cores are 2-6, so only core 1 and core 7 are left
        let t = synth::x7800x3d();
        assert_eq!(0x3FF0, IrqLayout::game_cores(&t, 0xFFF0));
        let m = plan_mask(&t, 0xFFF0);
        assert_eq!((14, 2, -1), (m["Gpu"], m["Mouse"], m["Net"]));
    }

    fn plan_mask(t: &Topo, mask: u64) -> HashMap<String, i32> {
        IrqLayout::plan(Some(t), three(), mask).into_iter().map(|s| (s.name, if s.mask == 0 { -1 } else { s.mask.trailing_zeros() as i32 })).collect()
    }

    #[test]
    fn no_processor_model_leaves_everything_alone() {
        let slots = IrqLayout::plan(None, three(), 0);
        assert!(slots.iter().all(|x| x.mask == 0 && !x.why.is_empty()));
        assert!(IrqLayout::plan(Some(&synth::x7800x3d()), Vec::new(), 0).is_empty());
    }

    /// The invariants on every test topology and several device sets: never core 0, never a game core or its SMT
    /// sibling, never two devices on one physical core, one processor per device and always the first thread of its
    /// core, only the three movable kinds, every slot has its reason. Storage has no role at all (`IrqRole` has no
    /// such value): a storage controller cannot be handed to the planner.
    #[test]
    fn invariants_hold_on_every_topology() {
        let sets: Vec<Vec<IrqSlot>> = vec![
            three(),
            vec![s(IrqRole::Gpu)],
            vec![s(IrqRole::Mouse), s(IrqRole::Net)],
            vec![s(IrqRole::Keyboard), s(IrqRole::Controller), s(IrqRole::Mouse), s(IrqRole::Gpu), s(IrqRole::Net)],
            vec![
                IrqSlot::new("M1", "M1", IrqRole::Mouse),
                IrqSlot::new("M2", "M2", IrqRole::Mouse),
                IrqSlot::new("G1", "G1", IrqRole::Gpu),
                IrqSlot::new("G2", "G2", IrqRole::Gpu),
                IrqSlot::new("N1", "N1", IrqRole::Net),
                IrqSlot::new("N2", "N2", IrqRole::Net),
                IrqSlot::new("K", "K", IrqRole::Keyboard),
            ],
        ];
        for t in all_topologies() {
            let core_of = |lp: u32| t.sets.iter().find(|x| x.lp as u32 == lp).unwrap().core;
            let whole = |core: u8| t.sets.iter().filter(|x| x.core == core).fold(0u64, |m, x| m | 1u64 << x.lp);
            let cores: IndexSet<u8> = t.sets.iter().map(|x| x.core).collect();
            for mask in [0u64, t.full_mask() & !0xF, t.full_mask() >> 4] {
                let game = IrqLayout::game_cores(&t, mask);
                for devs in &sets {
                    let slots = IrqLayout::plan(Some(&t), devs.clone(), mask);
                    assert_eq!(devs.len(), slots.len());
                    let mut taken: IndexSet<u8> = IndexSet::new();
                    for (d, x) in devs.iter().zip(&slots) {
                        assert_eq!((&d.key, d.role), (&x.key, x.role), "{}: order", t.name);
                        assert!(!x.why.is_empty() && !x.blocked, "{}: {:?}", t.name, x);
                        if x.mask == 0 {
                            continue;
                        }
                        assert!(cores.len() > 6, "{}: a small processor moved a device", t.name);
                        assert!(IrqLayout::ORDER.contains(&x.role), "{}: {:?} was moved", t.name, x.role);
                        assert_eq!(1, x.mask.count_ones(), "{}: one processor", t.name);
                        let lp = x.mask.trailing_zeros();
                        let core = whole(core_of(lp));
                        assert_eq!(0, core & 1, "{}: core 0", t.name);
                        assert_eq!(0, core & game, "{}: a game core (processor {})", t.name, lp);
                        assert_eq!(lp, core.trailing_zeros(), "{}: the first thread of the core", t.name);
                        assert!(taken.insert(core_of(lp)), "{}: two devices on one core", t.name);
                    }
                    // at most one device of each kind
                    for r in IrqLayout::ORDER {
                        assert!(slots.iter().filter(|x| x.role == r && x.mask != 0).count() <= 1);
                    }
                    // the order when cores run short: a network card never has a core while the mouse has none, etc.
                    let has = |r: IrqRole| slots.iter().any(|x| x.role == r);
                    let got = |r: IrqRole| slots.iter().any(|x| x.role == r && x.mask != 0);
                    if !t.hybrid() {
                        assert!(!(has(IrqRole::Gpu) && !got(IrqRole::Gpu) && (got(IrqRole::Mouse) || got(IrqRole::Net))), "{}", t.name);
                        assert!(!(has(IrqRole::Mouse) && !got(IrqRole::Mouse) && got(IrqRole::Net)), "{}", t.name);
                    }
                }
            }
        }
    }

    /// The game cores are exactly the cores of the first five slot candidates of Top-5.
    #[test]
    fn game_cores_follow_the_top5_candidates() {
        for t in all_topologies() {
            let cands = Top5::slot_candidates(&t, 0);
            let mut cores: Vec<u8> = Vec::new();
            for c in &cands {
                if !cores.contains(&c.core) {
                    cores.push(c.core);
                }
            }
            cores.truncate(5);
            let want = t.sets.iter().filter(|x| cores.contains(&x.core)).fold(0u64, |m, x| m | 1u64 << x.lp);
            assert_eq!(want, IrqLayout::game_cores(&t, 0), "{}", t.name);
        }
    }
}
