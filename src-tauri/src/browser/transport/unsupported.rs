use std::io;
use tokio::io::DuplexStream;

pub(in crate::browser) struct Listener;

impl Listener {
    pub(in crate::browser) async fn bind() -> io::Result<Self> {
        Err(unsupported())
    }

    pub(in crate::browser) async fn accept(&mut self) -> io::Result<DuplexStream> {
        Err(unsupported())
    }
}

pub(in crate::browser) async fn connect() -> io::Result<DuplexStream> {
    Err(unsupported())
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "Browser IPC is supported on macOS and Windows",
    )
}
