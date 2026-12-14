//! The NVIDIA voltage/frequency curve, point by point (2.1.1-test3), for the undervolt mode's flat curve.
//!
//! NvAPI's clock-client "VF points" functions are not in the public SDK; Afterburner-style tools reach them through
//! `nvapi_QueryInterface`. The ids and layouts below are facts taken from public work on them (the MIT-licensed
//! simple-nvidia-undervolt, confirmed by its author on Turing and Blackwell, and the LACT issue #936 notes for an
//! RTX 5090); the code is our own. All three blocks start with a version word (size | version << 16) and a 32-byte
//! request mask (one bit per point slot) that has to be the card's own mask, read from GetInfo:
//!
//! - GetInfo   0x507B4B59, version 1, 6188 bytes: the card's point mask at bytes 4..36.
//! - GetStatus 0x21537AD4, version 1, 7208 bytes: the effective curve, records of 28 bytes from 0x40:
//!   +0x04 domain (0 = core; memory points follow the core ones), +0x08 frequency (kHz; half-kHz on Pascal),
//!   +0x0C voltage (µV). Core voltages ascend; the frequencies of the lowest points read pinned at idle.
//! - GetControl 0x23F1B133 / SetControl 0x0733E009, version 1, 9248 bytes: per-point frequency deltas, records of
//!   36 bytes from 0x64, the signed delta (kHz) at +0x18. Control record j moves status point j+1, so point 0 has
//!   no delta. Writes are read-modify-write of the whole block (reserved words go back as read).
//!
//! What is refused (the window then falls back to the core offset + clock lock and says so): a Pascal or older card
//! (other units; GetArchInfo 0xD8265D24 v2), a call the driver rejects, a mask with fewer than 16 points, a status
//! block that does not decode to 16..127 ascending core points with a real boost clock, a control block too small
//! for the points, or a write whose read-back differs.

use super::{rd, wr};
use crate::base::l::L;
use crate::lf;

pub const ID_INFO: u32 = 0x507B_4B59;
pub const ID_STATUS: u32 = 0x2153_7AD4;
pub const ID_GET_CONTROL: u32 = 0x23F1_B133;
pub const ID_SET_CONTROL: u32 = 0x0733_E009;
pub const ID_ARCH: u32 = 0xD826_5D24;
pub const INFO_SIZE: usize = 6188;
pub const STATUS_SIZE: usize = 7208;
pub const CONTROL_SIZE: usize = 9248;
pub const ARCH_SIZE: usize = 16;
pub const MASK_AT: usize = 4;
pub const MASK_BYTES: usize = 32;
pub const STATUS_BASE: usize = 0x40;
pub const STATUS_STRIDE: usize = 28;
pub const STATUS_DOMAIN: usize = 0x04;
pub const STATUS_FREQ: usize = 0x08;
pub const STATUS_VOLT: usize = 0x0C;
pub const CTRL_BASE: usize = 0x64;
pub const CTRL_STRIDE: usize = 36;
pub const CTRL_DELTA: usize = 0x18;
/// NV_GPU_ARCHITECTURE ids: Pascal counts the curve in half-kHz; Turing (0x160) and later in kHz.
pub const ARCH_TURING: u32 = 0x160;
pub const MIN_POINTS: usize = 16;
pub const MAX_POINTS: usize = 127;
pub const MIN_UV: i32 = 300_000;
pub const MAX_UV: i32 = 1_300_000;
/// A real curve climbs to at least this boost clock (a collapsed read does not).
pub const MIN_BOOST_KHZ: i32 = 1_200_000;
pub const MAX_KHZ: i32 = 4_000_000;
/// The per-point delta range the driver reports for the core (ClkDomainsGetInfo: ±1000 MHz on Blackwell).
pub const DELTA_LIMIT_KHZ: i32 = 1_000_000;

/// One point of the effective curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfPoint {
    pub uv: i32,
    pub khz: i32,
}

/// The curve as read: the effective points and the delta of each point (index-aligned, point 0 always 0).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VfCurve {
    pub points: Vec<VfPoint>,
    pub deltas: Vec<i32>,
}

pub fn version(size: usize) -> i32 {
    size as i32 | (1 << 16)
}

