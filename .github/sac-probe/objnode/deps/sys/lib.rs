//! The bundle library: the root of the dependency graph. It names each dependency, so that a
//! cargo that warns about an unused dependency still builds every one of them.
use {midir as _, serialport as _, socket2 as _, sysdep as _};

#[cfg(unix)]
use nix as _;

#[cfg(target_os = "linux")]
use {btleplug as _, tokio as _};

#[cfg(windows)]
use windows as _;
