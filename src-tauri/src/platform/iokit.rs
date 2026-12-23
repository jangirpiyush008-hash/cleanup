// v4: a few read-only values from the IOKit registry: battery details and
// how many bytes the disks have transferred. No private API, no root.

#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_void, CString};

type Ref = *const c_void;
type Port = u32;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(port: Port, matching: *mut c_void, iter: *mut Port) -> i32;
    fn IOIteratorNext(iter: Port) -> Port;
    fn IOObjectRelease(o: Port) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: Port, key: Ref, alloc: Ref, options: u32) -> Ref;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(r: Ref);
    fn CFGetTypeID(r: Ref) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFNumberGetValue(n: Ref, ty: isize, out: *mut c_void) -> u8;
    fn CFBooleanGetValue(b: Ref) -> u8;
    fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    fn CFStringCreateWithCString(alloc: Ref, s: *const c_char, enc: u32) -> Ref;
}
const UTF8: u32 = 0x0800_0100;
const SINT64: isize = 4;

/// An owned CF object.
struct Cf(Ref);
impl Drop for Cf {
    fn drop(&mut self) {
        // v4.1.1: nil-check before release. Observed on macOS 27 beta:
        // IOKit property / iterator calls could leave a wrapper pointing at
        // NULL, and `CFRelease(NULL)` is a hard crash (`*** CFRelease()
        // called with NULL ***`). Belt-and-braces: every constructor already
        // checks, this is the last line of defence on the drop path.
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}
struct Service(Port);
impl Drop for Service {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                IOObjectRelease(self.0);
            }
        }
    }
}

fn cfstr(s: &str) -> Option<Cf> {
    let c = CString::new(s).ok()?;
    let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
    (!r.is_null()).then_some(Cf(r))
}

fn services(class: &str) -> Vec<Service> {
    let Ok(c) = CString::new(class) else { return vec![] };
    let mut iter: Port = 0;
    unsafe {
        let m = IOServiceMatching(c.as_ptr());
        // Consumes the matching dictionary. Port 0 is the default port.
        if m.is_null() || IOServiceGetMatchingServices(0, m, &mut iter) != 0 {
            return vec![];
        }
        let iter = Service(iter);
        let mut out = Vec::new();
        loop {
            let s = IOIteratorNext(iter.0);
            if s == 0 {
                return out;
            }
            out.push(Service(s));
        }
    }
}

fn number(r: Ref) -> Option<i64> {
    unsafe {
        if r.is_null() {
            return None;
        }
        if CFGetTypeID(r) == CFBooleanGetTypeID() {
            return Some(CFBooleanGetValue(r) as i64);
        }
        if CFGetTypeID(r) != CFNumberGetTypeID() {
            return None;
        }
        let mut v = 0i64;
        (CFNumberGetValue(r, SINT64, &mut v as *mut i64 as *mut c_void) != 0).then_some(v)
    }
}

fn property(s: &Service, key: &str) -> Option<Cf> {
    let k = cfstr(key)?;
    let r = unsafe { IORegistryEntryCreateCFProperty(s.0, k.0, std::ptr::null(), 0) };
    (!r.is_null()).then_some(Cf(r))
}

fn num(s: &Service, key: &str) -> Option<i64> {
    property(s, key).and_then(|p| number(p.0))
}

pub fn battery() -> Option<super::super::performance::Battery> {
    let all = services("AppleSmartBattery");
    let s = all.first()?;
    if num(s, "BatteryInstalled") == Some(0) {
        return None;
    }
    let (cur, max) = (num(s, "CurrentCapacity")?, num(s, "MaxCapacity")?);
    // MaxCapacity is a percentage on Apple silicon and mAh on Intel.
    let raw_max = num(s, "AppleRawMaxCapacity").or_else(|| num(s, "NominalChargeCapacity")).or((max > 100).then_some(max));
    Some(super::super::performance::Battery {
        percent: (max > 0).then(|| (cur as f64 / max as f64 * 100.0).clamp(0.0, 100.0)),
        charging: num(s, "IsCharging").map(|v| v != 0),
        on_ac: num(s, "ExternalConnected").map(|v| v != 0),
        cycles: num(s, "CycleCount"),
        health_percent: raw_max.zip(num(s, "DesignCapacity").filter(|d| *d > 0)).map(|(m, d)| m as f64 / d as f64 * 100.0),
        temperature_c: num(s, "Temperature").filter(|t| *t > 0).map(|t| t as f64 / 100.0),
    })
}

/// Total bytes (read, written) by every block device since start-up.
pub fn disk_bytes() -> Option<(u64, u64)> {
    let (kr, kw) = (cfstr("Bytes (Read)")?, cfstr("Bytes (Write)")?);
    let (mut r, mut w, mut any) = (0u64, 0u64, false);
    for s in services("IOBlockStorageDriver") {
        let Some(d) = property(&s, "Statistics") else { continue };
        unsafe {
            if CFGetTypeID(d.0) != CFDictionaryGetTypeID() {
                continue;
            }
            if let (Some(a), Some(b)) = (number(CFDictionaryGetValue(d.0, kr.0)), number(CFDictionaryGetValue(d.0, kw.0))) {
                r += a.max(0) as u64;
                w += b.max(0) as u64;
                any = true;
            }
        }
    }
    any.then_some((r, w))
}

#[cfg(test)]
mod tests {
    #[test]
    fn disk_counters_only_grow() {
        // Virtual machines may expose no block statistics at all.
        let Some(a) = super::disk_bytes() else { return eprintln!("no disk statistics on this machine") };
        let f = std::env::temp_dir().join(format!("mc-io-{}", uuid::Uuid::new_v4()));
        std::fs::write(&f, vec![7u8; 4 << 20]).unwrap();
        std::fs::File::open(&f).unwrap().sync_all().unwrap();
        let b = super::disk_bytes().unwrap();
        std::fs::remove_file(f).unwrap();
        eprintln!("disk bytes {:?} -> {:?}; battery {:?}", a, b, super::battery());
        assert!(b.0 >= a.0 && b.1 >= a.1);
    }
}
