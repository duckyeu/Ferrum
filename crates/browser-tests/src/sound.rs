//! What Windows really plays for a browser.
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{Interface, Result};

/// The loudest sample of the browser at this moment, from 0 to 1. Nothing without a
/// device for sound.
pub fn peak(root: u32) -> Option<f32> {
    let family = crate::process::tree(root);
    // SAFETY: The tests initialize COM on this thread. All interfaces end in the call.
    unsafe { measure(&family) }.ok()
}

/// # Safety
/// COM must be initialized on this thread.
unsafe fn measure(family: &[u32]) -> Result<f32> {
    let mut peak = 0.0_f32;
    // SAFETY: Plain calls on interfaces that are alive in this function.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let session = list.GetSession(i)?;
            let owner = session.cast::<IAudioSessionControl2>()?.GetProcessId()?;
            if family.contains(&owner) {
                let meter: IAudioMeterInformation = session.cast()?;
                peak = peak.max(meter.GetPeakValue()?);
            }
        }
    }
    Ok(peak)
}
