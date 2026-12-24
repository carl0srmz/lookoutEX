//! macOS asks the user before an app may see the screen or the camera. The
//! other systems have nothing to ask here (Wayland has its own share dialog).

#[cfg(target_os = "macos")]
mod mac {
    use std::time::Duration;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        safe fn CGPreflightScreenCaptureAccess() -> bool;
        safe fn CGRequestScreenCaptureAccess() -> bool;
    }

    /// Shows the system's prompt the first time. The grant applies once the
    /// app is opened again.
    pub fn screen() -> Result<(), String> {
        if CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() {
            return Ok(());
        }
        Err("Allow LookoutEX in System Settings → Privacy & Security → Screen Recording, then open it again.".into())
    }

    /// Until this is dropped, macOS won't slow the app down (App Nap) while its
    /// window is covered.
    pub fn stay_awake() -> Retained<AnyObject> {
        // NSActivityUserInitiatedAllowingIdleSystemSleep
        let options: u64 = 0x00EF_FFFF;
        unsafe {
            let process: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![&*process, beginActivityWithOptions: options, reason: &*NSString::from_str("Recording")]
        }
    }

    /// `AVAuthorizationStatus`: 0 not asked yet, 1 restricted, 2 denied, 3 allowed.
    fn camera_status() -> isize {
        let Some(device) = AnyClass::get(c"AVCaptureDevice") else { return 3 };
        let video = NSString::from_str("vide");
        unsafe { msg_send![device, authorizationStatusForMediaType: &*video] }
    }

    fn ask_for_camera() {
        let Some(device) = AnyClass::get(c"AVCaptureDevice") else { return };
        let video = NSString::from_str("vide");
        let done = block2::RcBlock::new(|_allowed: Bool| {});
        let _: () = unsafe { msg_send![device, requestAccessForMediaType: &*video, completionHandler: &*done] };
    }

    pub async fn camera() -> Result<(), String> {
        if camera_status() == 0 {
            ask_for_camera();
            for _ in 0..600 {
                if camera_status() != 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        match camera_status() {
            3 => Ok(()),
            _ => Err("allow LookoutEX in System Settings → Privacy & Security → Camera".into()),
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{camera, screen, stay_awake};

#[cfg(not(target_os = "macos"))]
pub fn screen() -> Result<(), String> {
    Ok(())
}