/// The card's point mask from a GetInfo block; Err when it names fewer than `MIN_POINTS` points.
pub fn mask_of(info: &[u8]) -> Result<[u8; MASK_BYTES], String> {
    if info.len() < MASK_AT + MASK_BYTES {
        return Err(L::t("the curve's point mask could not be read").to_string());
    }
    let mut m = [0u8; MASK_BYTES];
    m.copy_from_slice(&info[MASK_AT..MASK_AT + MASK_BYTES]);
    let n: u32 = m.iter().map(|b| b.count_ones()).sum();
    if (n as usize) < MIN_POINTS {
        return Err(lf!("the driver reports {0} curve points, fewer than expected", n as i32));
    }
    Ok(m)
}

/// A request block: zeros, the version word and the mask.
pub fn request(size: usize, mask: &[u8; MASK_BYTES]) -> Vec<u8> {
    let mut b = vec![0u8; size];
    let _ = wr(&mut b, 0, version(size));
    b[MASK_AT..MASK_AT + MASK_BYTES].copy_from_slice(mask);
    b
}

/// The core points of a status block, checked: ascending voltages in 300..1300 mV, 16..127 points, frequencies that
/// climb to a real boost clock.
pub fn decode_status(b: &[u8]) -> Result<Vec<VfPoint>, String> {
    let mut pts: Vec<VfPoint> = Vec::new();
    let mut at = STATUS_BASE;
    while at + STATUS_STRIDE <= b.len() {
        let i = |o: usize| rd(b, (at + o) as i32).unwrap_or(-1);
        if i(STATUS_DOMAIN) != 0 {
            break; // the memory points follow the core ones
        }
        let (khz, uv) = (i(STATUS_FREQ), i(STATUS_VOLT));
        if !(MIN_UV..=MAX_UV).contains(&uv) || pts.last().is_some_and(|p| uv <= p.uv) {
            break;
        }
        pts.push(VfPoint { uv, khz: khz.max(0) });
        at += STATUS_STRIDE;
    }
    if pts.len() < MIN_POINTS || pts.len() > MAX_POINTS {
        return Err(lf!("the curve has {0} points, not what this version expects (16 to 127)", pts.len() as i32));
    }
    let top = pts.iter().map(|p| p.khz).max().unwrap_or(0);
    if top < MIN_BOOST_KHZ || top > MAX_KHZ || pts.iter().any(|p| p.khz > MAX_KHZ) {
        return Err(lf!("the curve's clocks do not look real (top {0} MHz)", top / 1000));
    }
    Ok(pts)
}

fn delta_pos(point: usize) -> usize {
    CTRL_BASE + (point - 1) * CTRL_STRIDE + CTRL_DELTA
}

/// Whether a control block can hold the deltas of n points.
pub fn control_fits(len: usize, n: usize) -> bool {
    n >= 1 && (n == 1 || delta_pos(n - 1) + 4 <= len)
}

/// The deltas (kHz) of n points from a control block (point 0: 0).
pub fn read_deltas(c: &[u8], n: usize) -> Vec<i32> {
    (0..n).map(|i| if i == 0 || !control_fits(c.len(), i + 1) { 0 } else { rd(c, delta_pos(i) as i32).unwrap_or(0) }).collect()
}

/// Writes the deltas into a control block read before (point 0 has no entry and is skipped).
pub fn write_deltas(c: &mut [u8], deltas: &[i32]) -> Result<(), String> {
    if !control_fits(c.len(), deltas.len()) {
        return Err(L::t("the curve's control block is too small for its points").to_string());
    }
    for (i, d) in deltas.iter().enumerate().skip(1) {
        wr(c, delta_pos(i) as i32, *d)?;
    }
    Ok(())
}

/// The stock clock of each point (kHz): the effective clock minus its delta and the global core offset.
pub fn stock(c: &VfCurve, global_khz: i32) -> Vec<i32> {
    c.points.iter().enumerate().map(|(i, p)| p.khz - c.deltas.get(i).copied().unwrap_or(0) - global_khz).collect()
}

/// The undervolt deltas (kHz): every point gets the offset while its stock clock + offset stays at or under the
/// limit; a point above gets the delta that puts it exactly at the limit (the flat part). Point 0 stays 0. The global
/// core offset is 0 while the curve is used.
pub fn plan(stock_khz: &[i32], offset_khz: i32, limit_khz: i32) -> Vec<i32> {
    stock_khz
        .iter()
        .enumerate()
        .map(|(i, &s)| if i == 0 { 0 } else { offset_khz.min(limit_khz - s).clamp(-DELTA_LIMIT_KHZ, DELTA_LIMIT_KHZ) })
        .collect()
}

