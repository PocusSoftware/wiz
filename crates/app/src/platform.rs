//! Everything that differs between operating systems, behind one set of functions.
//! `platform/macos.rs` is the macOS side, `platform/ios.rs` the iOS side,
//! `platform/windows.rs` the Windows side and `platform/linux.rs` the Linux side, with what
//! macOS and iOS share in `platform/cmd.rs` and what Windows and Linux share in
//! `platform/ctrl.rs`; the rest of the app calls these and never checks the OS itself.
//! Some features exist only on macOS (the Keychain, rsync transfers) and are simply
//! missing elsewhere.

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod cmd;
#[cfg(any(windows, target_os = "linux"))]
mod ctrl;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub use ios::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(not(any(target_os = "macos", target_os = "ios", windows, target_os = "linux")))]
compile_error!("Wiz runs on macOS, iOS, Windows and Linux");
