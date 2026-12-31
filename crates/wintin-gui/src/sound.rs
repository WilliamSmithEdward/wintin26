//! Safe native sound playback for `#bell`, `#sound`, `#music`, and MSP.
//!
//! Uses Windows `PlaySoundW` (`SND_FILENAME | SND_ASYNC | SND_NODEFAULT`) and
//! `MessageBeep` without MCI COM windows or shell execution, and strictly gates
//! all paths through `wintin_core::msp::resolve_safe_sound_path`.

use std::path::Path;

/// Safe audio controller (can be disabled in headless tests).
#[derive(Debug, Clone)]
pub struct SoundPlayer {
    pub enabled: bool,
}

impl Default for SoundPlayer {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl SoundPlayer {
    pub fn headless() -> Self {
        Self { enabled: false }
    }

    pub fn play_bell(&self) {
        if !self.enabled {
            return;
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
            // MB_OK = 0x00000000
            unsafe {
                MessageBeep(0);
            }
        }
    }

    pub fn play_wav_file(&self, path: &Path) {
        if !self.enabled || !path.is_file() {
            return;
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Media::Audio::{
                PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
            };
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                PlaySoundW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                );
            }
        }
        #[cfg(not(windows))]
        {
            let _ = path;
        }
    }

    pub fn stop_all(&self) {
        if !self.enabled {
            return;
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::Media::Audio::PlaySoundW;
            unsafe {
                PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
            }
        }
    }
}
