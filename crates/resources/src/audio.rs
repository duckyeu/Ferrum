//! Whether Windows plays anything for a process tree. Chromium says when a page starts
//! to sound but not when it stops, so silence needs evidence of its own.
use crate::windows::family;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{Interface, Result};

/// Nothing if Windows does not answer. Blocks for a few milliseconds, so call it on a
/// worker thread that nothing else uses.
pub fn playing(root: u32) -> Option<bool> {
    let family = family(root)?;
    // SAFETY: This thread joins COM only for the query below, which releases every
    // interface before it leaves.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let answer = sessions(|process| family.contains(&process));
        CoUninitialize();
        answer.ok()
    }
}

/// # Safety
/// COM must be initialized on this thread.
unsafe fn sessions(ours: impl Fn(u32) -> bool) -> Result<bool> {
    // SAFETY: Plain calls on interfaces that are alive in this function.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            let manager: IAudioSessionManager2 = devices.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            for i in 0..list.GetCount()? {
                let session = list.GetSession(i)?;
                if session.GetState()? == AudioSessionStateActive
                    && ours(session.cast::<IAudioSessionControl2>()?.GetProcessId()?)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_silent_program_plays_nothing() {
        // Without the audio service there is no answer, which is not the same.
        let answer = std::thread::spawn(|| super::playing(std::process::id()));
        assert_ne!(answer.join().unwrap(), Some(true));
    }
}