/// Whether a read-back matches what was written (the driver may round a point to its own step: 15 MHz tolerated).
pub fn same(written: &[i32], read: &[i32]) -> bool {
    written.len() == read.len() && written.iter().zip(read).skip(1).all(|(a, b)| (a - b).abs() <= 15_000)
}

/// The text of the read-only dump (and of the plan shown before the first write on a card): voltage, stock clock,
/// the clock now and, when given, the planned clock, one point per line.
pub fn dump(c: &VfCurve, global_khz: i32, planned: Option<&[i32]>) -> String {
    let st = stock(c, global_khz);
    let mut o = String::new();
    o.push_str(&match planned {
        Some(_) => L::t("point  mV     stock MHz  now MHz  planned MHz").to_string(),
        None => L::t("point  mV     stock MHz  now MHz  delta MHz").to_string(),
    });
    o.push('\n');
    for (i, p) in c.points.iter().enumerate() {
        let last = match planned {
            Some(pl) => format!("{:>11}", (st[i] + pl.get(i).copied().unwrap_or(0)) / 1000),
            None => format!("{:>+9}", c.deltas.get(i).copied().unwrap_or(0) / 1000),
        };
        o.push_str(&format!("{:>5}  {:>5}  {:>9}  {:>7}  {}\n", i, p.uv / 1000, st[i] / 1000, p.khz / 1000, last));
    }
    o
}

/// The plan shortened for a question box: every 4th point, the first point that reaches the limit (the knee) and
/// the last point.
pub fn plan_summary(c: &VfCurve, global_khz: i32, planned: &[i32], limit_khz: i32) -> String {
    let st = stock(c, global_khz);
    let after: Vec<i32> = st.iter().enumerate().map(|(i, s)| s + planned.get(i).copied().unwrap_or(0)).collect();
    let knee = after.iter().position(|&a| a >= limit_khz);
    let mut o = String::new();
    for (i, p) in c.points.iter().enumerate() {
        let after = after[i];
        if i % 4 != 0 && Some(i) != knee && i + 1 != c.points.len() {
            continue;
        }
        o.push_str(&lf!("{0} mV: {1} -> {2} MHz", p.uv / 1000, st[i] / 1000, after / 1000));
        o.push('\n');
    }
    o
}

// ---- the driver ---------------------------------------------------------------------------------------------------

/// 2.1.1-test4: every block is allocated twice its claimed size (zeros), so a driver that writes a bigger block than
/// the version word claims (a newer generation) writes into our padding, never past the allocation.
pub fn alloc(size: usize) -> Vec<u8> {
    vec![0u8; size * 2]
}

/// A request block (claimed size in the version word, the mask) in a doubled allocation.
fn request_big(size: usize, mask: &[u8; MASK_BYTES]) -> Vec<u8> {
    let mut b = alloc(size);
    let _ = wr(&mut b, 0, version(size));
    b[MASK_AT..MASK_AT + MASK_BYTES].copy_from_slice(mask);
    b
}

/// 2.1.1-test4: a breadcrumb in the Toolbox log, written to the file at once, before each driver call of the curve
/// (a crash inside the driver then shows the last step).
pub fn crumb(what: &str) {
    crate::base::app_log::AppLog::add(format!("uv: {}", what));
    crate::base::app_log::AppLog::flush();
}

type Caller<'a> = &'a mut dyn FnMut(u32, &mut [u8]) -> Result<i32, String>;

/// One driver call of a write, with a breadcrumb in the log before it.
fn call(c: Caller, id: u32, b: &mut [u8], what: &str) -> Result<(), String> {
    crumb(what);
    ask(c, id, b, what)
}

/// One driver call that only reads (the window reads the curve every time it opens: no log line for it).
fn ask(c: Caller, id: u32, b: &mut [u8], what: &str) -> Result<(), String> {
    let rc = c(id, b)?;
    if rc != 0 {
        return Err(lf!("{0}: {1}", what, super::NvOc::status_text(rc)));
    }
    Ok(())
}

