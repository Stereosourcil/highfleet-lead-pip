//! Function entry -> near relay -> tail jump, keeping the native return address.
//!
//! Adapted from visual_overhaul/src/call_hook.rs. These are independent cdylib crates.
//! The relay has no frame, so the Rust replacement keeps normal DLL unwind info.

use std::ffi::c_void;

use patchy::PatchSession;
use windows_sys::Win32::System::{
    Diagnostics::Debug::FlushInstructionCache,
    Memory::{
        VirtualAlloc, VirtualFree, VirtualProtect, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE,
        PAGE_EXECUTE_READ, PAGE_READWRITE,
    },
    Threading::GetCurrentProcess,
};

const ALLOCATION_GRANULARITY: usize = 0x1_0000;
const RELAY_PAGE_BYTES: usize = 0x1000;
const SEARCH_STEPS: usize = 1024;

/// Byte-check `site` against `expected`.
///
/// # Safety
/// `site..site+expected.len()` must be mapped code of the supported image.
pub unsafe fn check(site: usize, expected: &[u8]) -> Result<(), String> {
    // SAFETY: caller guarantees a bounded mapped code range.
    if unsafe { std::slice::from_raw_parts(site as *const u8, expected.len()) } != expected {
        return Err(format!("native code differs at {site:#x}; another mod or unsupported build"));
    }
    Ok(())
}

/// Allocate an RX absolute-jump relay within rel32 range of `site + 5`.
fn build_relay(site: usize, replacement: *const ()) -> Result<(*mut c_void, i32), String> {
    let continuation = site.checked_add(5).ok_or("CALL address overflow")?;
    let relay = allocate_near(site)?;
    let displacement = match i32::try_from(relay as i128 - continuation as i128) {
        Ok(displacement) => displacement,
        Err(_) => {
            unsafe { VirtualFree(relay, 0, MEM_RELEASE) };
            return Err("relay is outside CALL rel32 range".into());
        }
    };
    let mut code = [0u8; 14];
    code[..6].copy_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    code[6..].copy_from_slice(&(replacement as usize).to_le_bytes());
    // SAFETY: fresh private RW page that no native code reaches yet.
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), relay.cast::<u8>(), code.len()) };
    let mut previous = 0;
    if unsafe { VirtualProtect(relay, RELAY_PAGE_BYTES, PAGE_EXECUTE_READ, &mut previous) } == 0 {
        let error = std::io::Error::last_os_error();
        unsafe { VirtualFree(relay, 0, MEM_RELEASE) };
        return Err(format!("cannot protect CALL relay: {error}"));
    }
    if unsafe { FlushInstructionCache(GetCurrentProcess(), relay, code.len()) } == 0 {
        let error = std::io::Error::last_os_error();
        unsafe { VirtualFree(relay, 0, MEM_RELEASE) };
        return Err(format!("cannot flush CALL relay: {error}"));
    }
    Ok((relay, displacement))
}

/// Detour a function entry whose first `stolen.len()` bytes (at least 5) are
/// whole, position-independent instructions that no jump targets. The entry
/// becomes `JMP relay` (relay -> `replacement`); the returned gateway runs the
/// stolen bytes then continues at `entry + stolen.len()`, i.e. it calls the
/// original function.
///
/// # Safety
/// Startup only, supported image, nothing executing the entry; `replacement` has the
/// exact Win64 ABI of the original; the stolen bytes must be relocatable
/// (no RIP-relative operand, no branch).
pub unsafe fn prepare_entry(
    session: &mut PatchSession,
    entry: usize,
    stolen: &[u8],
    replacement: *const (),
) -> Result<usize, String> {
    if stolen.len() < 5 || stolen.len() > 32 {
        return Err(format!("bad stolen length at {entry:#x}"));
    }
    unsafe { check(entry, stolen)? };
    // Gateway: stolen prologue + JMP [RIP+0] + absolute continuation.
    let gateway = allocate_near(entry)?;
    let mut code = Vec::with_capacity(stolen.len() + 14);
    code.extend_from_slice(stolen);
    code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    code.extend_from_slice(&(entry + stolen.len()).to_le_bytes());
    // SAFETY: fresh private RW page that no native code reaches yet.
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), gateway.cast::<u8>(), code.len()) };
    let mut previous = 0;
    if unsafe { VirtualProtect(gateway, RELAY_PAGE_BYTES, PAGE_EXECUTE_READ, &mut previous) } == 0
        || unsafe { FlushInstructionCache(GetCurrentProcess(), gateway, code.len()) } == 0
    {
        let error = std::io::Error::last_os_error();
        unsafe { VirtualFree(gateway, 0, MEM_RELEASE) };
        return Err(format!("cannot prepare entry gateway: {error}"));
    }
    let (relay, displacement) = match build_relay(entry, replacement) {
        Ok(relay) => relay,
        Err(error) => {
            unsafe { VirtualFree(gateway, 0, MEM_RELEASE) };
            return Err(error);
        }
    };
    let mut patch = vec![0x90u8; stolen.len()];
    patch[0] = 0xe9;
    patch[1..5].copy_from_slice(&displacement.to_le_bytes());
    if let Err(error) = unsafe { session.overwrite(entry, &patch) } {
        unsafe {
            VirtualFree(relay, 0, MEM_RELEASE);
            VirtualFree(gateway, 0, MEM_RELEASE);
        }
        return Err(error.to_string());
    }
    Ok(gateway as usize)
}

fn allocate_near(site: usize) -> Result<*mut c_void, String> {
    let origin = site / ALLOCATION_GRANULARITY * ALLOCATION_GRANULARITY;
    for step in 1..=SEARCH_STEPS {
        let distance = step * ALLOCATION_GRANULARITY;
        for candidate in [origin.checked_sub(distance), origin.checked_add(distance)]
            .into_iter()
            .flatten()
        {
            // SAFETY: reserve fresh private memory; never overwrites mappings.
            let allocation = unsafe {
                VirtualAlloc(
                    candidate as *const c_void,
                    RELAY_PAGE_BYTES,
                    MEM_RESERVE | MEM_COMMIT,
                    PAGE_READWRITE,
                )
            };
            if allocation.is_null() {
                continue;
            }
            if allocation as usize == candidate {
                return Ok(allocation);
            }
            unsafe { VirtualFree(allocation, 0, MEM_RELEASE) };
        }
    }
    Err("no free CALL-relay page within the bounded 64 MiB search".into())
}
