mod security;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::RecvTimeoutError,
    },
    time::Duration,
};

use interprocess::{
    local_socket::{ListenerOptions, Stream},
    os::windows::local_socket::ListenerOptionsExt,
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        IO::CancelSynchronousIo,
        RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId},
        Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE},
    },
};

use crate::{
    domain::IpcSystem,
    error::{Error, Result},
};

/// Local sockets are named pipes (byte mode, duplex) on Windows.
pub struct WindowsIpc;

impl IpcSystem for WindowsIpc {
    fn current_session_id() -> Result<u32> {
        let mut session_id = 0;
        unsafe { ProcessIdToSessionId(std::process::id(), &mut session_id)? };
        Ok(session_id)
    }

    fn interactive_session_id() -> Option<u32> {
        let session_id = unsafe { WTSGetActiveConsoleSessionId() };
        (session_id != u32::MAX).then_some(session_id)
    }

    fn endpoint(name: &str, session_id: u32) -> String {
        format!(r"\\.\pipe\{name}-{session_id}")
    }

    fn secure_listener(options: ListenerOptions<'_>) -> Result<ListenerOptions<'_>> {
        Ok(options.security_descriptor(security::create_security_descriptor()?))
    }

    /// Named pipe local sockets have no read/write timeouts, so the exchange is cancelled from a
    /// watchdog thread with `CancelSynchronousIo`.
    fn with_io_timeout<T>(
        stream: &Stream,
        timeout: Duration,
        io: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _skip_linger = SkipLingerOnDrop(stream);
        let thread = ThreadHandle::current()?;
        let timed_out = AtomicBool::new(false);

        let result = std::thread::scope(|scope| {
            let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
            let (thread, timed_out) = (&thread, &timed_out);
            scope.spawn(move || {
                if let Err(RecvTimeoutError::Timeout) = done_rx.recv_timeout(timeout) {
                    timed_out.store(true, Ordering::Release);
                    // retry until the exchange finishes, the I/O could start right after a cancel
                    while let Err(RecvTimeoutError::Timeout) =
                        done_rx.recv_timeout(Duration::from_millis(10))
                    {
                        thread.cancel_io();
                    }
                }
            });
            let result = io();
            drop(done_tx);
            result
        });

        if timed_out.load(Ordering::Acquire) && result.is_err() {
            return Err(Error::Timeout("No response from IPC stream".to_string()));
        }
        result
    }
}

/// Marks a blocking Windows named-pipe stream as already flushed before drop so `interprocess`
/// never hands the handle off to its detached `"linger pool (persist.)"` thread. That thread
/// would otherwise outlive injected hook DLLs (like `sluhk.dll` inside `explorer.exe`) and
/// crash the host process with an execute access violation after the DLL is unloaded.
struct SkipLingerOnDrop<'a>(&'a Stream);

impl Drop for SkipLingerOnDrop<'_> {
    fn drop(&mut self) {
        let Stream::NamedPipe(pipe) = self.0;
        pipe.inner().assume_flushed();
    }
}

/// Owned handle of a thread, stored as address because `HANDLE` is not `Send`.
struct ThreadHandle(isize);

impl ThreadHandle {
    fn current() -> Result<Self> {
        // CancelSynchronousIo needs a real handle with THREAD_TERMINATE access, not the pseudo one
        let thread = unsafe { OpenThread(THREAD_TERMINATE, false, GetCurrentThreadId())? };
        Ok(Self(thread.0 as isize))
    }

    fn cancel_io(&self) {
        let _ = unsafe { CancelSynchronousIo(HANDLE(self.0 as _)) };
    }
}

