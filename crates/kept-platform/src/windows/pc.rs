//! What this PC has inside.

use super::d3d::{adapters, monitor_of, monitor_size};
use super::{shell, video_encoder};
use crate::CaptureTarget;
use kept_core::advice::{Chip, Pc};
use kept_core::VideoCodec;
use std::path::Path;
use windows::core::w;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// As its maker calls it, such as "AMD Ryzen 7 5800X 8-Core Processor".
pub fn processor() -> String {
    let (key, name) = (w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w!("ProcessorNameString"));
    let mut text = [0u16; 256];
    let mut size = size_of_val(&text) as u32;
    let to = Some(text.as_mut_ptr().cast());
    let found = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, None, to, Some(&mut size)).is_ok()
    };
    let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    if found {
        String::from_utf16_lossy(&text[..len]).trim().to_string()
    } else {
        String::new()
    }
}

/// Bytes that programs can use, which is a little less than what was bought.
pub fn memory() -> u64 {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        m.ullTotalPhys
    } else {
        0
    }
}

/// Every graphics chip, and whether it can record. May take a second, so not for the window's thread.
pub fn chips() -> Vec<Chip> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_err() {
            return vec![];
        }
        let all = adapters(monitor_of(CaptureTarget::PrimaryMonitor)).unwrap_or_default();
        let mut out: Vec<Chip> = vec![];
        for a in all {
            let memory = a.handle.GetDesc1().map_or(0, |d| d.DedicatedVideoMemory as u64);
            let encodes = video_encoder::find(&a, VideoCodec::H264).is_some();
            // Laptops may list the same chip twice.
            if !out.iter().any(|c| c.name == a.name) {
                out.push(Chip { name: a.name, memory, encodes });
            }
        }
        let _ = MFShutdown();
        out
    }
}

/// All of it, with the room left where clips would go.
pub fn look(clips: &Path) -> Pc {
    Pc {
        processor: processor(),
        threads: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
        memory: memory(),
        chips: chips(),
        screen_height: monitor_size(monitor_of(CaptureTarget::PrimaryMonitor)).1,
        free: shell::disk_space(clips).map_or(0, |(free, _)| free),
    }
}
