//! Virtual processors: every tool of the Toolbox that depends on the processor, run on a list of real processor layouts.
//! Each processor is described the way Windows describes it (the CPU Set and cache buffers, byte for byte), so the whole
//! way is tested: parsing, the split, the masks, the interrupt layout, the core reserve, the pages, and the game session
//! (game mask = CPU Sets, process affinity, thread priorities, programs' cores) with everything put back at the end.
//! Nothing here touches a real system: the process layer, the settings and the registry are fakes.

use super::*;
use crate::base::model::CpuSet;
use crate::engine::programs::Programs;
use crate::topo::builder::TopoBuilder;
use crate::topo::core_split::CoreSplit;
use crate::topo::game_mask::GameMask;
use crate::topo::irq_layout::{IrqLayout, IrqRole, IrqSlot};
use serde_json::json;

const MB: u64 = 1 << 20;

/// A run of equal physical cores.
#[derive(Clone, Copy)]
struct Cl {
    n: u32,
    threads: u32,
    eff: u8,
    l3: u64, // the size of this run's own L3 domain; 0 = in the domain of the run before it
}
const fn c(n: u32, threads: u32, eff: u8, l3_mb: u64) -> Cl {
    Cl { n, threads, eff, l3: l3_mb * MB }
}

struct Cpu {
    name: &'static str,
    runs: Vec<Cl>,
    /// what the split must say: "x3d", "hybrid", or the code of "nothing to split"
    want: &'static str,
    /// logical processors Windows reports when it differs from the visible ones
    reported: i32,
    no_cache: bool,
}

fn cpu(name: &'static str, runs: &[Cl], want: &'static str) -> Cpu {
    Cpu { name, runs: runs.to_vec(), want, reported: 0, no_cache: false }
}

/// The buffers GetSystemCpuSetInformation and GetLogicalProcessorInformationEx(RelationCache) would give.
fn buffers(v: &Cpu) -> (Vec<u8>, Vec<u8>, i32) {
    let (mut sets, mut caches) = (Vec::new(), Vec::new());
    let (mut lp, mut llc, mut dom, mut size) = (0u32, 0u32, 0u64, 0u64);
    let (mut grp, mut total) = (0u16, 0i32);
    let cache = |caches: &mut Vec<u8>, size: u64, mask: u64, g: u16| {
        if size == 0 || mask == 0 {
            return;
        }
        let mut e = vec![0u8; 56];
        e[0..4].copy_from_slice(&2i32.to_le_bytes());
        e[4..8].copy_from_slice(&56i32.to_le_bytes());
        e[8] = 3;
        e[12..16].copy_from_slice(&(size as u32).to_le_bytes());
        e[38..40].copy_from_slice(&1u16.to_le_bytes());
        e[40..48].copy_from_slice(&mask.to_le_bytes());
        e[48..50].copy_from_slice(&g.to_le_bytes());
        caches.extend(e);
    };
    for r in &v.runs {
        if r.l3 != 0 {
            cache(&mut caches, size, dom, grp);
            dom = 0;
            size = r.l3;
            if lp + r.n * r.threads > 64 {
                grp += 1;
                lp = 0;
            }
            llc = lp;
        }
        for _ in 0..r.n {
            let core = lp;
            for _ in 0..r.threads {
                let mut e = vec![0u8; 32];
                e[0..4].copy_from_slice(&32i32.to_le_bytes());
                e[8..12].copy_from_slice(&(256 + grp as u32 * 64 + lp).to_le_bytes());
                e[12..14].copy_from_slice(&grp.to_le_bytes());
                e[14] = lp as u8;
                e[15] = core as u8;
                e[16] = llc as u8;
                e[18] = r.eff;
                sets.extend(e);
                dom |= 1u64 << lp;
                lp += 1;
                total += 1;
            }
        }
    }
    cache(&mut caches, size, dom, grp);
    if v.no_cache {
        caches.clear();
    }
    (sets, caches, if v.reported != 0 { v.reported } else { total })
}

fn topo(v: &Cpu) -> Topo {
    let (s, k, n) = buffers(v);
    TopoBuilder::build(TopoBuilder::parse_cpu_sets(&s), &TopoBuilder::parse_l3(&k), v.name, n)
}

fn amd(name: &'static str, cores: u32, t: u32, l3: u64) -> Cpu {
    cpu(name, &[c(cores, t, 0, l3)], "single")
}
fn dual(name: &'static str, per: u32, t: u32, a: u64, b: u64, want: &'static str) -> Cpu {
    cpu(name, &[c(per, t, 0, a), c(per, t, 0, b)], want)
}
fn hybrid(name: &'static str, p: u32, pt: u32, e: u32, l3: u64) -> Cpu {
    cpu(name, &[c(p, pt, 1, l3), c(e, 1, 0, 0)], "hybrid")
}

