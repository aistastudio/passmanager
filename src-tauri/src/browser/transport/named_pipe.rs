use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{PCWSTR, PWSTR};

struct LocalAllocation(HLOCAL);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // The SID and security descriptor conversion routines allocate with LocalAlloc.
        let _ = unsafe { LocalFree(Some(self.0)) };
    }
}

fn user_sid(process: HANDLE) -> io::Result<String> {
    let mut handle = HANDLE::default();
    // The returned token belongs to this caller and remains open during the query.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut handle) }?;
    let token = unsafe { OwnedHandle::from_raw_handle(handle.0) };

    let mut size = 0;
    let first = unsafe {
        GetTokenInformation(HANDLE(token.as_raw_handle()), TokenUser, None, 0, &mut size)
    };
    if size < size_of::<TOKEN_USER>() as u32 {
        return Err(first
            .err()
            .map(io::Error::from)
            .unwrap_or_else(|| io::Error::other("Invalid Windows token user")));
    }
    // Word-aligned storage holds TOKEN_USER followed by the SID it points into.
    let mut data = vec![0_usize; (size as usize).div_ceil(size_of::<usize>())];
    unsafe {
        GetTokenInformation(
            HANDLE(token.as_raw_handle()),
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            size,
            &mut size,
        )
    }?;
    let user = unsafe { &*data.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = PWSTR::null();
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) }?;
    let _string = LocalAllocation(HLOCAL(sid.0.cast()));
    unsafe { sid.to_string() }.map_err(io::Error::other)
}

fn process_path(process: HANDLE) -> io::Result<Vec<u16>> {
    // Windows supports up to 32,767 code units in a long path.
    let mut path = vec![0_u16; 32_768];
    let mut size = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )
    }?;
    path.truncate(size as usize);
    Ok(path)
}

struct Identity {
    user: String,
    executable: Vec<u16>,
}

impl Identity {
    fn current() -> io::Result<Self> {
        let current = unsafe { GetCurrentProcess() };
        Ok(Self {
            user: user_sid(current)?,
            executable: process_path(current)?,
        })
    }

    fn endpoint(&self) -> String {
        format!(r"\\.\pipe\Passmanager.Browser.v1.{}", self.user)
    }

    fn verify(&self, pid: u32) -> io::Result<()> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
        // Keep the process object open while querying both its token and image path.
        let process = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        let handle = HANDLE(process.as_raw_handle());
        if user_sid(handle)? != self.user || process_path(handle)? != self.executable {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Browser IPC peer has a different user or executable",
            ));
        }
        Ok(())
    }
}

fn server_options() -> ServerOptions {
    let mut options = ServerOptions::new();
    options.reject_remote_clients(true).max_instances(32);
    options
}

pub(in crate::browser) struct Listener {
    server: NamedPipeServer,
    endpoint: String,
    identity: Identity,
}

impl Listener {
    pub(in crate::browser) async fn bind() -> io::Result<Self> {
        let identity = Identity::current()?;
        let endpoint = identity.endpoint();
        Self::bind_at(endpoint, identity).await
    }

    async fn bind_at(endpoint: String, identity: Identity) -> io::Result<Self> {
        // After drop, cancelled overlapped operations can still hold a pipe handle.
        // Yield to the IO driver, including on a single-threaded runtime. A live
        // owner or a persistent denial must still prevent the exclusive bind.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        let server = loop {
            match Self::create_first(&endpoint, &identity) {
                Ok(server) => break server,
                Err(error)
                    if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32)
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => return Err(error),
            }
        };
        Ok(Self {
            server,
            endpoint,
            identity,
        })
    }

    fn create_first(endpoint: &str, identity: &Identity) -> io::Result<NamedPipeServer> {
        let sddl: Vec<u16> = format!("D:P(D;;GA;;;NU)(A;;GA;;;{})\0", identity.user)
            .encode_utf16()
            .collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }?;
        let _descriptor = LocalAllocation(HLOCAL(descriptor.0));
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        // The first instance establishes the user-only ACL for the pipe name.
        unsafe {
            server_options()
                .first_pipe_instance(true)
                .create_with_security_attributes_raw(
                    endpoint,
                    (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
                )
        }
    }

    pub(in crate::browser) async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        let connected = self.server.connect().await;
        // Keep an instance open during the handoff so the secured name stays reserved.
        // Even a client that disconnected during connect needs a fresh listening instance.
        let next = server_options().create(&self.endpoint)?;
        let stream = std::mem::replace(&mut self.server, next);
        connected?;
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(HANDLE(stream.as_raw_handle()), &mut pid) }?;
        self.identity.verify(pid)?;
        Ok(stream)
    }
}