impl Drop for ThreadHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.0 as _)) };
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        sync::atomic::{AtomicU32, Ordering},
        time::Duration,
    };

    use interprocess::local_socket::{
        GenericFilePath, ListenerOptions, Stream, ToFsName, traits::Listener as _,
    };

    use super::WindowsIpc;
    use crate::{
        common::{END_OF_TRANSMISSION_BLOCK, connect, send_to_ipc_stream_blocking},
        domain::IpcSystem,
        error::Error,
        messages::IpcResponse,
    };

    static TEST_PIPE_COUNTER: AtomicU32 = AtomicU32::new(0);

    fn unique_pipe_path() -> String {
        let n = TEST_PIPE_COUNTER.fetch_add(1, Ordering::Relaxed);
        format!(r"\\.\pipe\slu-ipc-linger-test-{}-{n}", std::process::id())
    }

    fn connect_to_unread_server() -> (
        Stream,
        std::sync::mpsc::Sender<()>,
        std::thread::JoinHandle<()>,
    ) {
        let path = unique_pipe_path();
        let listener = ListenerOptions::new()
            .name(path.clone().to_fs_name::<GenericFilePath>().unwrap())
            .create_sync()
            .unwrap();

        let (accepted_tx, accepted_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let conn = listener.accept().unwrap();
            let _ = accepted_tx.send(());
            // Keep the server handle open without reading so client writes stay unread in the pipe.
            let _ = release_rx.recv();
            drop(conn);
        });

        let stream = connect(&path).unwrap();
        accepted_rx.recv().unwrap();
        (stream, release_tx, server)
    }

    fn check_flush_elided_before_drop(
        stream: Stream,
        release_tx: std::sync::mpsc::Sender<()>,
        server: std::thread::JoinHandle<()>,
    ) {
        // While the server still has not read the written bytes, `pipe.inner().flush()` is a
        // no-op only if `SkipLingerOnDrop` cleared `needs_flush` via `assume_flushed()`.
        // Without the guard, `FlushFileBuffers` blocks here until the server closes the pipe.
        let flush_res = {
            let Stream::NamedPipe(pipe) = &stream;
            let (flush_tx, flush_rx) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let _ = flush_tx.send(pipe.inner().flush());
                });
                let res = flush_rx.recv_timeout(Duration::from_millis(200));
                if res.is_err() {
                    let _ = release_tx.send(());
                }
                res
            })
        };

        drop(stream);
        let _ = release_tx.send(());
        server.join().unwrap();

        assert!(
            matches!(flush_res, Ok(Ok(()))),
            "expected SkipLingerOnDrop to clear pending-flush state before drop (got {flush_res:?})"
        );
    }

    #[test]
    fn blocking_send_completes_and_drops_without_linger_on_reply_and_disconnect() {
        // Normal round-trip reply
        let path_ok = unique_pipe_path();
        let listener_ok = ListenerOptions::new()
            .name(path_ok.clone().to_fs_name::<GenericFilePath>().unwrap())
            .create_sync()
            .unwrap();

        let server_ok = std::thread::spawn(move || {
            let conn = listener_ok.accept().unwrap();
            let mut reader = BufReader::new(&conn);
            let mut req = Vec::new();
            reader
                .read_until(END_OF_TRANSMISSION_BLOCK, &mut req)
                .unwrap();

            let resp = IpcResponse::Success.to_bytes().unwrap();
            let mut writer = &conn;
            writer.write_all(&resp).unwrap();
            writer.write_all(&[END_OF_TRANSMISSION_BLOCK]).unwrap();
            writer.flush().unwrap();
        });

        let stream_ok = connect(&path_ok).unwrap();
        let res = send_to_ipc_stream_blocking(&stream_ok, b"ping").unwrap();
        assert!(matches!(res, IpcResponse::Success));
        drop(stream_ok);
        server_ok.join().unwrap();

        // Early server disconnect before sending a reply
        let path_err = unique_pipe_path();
        let listener_err = ListenerOptions::new()
            .name(path_err.clone().to_fs_name::<GenericFilePath>().unwrap())
            .create_sync()
            .unwrap();

        let server_err = std::thread::spawn(move || {
            let conn = listener_err.accept().unwrap();
            drop(conn);
        });

        let stream_err = connect(&path_err).unwrap();
        let err = send_to_ipc_stream_blocking(&stream_err, b"ping");
        assert!(err.is_err());
        drop(stream_err);
        server_err.join().unwrap();
    }

    #[test]
    fn with_io_timeout_clears_pending_flush_before_stream_drop() {
        // Case 1: Normal return after writing unread bytes (`local_socket::Stream::flush` is a
        // no-op, leaving the underlying `PipeStream` dirty unless `SkipLingerOnDrop` runs).
        let (stream_ok, release_ok, server_ok) = connect_to_unread_server();
        let write_res = WindowsIpc::with_io_timeout(&stream_ok, Duration::from_secs(1), || {
            let mut writer = std::io::BufWriter::new(&stream_ok);
            writer.write_all(b"ping")?;
            writer.write_all(&[END_OF_TRANSMISSION_BLOCK])?;
            writer.flush()?;
            Ok(())
        });
        assert!(write_res.is_ok());
        check_flush_elided_before_drop(stream_ok, release_ok, server_ok);

        // Case 2: Timeout error path when `FlushFileBuffers` itself is cancelled by
        // `CancelSynchronousIo`, which causes `interprocess` to re-mark `needs_flush` dirty.
        let (stream_timeout, release_timeout, server_timeout) = connect_to_unread_server();
        let timeout_res =
            WindowsIpc::with_io_timeout(&stream_timeout, Duration::from_millis(50), || {
                let mut writer = std::io::BufWriter::new(&stream_timeout);
                writer.write_all(b"ping")?;
                writer.write_all(&[END_OF_TRANSMISSION_BLOCK])?;
                writer.flush()?;
                let Stream::NamedPipe(pipe) = &stream_timeout;
                pipe.inner().flush()?;
                Ok(())
            });
        assert!(matches!(timeout_res, Err(Error::Timeout(_))));
        check_flush_elided_before_drop(stream_timeout, release_timeout, server_timeout);
    }
}