fn catalogue() -> Vec<Cpu> {
    let mut v = vec![
        // AMD, one die with V-Cache, SMT on and off
        amd("AMD Ryzen 7 9800X3D 8-Core Processor", 8, 2, 96),
        amd("AMD Ryzen 7 9800X3D 8-Core Processor (SMT off)", 8, 1, 96),
        amd("AMD Ryzen 7 7800X3D 8-Core Processor", 8, 2, 96),
        amd("AMD Ryzen 7 5800X3D 8-Core Processor", 8, 2, 96),
        amd("AMD Ryzen 5 7600X3D 6-Core Processor", 6, 2, 96),
        // AMD, two dies, one with V-Cache: the die with the cache first, second, SMT on and off
        dual("AMD Ryzen 9 9950X3D 16-Core Processor", 8, 2, 96, 32, "x3d"),
        dual("AMD Ryzen 9 9950X3D 16-Core Processor", 8, 1, 96, 32, "x3d"),
        dual("AMD Ryzen 9 9950X3D 16-Core Processor", 8, 2, 32, 96, "x3d"),
        dual("AMD Ryzen 9 9950X3D 16-Core Processor", 8, 1, 32, 96, "x3d"),
        dual("AMD Ryzen 9 9900X3D 12-Core Processor", 6, 2, 96, 32, "x3d"),
        dual("AMD Ryzen 9 9900X3D 12-Core Processor", 6, 1, 96, 32, "x3d"),
        dual("AMD Ryzen 9 7950X3D 16-Core Processor", 8, 2, 96, 32, "x3d"),
        dual("AMD Ryzen 9 7900X3D 12-Core Processor", 6, 2, 96, 32, "x3d"),
        // both dies with V-Cache: nothing to split by
        dual("AMD Ryzen 9 9950X3D2 16-Core Processor", 8, 2, 96, 96, "equal"),
        // a die switched off in BIOS; cores hidden from Windows
        amd("AMD Ryzen 9 7950X3D 16-Core Processor", 8, 2, 96),
        dual("AMD Ryzen 9 7950X3D 16-Core Processor", 6, 2, 96, 32, "sku"),
        // AMD without V-Cache
        amd("AMD Ryzen 7 9700X 8-Core Processor", 8, 2, 32),
        amd("AMD Ryzen 7 7700X 8-Core Processor", 8, 1, 32),
        amd("AMD Ryzen 5 7600 6-Core Processor", 6, 2, 32),
        amd("AMD Ryzen 5 5600 6-Core Processor", 6, 1, 32),
        dual("AMD Ryzen 9 9950X 16-Core Processor", 8, 2, 32, 32, "equal"),
        dual("AMD Ryzen 9 7900X 12-Core Processor", 6, 2, 32, 32, "equal"),
        dual("AMD Ryzen 9 5950X 16-Core Processor", 8, 1, 32, 32, "equal"),
        dual("AMD Ryzen 7 3700X 8-Core Processor", 4, 2, 16, 16, "equal"),
        dual("AMD Ryzen 3 3100 4-Core Processor", 2, 2, 8, 8, "equal"),
        cpu("AMD Ryzen 9 3950X 16-Core Processor", &[c(4, 2, 0, 16), c(4, 2, 0, 16), c(4, 2, 0, 16), c(4, 2, 0, 16)], "domains"),
        cpu("AMD Ryzen Threadripper 7960X 24-Cores", &[c(6, 2, 0, 32), c(6, 2, 0, 32), c(6, 2, 0, 32), c(6, 2, 0, 32)], "domains"),
        cpu("AMD Ryzen Threadripper 7980X 64-Cores", &[c(8, 2, 0, 32); 8], "groups"),
        // AMD hybrid (fast and compact cores, two L3 domains)
        cpu("AMD Ryzen AI 9 HX 370", &[c(4, 2, 1, 16), c(8, 2, 0, 8)], "hybrid"),
        // Intel, P-cores only
        amd("Intel(R) Core(TM) i3-14100F", 4, 2, 12),
        amd("12th Gen Intel(R) Core(TM) i5-12400F", 6, 2, 18),
        amd("12th Gen Intel(R) Core(TM) i5-12400F (HT off)", 6, 1, 18),
        amd("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz", 8, 1, 12),
        amd("Intel(R) Core(TM) i9-10900K CPU @ 3.70GHz", 10, 2, 20),
        amd("Intel(R) Core(TM) i9-14900K (E-cores off)", 8, 2, 36),
        amd("Intel(R) Pentium(R) Gold G7400", 2, 2, 6),
        // Intel P + E
        hybrid("12th Gen Intel(R) Core(TM) i5-12600K", 6, 2, 4, 20),
        hybrid("13th Gen Intel(R) Core(TM) i5-13600KF", 6, 2, 8, 24),
        hybrid("Intel(R) Core(TM) i7-14700K", 8, 2, 12, 33),
        hybrid("Intel(R) Core(TM) i9-14900K", 8, 2, 16, 36),
        hybrid("Intel(R) Core(TM) i9-14900K (HT off)", 8, 1, 16, 36),
        hybrid("Intel(R) Core(TM) i3-N (2P+8E)", 2, 2, 8, 12),
        hybrid("Intel(R) Core(TM) 1P+4E", 1, 2, 4, 8),
        // Core Ultra: no HT, P and E cores interleaved in Windows' numbering
        cpu(
            "Intel(R) Core(TM) Ultra 9 285K",
            &[c(2, 1, 1, 36), c(8, 1, 0, 0), c(4, 1, 1, 0), c(8, 1, 0, 0), c(2, 1, 1, 0)],
            "hybrid",
        ),
        // three classes of cores
        cpu("Intel(R) Core(TM) Ultra 7 155H", &[c(6, 2, 2, 24), c(8, 1, 1, 0), c(2, 1, 0, 0)], "hybrid"),
        // small and odd machines
        amd("Dual core", 2, 1, 4),
        amd("One core", 1, 1, 4),
        amd("One core with SMT", 1, 2, 4),
        amd("32 cores", 32, 2, 64),
        amd("64 cores without SMT", 64, 1, 256),
    ];
    v.push(Cpu { name: "Virtual machine without cache sizes", runs: vec![c(8, 1, 0, 1)], want: "nocache", reported: 0, no_cache: true });
    v.push(Cpu { name: "AMD Ryzen 9 9950X3D with hidden processors", runs: vec![c(6, 2, 0, 96), c(6, 2, 0, 32)], want: "probe", reported: 32, no_cache: false });
    v.push(cpu("SMT on for a part of the cores", &[c(4, 2, 0, 96), c(8, 1, 0, 32)], "mixed-smt"));
    v
}