pub(in crate::browser) async fn connect() -> io::Result<NamedPipeClient> {
    let identity = Identity::current()?;
    connect_at(&identity.endpoint(), &identity).await
}

async fn connect_at(endpoint: &str, identity: &Identity) -> io::Result<NamedPipeClient> {
    // ClientOptions uses SECURITY_IDENTIFICATION so the server cannot impersonate the host.
    let options = ClientOptions::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    let client = loop {
        match options.open(endpoint) {
            Ok(client) => break client,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32)
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => return Err(error),
        }
    };
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut pid) }?;
    identity.verify(pid)?;
    Ok(client)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn private_listener_can_round_trip_and_rebind() {
        let identity = Identity::current().unwrap();
        let endpoint = format!("{}.{}", identity.endpoint(), uuid::Uuid::new_v4());
        let mut listener = Listener::bind_at(endpoint.clone(), Identity::current().unwrap())
            .await
            .unwrap();

        for _ in 0..2 {
            round_trip(&endpoint, &mut listener).await;
        }

        let mut other = Identity::current().unwrap();
        other.executable.clear();
        let error = connect_at(&endpoint, &other).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        drop(listener);
        let mut rebound = Listener::bind_at(endpoint.clone(), identity).await.unwrap();
        round_trip(&endpoint, &mut rebound).await;
    }

    async fn round_trip(endpoint: &str, listener: &mut Listener) {
        let identity = Identity::current().unwrap();
        let (client, server) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(connect_at(endpoint, &identity), listener.accept())
        })
        .await
        .unwrap();
        let (mut client, mut server) = (client.unwrap(), server.unwrap());
        client.write_all(b"hello").await.unwrap();
        let mut bytes = [0; 5];
        server.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"hello");
    }

    #[tokio::test]
    async fn rebind_preserves_exclusive_ownership_and_returns_on_persistent_denial() {
        let identity = Identity::current().unwrap();
        let endpoint = format!("{}.{}", identity.endpoint(), uuid::Uuid::new_v4());
        let mut owner = Listener::bind_at(endpoint.clone(), identity).await.unwrap();
        let duplicate = tokio::time::timeout(
            Duration::from_secs(3),
            Listener::bind_at(endpoint.clone(), Identity::current().unwrap()),
        )
        .await
        .expect("a second listener must fail within a bounded time");
        assert_eq!(
            duplicate.err().expect("duplicate owner").raw_os_error(),
            Some(ERROR_ACCESS_DENIED.0 as i32)
        );
        round_trip(&endpoint, &mut owner).await;
    }

    #[tokio::test]
    async fn rebind_allows_pending_accept_cancellation_to_complete() {
        let identity = Identity::current().unwrap();
        let endpoint = format!("{}.{}", identity.endpoint(), uuid::Uuid::new_v4());
        let mut listener = Listener::bind_at(endpoint.clone(), identity).await.unwrap();
        for _ in 0..3 {
            // Poll the accept exactly once, leaving a pending ConnectNamedPipe.
            tokio::select! {
                biased;
                _ = listener.accept() => panic!("unexpected connection"),
                _ = std::future::ready(()) => {}
            }
            drop(listener);
            listener = Listener::bind_at(endpoint.clone(), Identity::current().unwrap())
                .await
                .unwrap();
        }
        round_trip(&endpoint, &mut listener).await;
    }

    #[tokio::test]
    async fn stop_listener_during_pairing_then_enable_again() {
        let identity = Identity::current().unwrap();
        let endpoint = format!("{}.{}", identity.endpoint(), uuid::Uuid::new_v4());
        for _ in 0..2 {
            let listener = Listener::bind_at(endpoint.clone(), Identity::current().unwrap())
                .await
                .unwrap();
            let client = connect_at(&endpoint, &identity).await.unwrap();
            crate::browser::tests::stop_during_pairing(listener, client).await;
        }
    }
}