/// The card's architecture is Turing or later (the units this code writes).
fn arch_ok(c: Caller) -> Result<(), String> {
    let mut b = alloc(ARCH_SIZE);
    let _ = wr(&mut b, 0, ARCH_SIZE as i32 | (2 << 16));
    ask(c, ID_ARCH, &mut b, "GetArchInfo")?;
    let a = rd(&b, 4).unwrap_or(0) as u32;
    if a < ARCH_TURING {
        return Err(lf!("architecture 0x{0} is older than Turing", format!("{:X}", a)));
    }
    Ok(())
}

/// Reads mask, curve and control block (the control block cut to its claimed size).
fn read_in(c: Caller) -> Result<([u8; MASK_BYTES], VfCurve, Vec<u8>), String> {
    arch_ok(c)?;
    let mut info = alloc(INFO_SIZE);
    let _ = wr(&mut info, 0, version(INFO_SIZE));
    ask(c, ID_INFO, &mut info, "VF points GetInfo")?;
    let mask = mask_of(&info[..INFO_SIZE])?;
    let mut status = request_big(STATUS_SIZE, &mask);
    ask(c, ID_STATUS, &mut status, "VF points GetStatus")?;
    let points = decode_status(&status[..STATUS_SIZE])?;
    let mut control = request_big(CONTROL_SIZE, &mask);
    ask(c, ID_GET_CONTROL, &mut control, "VF points GetControl")?;
    control.truncate(CONTROL_SIZE);
    if !control_fits(control.len(), points.len()) {
        return Err(L::t("the curve's control block is too small for its points").to_string());
    }
    let deltas = read_deltas(&control, points.len());
    Ok((mask, VfCurve { points, deltas }, control))
}

/// Reads the curve (checked as described in the module notes). One critical section with every other driver call.
pub fn read() -> Result<VfCurve, String> {
    super::nv_oc::with_driver(|c| read_in(c).map(|(_, v, _)| v))?
}

/// Writes the point deltas (read-modify-write of the whole control block, in one critical section) and returns the
/// deltas read back.
pub fn write(deltas: &[i32]) -> Result<Vec<i32>, String> {
    super::nv_oc::with_driver(|c| write_in(c, deltas))?
}