fn tag(v: &Cpu, t: &Topo) -> String {
    format!("{} [{} cores, {} threads]", v.name, t.physical_count, t.logical_count)
}

fn cores_of(t: &Topo, m: u64) -> std::collections::BTreeSet<(u16, u8)> {
    t.sets.iter().filter(|s| s.group == 0 && s.lp < 64 && m >> s.lp & 1 != 0).map(|s| (s.group, s.core)).collect()
}

fn group0(t: &Topo) -> u64 {
    t.sets.iter().filter(|s| s.group == 0 && s.lp < 64).fold(0, |m, s| m | 1u64 << s.lp)
}

/// Everything that is only arithmetic, for one processor.
fn check_logic(n: &str, t: &Topo, want: &str) {
    let sp = t.split();
    let full = group0(t);
    // the split
    match want {
        "" => {}
        "x3d" | "hybrid" => {
            assert_eq!(want, sp.family, "{n}: family");
            assert!(sp.can_split(), "{n}: must split: {}", sp.why());
        }
        code => {
            assert!(!sp.can_split(), "{n}: must not split");
            assert_eq!(code, sp.code, "{n}: the reason");
        }
    }
    if sp.can_split() {
        assert_eq!(full, sp.game | sp.non_game, "{n}: the halves cover every processor");
        assert_eq!(0, sp.game & sp.non_game, "{n}: the halves do not overlap");
        assert!(CoreSplit::smt_whole(t, sp.game) && CoreSplit::smt_whole(t, sp.non_game), "{n}: whole cores only");
        let top = t.sets.iter().map(|s| s.eff).max().unwrap();
        for s in &t.sets {
            let in_game = sp.game >> s.lp & 1 != 0;
            if sp.family == "hybrid" {
                assert_eq!(s.eff == top, in_game, "{n}: P-cores and only P-cores are the game half (processor {})", s.lp);
            } else {
                assert_eq!(Some(s.llc) == t.big_cache_llc, in_game, "{n}: the V-Cache die is the game half (processor {})", s.lp);
            }
        }
    }
    // the base masks of the game mask / affinity / programs tools
    for spec in ["all", "auto", "game", "nongame", "vcache", "pcores", "ecores", "ccd0", "ccd1", "ccd2", "all+nosmt", "all+nocore0", "all+nosmt+nocore0", "game+nosmt", "pcores+nosmt", "ccd1+nosmt", "0x5", "1-3", "0,2", "nonsense"] {
        let r = Masks::resolve(t, spec);
        assert_ne!(0, r.mask, "{n}: {spec}: a mask is never empty");
        assert_eq!(0, r.mask & !t.full_mask(), "{n}: {spec}: no processors that do not exist");
        assert!(!r.set_ids.is_empty(), "{n}: {spec}: CPU Sets");
        let ids: HashSet<u32> = t.sets.iter().map(|s| s.id).collect();
        assert!(r.set_ids.iter().all(|i| ids.contains(i)), "{n}: {spec}: only ids Windows gave");
        assert_eq!(r.set_ids.len(), r.set_ids.iter().collect::<HashSet<_>>().len(), "{n}: {spec}: no id twice");
        if r.satisfied && spec.contains("nosmt") && t.groups == 1 {
            assert_eq!(cores_of(t, r.mask).len() as u32, r.mask.count_ones(), "{n}: {spec}: one thread per core");
        }
        let bg = Masks::bg_mask(t, r.mask);
        assert_ne!(0, bg, "{n}: {spec}: the background always has a processor");
        assert_eq!(0, bg & !t.full_mask(), "{n}: {spec}: background on real processors");
        if cores_of(t, r.mask).len() < cores_of(t, full).len() {
            assert_eq!(0, bg & r.mask, "{n}: {spec}: with a free core the background stays off the game");
        }
    }
    let ok = |s: &str| Masks::resolve(t, s).satisfied;
    assert_eq!(sp.can_split(), ok("game"), "{n}: the game preset exists only with a split");
    assert_eq!(t.hybrid(), ok("pcores"), "{n}: P-cores preset only on hybrid");
    assert_eq!(t.hybrid(), ok("ecores"), "{n}: E-cores preset only on hybrid");
    assert_eq!(t.big_cache_llc.is_some(), ok("vcache"), "{n}: V-Cache preset only with one big die");
    if ok("game") {
        assert_eq!(sp.game, Masks::resolve(t, "game").mask, "{n}: game = the game half");
        assert_eq!(sp.non_game, Masks::resolve(t, "nongame").mask, "{n}: nongame = the other half");
    }
    // a mask round trip: the text of every mask reads back as the same mask
    for m in [full, full & 0x5555_5555_5555_5555, sp.game, sp.non_game].into_iter().filter(|m| *m != 0) {
        assert_eq!(m, Masks::resolve(t, &format!("0x{m:x}")).mask, "{n}: hex round trip");
        let mut back = 0u64;
        for part in Masks::ranges(m).split(',') {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            for i in a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap() {
                back |= 1 << i;
            }
        }
        assert_eq!(m, back, "{n}: the text of processors");
    }
    // ideal processors
    for skip0 in [false, true] {
        for allow in [0, full, sp.game, sp.non_game] {
            let l = Masks::ideal_candidates(t, skip0, allow);
            assert!(!l.is_empty(), "{n}: always a candidate");
            let distinct: HashSet<(u16, u8)> = l.iter().map(|s| (s.group, s.lp)).collect();
            assert_eq!(l.len(), distinct.len(), "{n}: no candidate twice");
            if t.hybrid() && allow != sp.non_game {
                let top = t.sets.iter().map(|s| s.eff).max().unwrap();
                assert!(l.iter().all(|s| s.eff == top) || cores_of(t, sp.game).len() <= 1, "{n}: only P-cores");
            }
            if sp.family == "x3d" && allow != sp.non_game && l.len() > 8 && !skip0 {
                assert_eq!(Some(l[0].llc), t.big_cache_llc, "{n}: the V-Cache die goes first");
            }
        }
    }
    // the interrupt layout
    for game in [0, sp.game] {
        let dev = [("gpu", IrqRole::Gpu), ("mouse", IrqRole::Mouse), ("net", IrqRole::Net), ("kbd", IrqRole::Keyboard)];
        let plan = IrqLayout::plan(Some(t), dev.iter().map(|(k, r)| IrqSlot::new(k, k, *r)).collect(), game);
        assert_eq!(4, plan.len(), "{n}: every device comes back");
        let gm = IrqLayout::game_cores(t, game);
        let mut used: HashSet<(u16, u8)> = HashSet::new();
        for s in &plan {
            assert!(!s.why.is_empty(), "{n}: every device has a reason");
            assert!(!s.blocked, "{n}: {}: a planned core never has to be taken back by the final check", s.key);
            if s.mask == 0 {
                continue;
            }
            assert_eq!(1, s.mask.count_ones(), "{n}: {}: one processor", s.key);
            assert_eq!(0, s.mask & !full, "{n}: {}: a processor that exists", s.key);
            assert_eq!(0, s.mask & 1, "{n}: {}: never processor 0", s.key);
            assert_eq!(0, s.mask & gm, "{n}: {}: never a game core", s.key);
            let core = *cores_of(t, s.mask).iter().next().unwrap();
            assert!(used.insert(core), "{n}: {}: a core of its own", s.key);
            if sp.family == "x3d" {
                assert_eq!(0, s.mask & sp.game, "{n}: {}: not on the V-Cache die", s.key);
            }
            if sp.family == "hybrid" && matches!(s.role, IrqRole::Gpu | IrqRole::Net) {
                assert_eq!(0, s.mask & sp.game, "{n}: {}: on an E-core", s.key);
            }
        }
        assert_eq!(0, plan[3].mask, "{n}: the keyboard is left alone");
        if cores_of(t, full).len() <= 4 {
            assert!(plan.iter().all(|s| s.mask == 0), "{n}: a small processor gives every core to the game");
        }
    }
    // the game mask next to pinned interrupts: never empty, never less than half
    for irq in [0u64, 1, 2, 0b1100, full & 0xF0, full] {
        for mode in [GameMask::OFF, GameMask::THREAD_MODE, GameMask::CORE_MODE] {
            for base in [full, sp.game].into_iter().filter(|m| *m != 0) {
                let (mut d, mut ig) = (0, false);
                let m = GameMask::adjust(t, base, 0, 0, irq & full, mode, &mut d, &mut ig);
                assert_ne!(0, m, "{n}: the game always has a processor");
                assert_eq!(0, m & !base, "{n}: nothing outside the base mask");
                assert!(m.count_ones() * 2 >= base.count_ones(), "{n}: {mode}: at most half is cut");
            }
        }
    }
}

