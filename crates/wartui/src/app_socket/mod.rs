//! The socket the terminal app on Android hands this process its devices over.
//!
//! The terminal app (`crates/wartui-ffi/android/wartui-terminal`) runs wartui on a terminal widget
//! whose JNI closes every inherited descriptor in the child, so nothing the app opened reaches
//! wartui by inheritance. Instead wartui connects back to a Unix socket the app listens on, named
//! by [`VARIABLE`] as an absolute path, and the app passes each device's descriptor over it as
//! `SCM_RIGHTS`. That variable, present, non-empty and absolute, is the one switch: without it
//! wartui behaves as it does in any other terminal.
//!
//! A connection's first record names its purpose, and the rest of the connection serves it: a USB
//! connection opens with `UsbOpen` ([`usb`]), and the Bluetooth radio's with `RadioHello`
//! ([`radio`]). Each purpose is its own connection, so adding one adds records and reshapes none
//! ([`records`]).
//!
//! This socket is the terminal app's seam, not the phone app's. The phone app links wartui as a
//! library (`wartui-ffi`) and needs none of it, so the socket and its records go when that app
//! replaces the terminal app.

use std::ffi::OsString;
use std::path::PathBuf;

pub mod radio;
pub mod records;
pub mod usb;

/// The environment variable that names the app's socket.
pub const VARIABLE: &str = "WARTUI_APP_SOCKET";

/// The app's socket, as `lookup` reads [`VARIABLE`]: `None` when it is unset, empty or relative.
pub fn path_from(lookup: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let path = PathBuf::from(lookup(VARIABLE)?);
    path.is_absolute().then_some(path)
}

/// The app's socket, from this process's environment.
#[cfg(target_os = "android")]
pub fn path() -> Option<PathBuf> {
    path_from(|name| std::env::var_os(name))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{VARIABLE, path_from};

    fn holding(value: Option<&str>) -> impl Fn(&str) -> Option<OsString> {
        let value = value.map(OsString::from);
        move |name| {
            assert_eq!(name, VARIABLE);
            value.clone()
        }
    }

    #[test]
    fn app_socket_is_absent_when_variable_is_unset_empty_or_relative() {
        assert_eq!(path_from(holding(None)), None);
        assert_eq!(path_from(holding(Some(""))), None);
        assert_eq!(path_from(holding(Some("app.sock"))), None);
        assert_eq!(path_from(holding(Some("files/app.sock"))), None);
    }

    #[test]
    fn app_socket_is_named_when_variable_holds_an_absolute_path() {
        assert_eq!(
            path_from(holding(Some("/data/data/app/files/app.sock"))),
            Some(PathBuf::from("/data/data/app/files/app.sock"))
        );
    }
}
