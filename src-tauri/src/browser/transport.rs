#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{Listener, connect};

#[cfg(windows)]
mod named_pipe;
#[cfg(windows)]
pub(super) use named_pipe::{Listener, connect};

#[cfg(not(any(target_os = "macos", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "macos", windows)))]
pub(super) use unsupported::{Listener, connect};