#[test]
fn every_tool_decision_is_right_on_every_virtual_processor() {
    let _g = static_hooks();
    let list = catalogue();
    assert!(list.len() >= 50, "{} processors", list.len());
    for v in &list {
        let t = topo(v);
        let threads: u32 = v.runs.iter().map(|r| r.n * r.threads).sum();
        let cores: u32 = v.runs.iter().map(|r| r.n).sum();
        assert_eq!((threads as i32, cores as i32), (t.logical_count, t.physical_count), "{}: parsed as described", v.name);
        assert_eq!(v.runs.iter().any(|r| r.threads > 1), t.smt, "{}: SMT", v.name);
        check_logic(&tag(v, &t), &t, v.want);
    }
}

/// Random processors (seeded): any mix of cores, classes, SMT and L3 domains must keep the same rules.
#[test]
fn random_virtual_processors_keep_every_rule() {
    let _g = static_hooks();
    let mut r = crate::base::testrand::Rand::new(20261203);
    for i in 0..400 {
        let mut runs: Vec<Cl> = Vec::new();
        let mut lps = 0;
        for k in 0..r.range(1, 5) {
            let (n, th) = (r.range(1, 9) as u32, r.range(1, 3) as u32);
            if lps + n * th > 64 {
                break;
            }
            lps += n * th;
            let l3 = if k == 0 || r.next(2) == 0 { [8u64, 16, 32, 64, 96][r.next(5) as usize] * MB } else { 0 };
            runs.push(Cl { n, threads: th, eff: r.next(3) as u8, l3 });
        }
        let v = Cpu { name: "random", runs, want: "", reported: 0, no_cache: r.next(12) == 0 };
        let t = topo(&v);
        check_logic(&format!("random #{i} {:?}", v.runs.iter().map(|x| (x.n, x.threads, x.eff, x.l3 / MB)).collect::<Vec<_>>()), &t, "");
    }
}