fn write_in(c: Caller, deltas: &[i32]) -> Result<Vec<i32>, String> {
    crumb("VF points read");
    let (mask, cur, control) = read_in(c)?;
    if deltas.len() != cur.points.len() {
        return Err(L::t("the curve changed its number of points: nothing was written").to_string());
    }
    let mut block = alloc(CONTROL_SIZE);
    block[..CONTROL_SIZE].copy_from_slice(&control);
    write_deltas(&mut block[..CONTROL_SIZE], deltas)?;
    let _ = wr(&mut block, 0, version(CONTROL_SIZE));
    block[MASK_AT..MASK_AT + MASK_BYTES].copy_from_slice(&mask);
    call(c, ID_SET_CONTROL, &mut block, &format!("VF points SetControl n={}", deltas.len()))?;
    let mut back = request_big(CONTROL_SIZE, &mask);
    call(c, ID_GET_CONTROL, &mut back, "VF points GetControl (read back)")?;
    let r = read_deltas(&back[..CONTROL_SIZE], deltas.len());
    crumb("VF points written and read back");
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A status block like a Blackwell card's: n core points from 650 mV in 6.25 mV steps, the clocks rising from
    /// 600 MHz in 15 MHz steps (plus `shift`), then one memory point.
    pub(crate) fn status_block(n: usize, shift: i32) -> Vec<u8> {
        let mut b = vec![0u8; STATUS_SIZE];
        wr(&mut b, 0, version(STATUS_SIZE)).unwrap();
        for i in 0..n {
            let at = STATUS_BASE + i * STATUS_STRIDE;
            wr(&mut b, (at + STATUS_FREQ) as i32, 600_000 + i as i32 * 30_000 + shift).unwrap();
            wr(&mut b, (at + STATUS_VOLT) as i32, 650_000 + i as i32 * 6_250).unwrap();
        }
        let at = STATUS_BASE + n * STATUS_STRIDE;
        wr(&mut b, (at + STATUS_DOMAIN) as i32, 1).unwrap();
        wr(&mut b, (at + STATUS_VOLT) as i32, 1_200_000).unwrap();
        b
    }

    #[test]
    fn the_status_block_decodes_and_is_checked() {
        let p = decode_status(&status_block(100, 0)).unwrap();
        assert_eq!(100, p.len()); // the memory point ends the core points
        assert_eq!(VfPoint { uv: 650_000, khz: 600_000 }, p[0]);
        assert_eq!(VfPoint { uv: 650_000 + 99 * 6_250, khz: 600_000 + 99 * 30_000 }, p[99]);
        // too few points (another layout reads as garbage after a few records)
        assert!(decode_status(&status_block(10, 0)).is_err());
        // a collapsed read: every clock low
        let mut b = status_block(100, 0);
        for i in 0..100 {
            wr(&mut b, (STATUS_BASE + i * STATUS_STRIDE + STATUS_FREQ) as i32, 300_000).unwrap();
        }
        assert!(decode_status(&b).is_err());
        // the wrong layout (all zeros)
        assert!(decode_status(&vec![0u8; STATUS_SIZE]).is_err());
    }

    /// 2.1.1-test7: the write path as a whole against a driver in memory: the reserved words of the control block go back
    /// as read, a driver error in the middle or another number of points writes nothing.
    #[test]
    fn the_write_is_a_read_modify_write_of_the_whole_block() {
        let _g = crate::base::hooks::static_hooks();
        let mut control = vec![0u8; CONTROL_SIZE];
        wr(&mut control, 40, 0x1234).unwrap(); // a reserved word of the driver
        let (mut sets, mut fail) = (0, 0u32);
        fn drive(control: &mut Vec<u8>, sets: &mut i32, fail: u32, deltas: &[i32]) -> Result<Vec<i32>, String> {
            let mut c = |id: u32, b: &mut [u8]| -> Result<i32, String> {
                if id == fail {
                    return Ok(-1);
                }
                match id {
                    ID_ARCH => wr(b, 4, 0x1B0).unwrap(),
                    ID_INFO => b[4..4 + 16].fill(0xFF),
                    ID_STATUS => b[..STATUS_SIZE].copy_from_slice(&status_block(100, 0)),
                    ID_GET_CONTROL => b[MASK_AT + MASK_BYTES..CONTROL_SIZE].copy_from_slice(&control[MASK_AT + MASK_BYTES..]),
                    ID_SET_CONTROL => {
                        *sets += 1;
                        control.copy_from_slice(&b[..CONTROL_SIZE]);
                    }
                    _ => panic!("{:X}", id),
                }
                Ok(0)
            };
            write_in(&mut c, deltas)
        }
        let d: Vec<i32> = (0..100).map(|i| if i == 0 { 0 } else { 350_000 - i * 1000 }).collect();
        assert_eq!(Ok(d.clone()), drive(&mut control, &mut sets, fail, &d));
        assert_eq!((1, 0x1234, version(CONTROL_SIZE)), (sets, rd(&control, 40).unwrap(), rd(&control, 0).unwrap()));
        assert!(drive(&mut control, &mut sets, fail, &d[..90]).is_err()); // the curve has 100 points
        for id in [ID_STATUS, ID_GET_CONTROL] {
            fail = id;
            assert!(drive(&mut control, &mut sets, fail, &vec![0; 100]).is_err());
        }
        assert_eq!((1, d.clone()), (sets, read_deltas(&control, 100)));
        fail = ID_SET_CONTROL;
        assert!(drive(&mut control, &mut sets, fail, &vec![0; 100]).is_err());
        assert_eq!(d, read_deltas(&control, 100));
    }

    /// 2.1.1-test4: blocks are allocated twice their claimed size; the version word still claims the real size.
    #[test]
    fn blocks_are_allocated_with_room_to_spare() {
        let m = [0xFFu8; MASK_BYTES];
        let b = request_big(CONTROL_SIZE, &m);
        assert_eq!(2 * CONTROL_SIZE, b.len());
        assert_eq!(version(CONTROL_SIZE), rd(&b, 0).unwrap());
        assert!(b[MASK_AT + MASK_BYTES..].iter().all(|&x| x == 0));
        assert_eq!(2 * ARCH_SIZE, alloc(ARCH_SIZE).len());
    }

    #[test]
    fn the_mask_needs_enough_points() {
        let mut info = vec![0u8; INFO_SIZE];
        assert!(mask_of(&info).is_err());
        for b in &mut info[4..4 + 16] {
            *b = 0xFF; // 128 points
        }
        let m = mask_of(&info).unwrap();
        assert_eq!(0xFF, m[0]);
        let r = request(CONTROL_SIZE, &m);
        assert_eq!(version(CONTROL_SIZE), rd(&r, 0).unwrap());
        assert_eq!(0x0001_2420, version(CONTROL_SIZE));
        assert_eq!(0x0001_1C28, version(STATUS_SIZE));
        assert_eq!(&r[4..36], &m[..]);
    }

    #[test]
    fn deltas_round_trip_through_the_control_block() {
        let mut c = vec![0u8; CONTROL_SIZE];
        let d: Vec<i32> = (0..127).map(|i| if i == 0 { 0 } else { i * 1000 - 50_000 }).collect();
        write_deltas(&mut c, &d).unwrap();
        assert_eq!(d, read_deltas(&c, 127));
        // control record j moves point j+1: point 1's delta sits at the first record
        assert_eq!(d[1], rd(&c, (CTRL_BASE + CTRL_DELTA) as i32).unwrap());
        assert!(control_fits(CONTROL_SIZE, 127));
        assert!(!control_fits(100, 127));
        assert!(write_deltas(&mut vec![0u8; 100], &d).is_err());
    }

    /// The owner's case: a +350 MHz offset with a 2900 MHz limit. Points whose stock clock + 350 stays at or under
    /// 2900 get +350; the points above land exactly on 2900: the curve is flat from there on.
    #[test]
    fn the_plan_flattens_the_curve_at_the_limit() {
        let st: Vec<i32> = (0..100).map(|i| 600_000 + i * 30_000).collect(); // 600 .. 3570 MHz
        let pl = plan(&st, 350_000, 2_900_000);
        assert_eq!(0, pl[0]);
        for i in 1..100 {
            let after = st[i] + pl[i];
            if st[i] + 350_000 <= 2_900_000 {
                assert_eq!(350_000, pl[i], "point {}", i);
            } else {
                assert_eq!(2_900_000, after, "point {}", i);
            }
            assert!(after <= 2_900_000);
        }
        // the knee: stock 2550 + 350 = 2900 is the last point with the full offset
        let knee = st.iter().position(|&s| s == 2_550_000).unwrap();
        assert_eq!(350_000, pl[knee]);
        assert_eq!(2_900_000 - st[knee + 1], pl[knee + 1]);
        // far above the limit the delta is cut to the driver's range
        let pl = plan(&[0, 4_000_000], 350_000, 2_000_000);
        assert_eq!(-DELTA_LIMIT_KHZ, pl[1]);
    }

    #[test]
    fn the_stock_curve_and_the_dump() {
        let c = VfCurve {
            points: vec![VfPoint { uv: 650_000, khz: 700_000 }, VfPoint { uv: 700_000, khz: 1_450_000 }, VfPoint { uv: 1_000_000, khz: 2_900_000 }],
            deltas: vec![0, 350_000, 100_000],
        };
        assert_eq!(vec![700_000, 1_100_000, 2_800_000], stock(&c, 0));
        assert_eq!(vec![600_000, 1_000_000, 2_700_000], stock(&c, 100_000));
        let d = dump(&c, 0, None);
        assert_eq!(4, d.lines().count());
        assert!(d.lines().nth(2).unwrap().contains("1100") && d.lines().nth(2).unwrap().contains("+350"), "{}", d);
        let d = dump(&c, 0, Some(&[0, 200_000, 100_000]));
        assert!(d.lines().nth(2).unwrap().trim_end().ends_with("1300"), "{}", d);
        let sm = plan_summary(&c, 0, &[0, 200_000, 100_000], 2_900_000);
        assert_eq!(2, sm.lines().count(), "{}", sm); // point 0 (every 4th) and the knee, which is the last point
        assert!(sm.contains("1000 mV: 2800 -> 2900 MHz"), "{}", sm);
        // read-back tolerance: the driver's own step
        assert!(same(&[0, 350_000], &[0, 345_000]));
        assert!(!same(&[0, 350_000], &[0, 300_000]));
        assert!(!same(&[0, 1], &[0, 1, 2]));
    }
}
