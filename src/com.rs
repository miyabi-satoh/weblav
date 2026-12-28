//! Windows の COM を使うスレッドの初期化と後始末。

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HRESULT;

/// このスレッドで COM を使えるようにし、手放すときに後始末する。
pub(crate) struct Apartment {
    initialized: bool,
}

impl Apartment {
    pub(crate) fn enter() -> Result<Self, HRESULT> {
        match unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) } {
            // このスレッドが別の形で初期化済み。そのまま使え、後始末はしてはいけない。
            RPC_E_CHANGED_MODE => Ok(Self { initialized: false }),
            code if code.is_ok() => Ok(Self { initialized: true }),
            code => Err(code),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}