/// The core reserve: offered only for a checked split, never processor 0, written and put back exactly.
#[test]
fn core_reserve_on_every_virtual_processor() {
    let _g = static_hooks();
    let dir = std::env::temp_dir().join(format!("dos-vcpu-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("reserve.json");
    let f2 = file.clone();
    crate::topo::reservation::BACKUP_PATH_HOOK.set(Some(Arc::new(move || f2.clone())));
    for v in catalogue() {
        let t = topo(&v);
        let n = tag(&v, &t);
        let _ = std::fs::remove_file(&file);
        let fake = Arc::new(FakeReserved::default());
        Reservation::set_reg(Some(fake.clone()));
        let sp = t.split();
        let allowed = sp.can_split() && sp.is_split_family() && sp.non_game & 1 == 0;
        assert_eq!(allowed, Reservation::refusals(Some(&t), sp.non_game).is_empty(), "{n}: offered only when safe");
        for bad in [0, sp.game, group0(&t), 1, sp.non_game & sp.non_game.wrapping_sub(1)] {
            if bad != sp.non_game {
                assert!(!Reservation::refusals(Some(&t), bad).is_empty(), "{n}: {bad:#x} must be refused");
            }
        }
        let err = Reservation::apply_non_game(Some(&t));
        assert_eq!(allowed, err.is_none(), "{n}: {err:?}");
        if allowed {
            assert_eq!(sp.non_game, Reservation::reserved(), "{n}: the whole other half");
            assert_eq!(None, Reservation::revert(), "{n}: put back");
        } else {
            assert_eq!(0, fake.writes.load(Ordering::SeqCst), "{n}: a refusal writes nothing");
        }
        assert_eq!(None, fake.value.lock().unwrap().clone(), "{n}: the registry is as it was");
    }
    crate::topo::reservation::BACKUP_PATH_HOOK.set(None);
    Reservation::set_reg(None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn ids(t: &Topo, m: u64) -> Vec<u32> {
    let mut v: Vec<u32> = t.sets.iter().filter(|s: &&CpuSet| s.group == 0 && s.lp < 64 && m >> s.lp & 1 != 0).map(|s| s.id).collect();
    v.sort();
    v
}

/// A whole game session on every processor: Game mask (CPU Sets), Process affinity, thread rules, Programs, and back.
#[test]
fn a_game_session_on_every_virtual_processor_writes_the_right_cores_and_puts_everything_back() {
    for v in catalogue() {
        let x = top5_fx();
        let t = Arc::new(topo(&v));
        let n = tag(&v, &t);
        let t2 = t.clone();
        LIVE_HOOK.set(Some(Arc::new(move || t2.clone())));
        let full = group0(&t);
        {
            let mut s = x.f.lock();
            s.procs.get_mut(&500).unwrap().aff = full;
            s.procs.insert(600, P { name: "discord.exe".into(), created: 5, aff: full, ..Default::default() });
        }
        let state = || {
            let s = x.f.lock();
            let p = |id: u32| {
                let p = &s.procs[&id];
                (p.cls, p.aff, p.sets.clone(), p.io, p.mem, p.eco_ctl, p.eco_state, p.boost_disabled)
            };
            let th: Vec<_> = s.threads.iter().filter(|(_, t)| t.pid == 500).map(|(id, t)| (*id, t.prio, t.boost_disabled, t.sets.clone())).collect();
            (p(500), p(600), th)
        };
        let before = state();
        x.c.set_rules_mode(true);
        x.game_to_active();
        x.seconds(4);
        assert!(x.f.lock().procs[&500].sets.is_empty(), "{n}: the core tools are off by default");
        assert_eq!(full, x.f.lock().procs[&500].aff, "{n}: affinity untouched by default");
        // thread rules do not depend on the processor
        let prio = |part: &str| x.f.lock().threads.values().find(|t| t.pid == 500 && t.desc.contains(part)).unwrap().prio;
        assert_eq!((2, 1, 1), (prio("MainThrd"), prio("RenderThread"), prio("GlobPool")), "{n}: priorities by name");
        let sp = t.split();
        let mut masks = vec![full, 1, full & 0x5555_5555_5555_5555, Masks::resolve(&t, "all+nocore0").mask & full];
        if sp.can_split() {
            masks.extend([sp.game, sp.non_game]);
        }
        for m in masks.into_iter().filter(|m| *m != 0) {
            // CPU Sets only
            x.c.set_game_cores(m, 0);
            x.seconds(4);
            let (sets, aff) = { let s = x.f.lock(); (s.procs[&500].sets.clone(), s.procs[&500].aff) };
            let mut got = sets.clone();
            got.sort();
            if m == full && t.groups == 1 {
                assert!(got.is_empty() || got == ids(&t, m), "{n}: all processors: {got:?}");
            } else if t.groups == 1 {
                assert_eq!(ids(&t, m), got, "{n}: game mask {m:#x} = exactly these CPU Sets");
            }
            assert_eq!(full, aff, "{n}: the game mask leaves the affinity alone");
            // hard affinity only
            x.c.set_game_cores(0, m);
            x.seconds(4);
            let (sets, aff) = { let s = x.f.lock(); (s.procs[&500].sets.clone(), s.procs[&500].aff) };
            if t.groups == 1 {
                assert!(sets.is_empty() || sets.len() == t.sets.len(), "{n}: the game mask is off again");
                assert_eq!(m, aff, "{n}: process affinity {m:#x}");
            }
            // both, then neither
            x.c.set_game_cores(m, m);
            x.seconds(4);
            x.c.set_game_cores(0, 0);
            x.seconds(4);
            let s = x.f.lock();
            assert_eq!(full, s.procs[&500].aff & full, "{n}: affinity off: every processor again");
        }
        // Programs: a program of the list gets its cores only while the game runs
        let pr = Programs::new(x.e.clone());
        let pm = if sp.can_split() { sp.non_game } else { Masks::bg_mask(&t, 1) & full };
        if pm != 0 && t.groups == 1 {
            pr.set_rules(vec![("discord.exe".into(), pm), ("cs2.exe".into(), 1)]);
            pr.drive(500, 1);
            assert_eq!(pm, x.f.lock().procs[&600].aff, "{n}: the program is on its cores");
            pr.drive(0, 1);
            assert_eq!(full, x.f.lock().procs[&600].aff, "{n}: the program got its cores back");
        }
        x.c.click(); // everything off
        assert_eq!(before, state(), "{n}: everything is exactly as before");
    }
}

/// The dynamic Top-5 (still in the program, off by default): ideal processors stay inside the game's mask.
#[test]
fn top5_on_every_virtual_processor_stays_on_the_games_processors() {
    for v in catalogue() {
        let x = top5_fx();
        let t = Arc::new(topo(&v));
        let n = tag(&v, &t);
        let t2 = t.clone();
        LIVE_HOOK.set(Some(Arc::new(move || t2.clone())));
        let before: Vec<(u32, i32)> = x.f.lock().threads.iter().map(|(i, t)| (*i, t.prio)).collect();
        x.c.set_top5(true);
        x.game_to_active();
        x.seconds(8);
        // the processors the game was given (its CPU Sets), or every processor
        let given = { let s = x.f.lock(); s.procs[&500].sets.clone() };
        let mask = t.sets.iter().filter(|s| given.contains(&s.id) && s.group == 0 && s.lp < 64).fold(0u64, |m, s| m | 1 << s.lp);
        let cand: HashSet<u32> = Top5::slot_candidates(&t, mask).iter().map(|c| c.lp as u32).collect();
        for s in x.f.lock().threads.values().filter(|t| t.ideal_sets > 0 && t.ideal != 999) {
            assert!(cand.contains(&s.ideal), "{n}: ideal processor {} is not one of the game's", s.ideal);
        }
        x.c.click();
        let after: Vec<(u32, i32)> = x.f.lock().threads.iter().map(|(i, t)| (*i, t.prio)).collect();
        assert_eq!(before, after, "{n}: priorities are back");
    }
}

/// The pages that show processors answer on every processor, and refuse an empty or foreign mask.
#[test]
fn the_pages_answer_on_every_virtual_processor() {
    use crate::ffi::pages;
    for v in catalogue() {
        let x = top5_fx();
        let t = Arc::new(topo(&v));
        let n = tag(&v, &t);
        let t2 = t.clone();
        LIVE_HOOK.set(Some(Arc::new(move || t2.clone())));
        let full = t.full_mask();
        for page in ["topo", "cores", "reserve", "program_rules", "reservation", "masks_stored"] {
            let j = pages::get(page, &json!({}));
            assert!(j.is_object() || j.is_array(), "{n}: {page}: {j}");
        }
        let hexv = |j: &serde_json::Value, k: &str| u64::from_str_radix(j[k].as_str().unwrap_or("").trim_start_matches("0x"), 16).unwrap_or(0);
        for (tool, on, mk) in [("sets", "sets_on", "sets_mask"), ("aff", "aff_on", "aff_mask")] {
            let r = pages::do_("cores_set", &json!({"tool": tool, "on": true, "mask": "0x0"}));
            assert_eq!(json!(false), r["ok"], "{n}: {tool}: an empty mask is refused");
            let r = pages::do_("cores_set", &json!({"tool": tool, "on": true, "mask": "0x1"}));
            assert_eq!(json!(true), r["ok"], "{n}: {tool}: {r}");
            let j = pages::get("cores", &json!({}));
            assert_eq!((json!(true), 1), (j[on].clone(), hexv(&j, mk)), "{n}: {tool}: stored");
            let r = pages::do_("cores_set", &json!({"tool": tool, "on": true, "mask": "0xFFFFFFFFFFFFFFFF"}));
            assert_eq!(json!(true), r["ok"], "{n}: {tool}");
            assert_eq!(full, hexv(&pages::get("cores", &json!({})), mk), "{n}: {tool}: processors that do not exist are dropped");
            pages::do_("cores_set", &json!({"tool": tool, "on": false, "mask": "0x1"}));
        }
        let r = pages::do_("program_rule_set", &json!({"exe": "discord.exe", "mask": "0x1"}));
        assert_eq!(json!(true), r["ok"], "{n}: {r}");
        for bad in [json!({"exe": "csrss.exe", "mask": "0x1"}), json!({"exe": "discord.exe", "mask": "0x0"}), json!({"exe": "a\\b.exe", "mask": "0x1"})] {
            assert_eq!(json!(false), pages::do_("program_rule_set", &bad)["ok"], "{n}: {bad} is refused");
        }
        pages::do_("program_rule_remove", &json!({"exe": "discord.exe"}));
        assert_eq!(0, pages::get("program_rules", &json!({}))["items"].as_array().unwrap().len(), "{n}: removed");
        drop(x);
    }
}

/// System threads on every processor, with the whole profile and with dwm.exe and csrss.exe taken out of it: the two are
/// then never written, the rest of the profile still works, and everything goes back. (Whether the game runs smoother
/// without the two cannot be seen here: that is a measurement on a real PC.)
#[test]
fn system_threads_with_and_without_dwm_and_csrss_on_every_virtual_processor() {
    use crate::base::ci::{CiMap, CiMapExt};
    use crate::engine::strict_sys::{tests as st, StrictSys};
    use crate::engine::thread_ini::ThreadIni;
    let _e = env();
    let all = ThreadIni::load_strict();
    let mut without = CiMap::new();
    for p in all.presets.values().filter(|p| !ci::eq(&p.exe, "dwm.exe") && !ci::eq(&p.exe, "csrss.exe")) {
        without.ci_insert(&p.exe, p.clone());
    }
    for v in catalogue() {
        let t = Arc::new(topo(&v));
        let n = tag(&v, &t);
        let t2 = t.clone();
        LIVE_HOOK.set(Some(Arc::new(move || t2.clone())));
        for (presets, dwm) in [(&all.presets, true), (&without, false)] {
            let f = st::world();
            let e = st::engine(&f);
            let before = st::picture(&f);
            let cores = |pid: u32| { let s = f.lock(); (s.procs[&pid].aff, s.procs[&pid].sets.clone()) };
            let c0: Vec<_> = [500, 600, 800, 810].map(cores).into();
            let s = StrictSys::with(e.clone(), presets);
            assert!(!s.exes().iter().any(|x| ci::eq(x, "csrss.exe")), "{n}: csrss.exe is never in the profile");
            assert_eq!(dwm, s.exes().iter().any(|x| ci::eq(x, "dwm.exe")), "{n}: dwm.exe");
            for k in 0..8 {
                s.drive(true, 500, 1, st::t0().add_seconds(2.0 * k as f64));
            }
            {
                let w = f.lock();
                assert_eq!(if dwm { (-15, -1) } else { (2, 1) }, (w.threads[&811].prio, w.threads[&812].prio), "{n}: dwm.exe in the profile: {dwm}");
                assert_eq!((-1, -15), (w.threads[&801].prio, w.threads[&802].prio), "{n}: explorer.exe is lowered either way");
                assert_eq!(0, w.threads[&701].prio, "{n}: csrss.exe is never touched");
                assert!(!w.opened_pids.contains(&700), "{n}: csrss.exe is not even opened");
                assert!(w.threads.values().filter(|t| t.pid == 500).all(|t| t.prio == 0), "{n}: the game is not touched");
            }
            assert_eq!(c0, Vec::from([500, 600, 800, 810].map(cores)), "{n}: this tool never moves anything to other cores");
            s.drive(true, 0, 1, st::t0().add_seconds(60.0));
            assert_eq!(before, st::picture(&f), "{n}: everything went back");
        }
    }
}

/// The table of what the Toolbox decides on every processor: cargo test --lib virtual_cpus_table -- --ignored --nocapture
#[test]
#[ignore]
fn virtual_cpus_table() {
    let _g = static_hooks();
    for (i, v) in catalogue().iter().enumerate() {
        let t = topo(v);
        let sp = t.split();
        let dev = [("g", IrqRole::Gpu), ("m", IrqRole::Mouse), ("n", IrqRole::Net)];
        let plan = IrqLayout::plan(Some(&t), dev.iter().map(|(k, r)| IrqSlot::new(k, k, *r)).collect(), 0);
        let irq: Vec<String> = plan.iter().map(|s| if s.mask == 0 { "-".into() } else { s.mask.trailing_zeros().to_string() }).collect();
        let split = sp.can_split();
        let reserve = Reservation::refusals(Some(&t), sp.non_game).is_empty();
        println!(
            "ROW|{}|{}|{}/{}|{}|{}|{}|{}|{}|{}",
            i + 1,
            v.name,
            t.physical_count,
            t.logical_count,
            if t.smt { "on" } else { "off" },
            if split { sp.family.clone() } else { sp.code.clone() },
            if split { Masks::ranges(sp.game) } else { String::new() },
            if split { Masks::ranges(sp.non_game) } else { String::new() },
            irq.join(" "),
            if reserve { "yes" } else { "no" }
        );
    }
}
