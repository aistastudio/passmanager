//! Native Messaging mode. No Tauri window, database, config, or logging here.
use super::{EXTENSION, Packet, failure, transport};
use std::io::{self, Read, Write};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

pub(super) const MAX_REQUEST: usize = 2048;
const MAX_RESPONSE: usize = 256 * 1024;

fn buffer(prefix: [u8; 4], maximum: usize) -> io::Result<Packet> {
    let len = u32::from_ne_bytes(prefix) as usize;
    if !(1..=maximum).contains(&len) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Zeroizing::new(vec![0; len]))
}

pub(super) async fn receive(
    reader: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> io::Result<Packet> {
    let mut prefix = [0; 4];
    reader.read_exact(&mut prefix).await?;
    let mut bytes = buffer(prefix, limit)?;
    reader.read_exact(&mut bytes).await?;
    Ok(bytes)
}

pub(super) async fn send(writer: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_RESPONSE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    writer
        .write_all(&(bytes.len() as u32).to_ne_bytes())
        .await?;
    writer.write_all(bytes).await?;
    writer.flush().await
}

fn read_request(mut input: impl Read) -> io::Result<Packet> {
    let mut prefix = [0; 4];
    input.read_exact(&mut prefix)?;
    let mut bytes = buffer(prefix, MAX_REQUEST)?;
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

async fn relay(request: Packet) -> io::Result<Packet> {
    let Ok(mut desktop) = transport::connect().await else {
        return Ok(failure("desktop_offline"));
    };
    send(&mut desktop, &request).await?;
    drop(request);
    receive(&mut desktop, MAX_RESPONSE).await
}

fn run_host() -> io::Result<()> {
    let request = read_request(io::stdin().lock())?;
    // The extension uses one port for one operation. Abort on disconnect or a second message.
    let (closed, closing) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        let _ = closed.send(());
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let response = runtime.block_on(async {
        tokio::select! {
            biased;
            _ = closing => None,
            result = tokio::time::timeout(Duration::from_secs(184), relay(request)) =>
                Some(result.ok().and_then(Result::ok).unwrap_or_else(|| failure("unavailable"))),
        }
    });
    if let Some(response) = response {
        let mut output = io::stdout().lock();
        output.write_all(&(response.len() as u32).to_ne_bytes())?;
        output.write_all(&response)?;
        output.flush()?;
    }
    Ok(())
}

pub(crate) fn host_mode() -> bool {
    let Some(arg) = std::env::args_os().nth(1) else {
        return false;
    };
    let Some(origin) = arg.to_str() else {
        return false;
    };
    if !origin.starts_with("chrome-extension://") {
        return false;
    }
    if origin == EXTENSION {
        let _ = run_host();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_single_native_message() {
        for size in [0u32, 1, MAX_REQUEST as u32 + 1, u32::MAX] {
            assert!(read_request(size.to_ne_bytes().as_slice()).is_err());
        }
        let message = [2u32.to_ne_bytes().as_slice(), b"{}"].concat();
        assert_eq!(&**read_request(message.as_slice()).unwrap(), b"{}");
    }
}
