//! Whether the user pays for every megabyte.
use crate::shell::Apartment;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

/// False if Windows does not know. Call it from a worker thread.
pub fn is_metered() -> bool {
    // A switch of a test. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    if let Some(answer) = std::env::var_os("FERRUM_TEST_METERED") {
        return answer == "1";
    }
    let Some(_com) = Apartment::enter() else {
        return false;
    };
    let mut cost = 0;
    // SAFETY: A plain query of a COM object of this thread. No address means any.
    let known = unsafe {
        CoCreateInstance::<_, INetworkCostManager>(&NetworkListManager, None, CLSCTX_ALL)
            .and_then(|manager| manager.GetCost(&mut cost, std::ptr::null()))
    };
    let limits = [
        NLM_CONNECTION_COST_FIXED,
        NLM_CONNECTION_COST_VARIABLE,
        NLM_CONNECTION_COST_OVERDATALIMIT,
        NLM_CONNECTION_COST_ROAMING,
    ];
    known.is_ok() && limits.iter().any(|limit| cost & limit.0 as u32 != 0)
}
