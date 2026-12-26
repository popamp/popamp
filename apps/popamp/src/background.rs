//! Work done while the music plays, such as the library's scan, gives
//! way to playback: its thread asks for the processor and the disk only
//! when nothing else wants them.

/// Lowers the calling thread's claim on the processor and the disk.
pub fn yield_to_playback() {
    imp();
}

#[cfg(target_os = "linux")]
fn imp() {
    // SAFETY: plain system calls about the calling thread, no pointers.
    unsafe {
        // Linux keeps a nice value per thread, named by its id.
        let _ = libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 19);
        // The lowest level of the best-effort class: the disk serves it
        // after playback without starving it while music streams.
        const WHO_PROCESS: libc::c_long = 1;
        const BEST_EFFORT_LOWEST: libc::c_long = (2 << 13) | 7;
        let _ = libc::syscall(libc::SYS_ioprio_set, WHO_PROCESS, 0 as libc::c_long, BEST_EFFORT_LOWEST);
    }
}

#[cfg(windows)]
fn imp() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    // SAFETY: the pseudo handle of the calling thread needs no closing.
    unsafe {
        // Background mode lowers both the processor and the disk priority.
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn imp() {}
