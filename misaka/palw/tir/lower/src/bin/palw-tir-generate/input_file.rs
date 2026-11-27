//! Keep a publication worker cancellable while a pipe is waiting for its writer or for more data.
use super::ExecutionControl;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::Duration;

fn receive<T>(receiver: &Receiver<T>, control: &ExecutionControl) -> io::Result<T> {
    loop {
        control.check().map_err(io::Error::other)?;
        match receiver.recv_timeout(Duration::from_millis(25)) {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("input reader stopped")),
        }
    }
}

enum Source {
    Regular(File),
    Stream { chunks: Receiver<io::Result<Vec<u8>>>, pending: Cursor<Vec<u8>>, eof: bool },
}

pub(super) struct InputFile {
    source: Source,
    control: ExecutionControl,
}

impl InputFile {
    pub fn open(path: &Path, control: &ExecutionControl) -> io::Result<Self> {
        control.check().map_err(io::Error::other)?;
        let path = path.to_owned();
        let (opened, result) = sync_channel(0);
        // Blocking open preserves FIFO connection and empty-stream EOF semantics. Only the
        // helper can wait on the writer. The main thread owns every lease and staging directory.
        std::thread::Builder::new().name("decoder-input".into()).spawn(move || {
            let mut file = match File::open(path).and_then(|f| Ok((f.metadata()?.is_file(), f))) {
                Ok((true, file)) => {
                    let _ = opened.send(Ok(Source::Regular(file)));
                    return;
                }
                Ok((false, file)) => file,
                Err(error) => {
                    let _ = opened.send(Err(error));
                    return;
                }
            };
            let (tx, chunks) = sync_channel(0);
            if opened.send(Ok(Source::Stream { chunks, pending: Cursor::default(), eof: false })).is_err() {
                return;
            }
            loop {
                let mut buf = vec![0; 64 << 10];
                let result = match file.read(&mut buf) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    result => result.map(|n| {
                        buf.truncate(n);
                        buf
                    }),
                };
                let finished = !matches!(&result, Ok(chunk) if !chunk.is_empty());
                if tx.send(result).is_err() || finished {
                    return;
                }
            }
        })?;
        Ok(Self { source: receive(&result, control)??, control: control.clone() })
    }

    pub fn regular(&self) -> Option<&File> {
        if let Source::Regular(file) = &self.source { Some(file) } else { None }
    }

    pub fn into_regular(self) -> Option<File> {
        if let Source::Regular(file) = self.source { Some(file) } else { None }
    }
}

impl Read for InputFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.control.check().map_err(io::Error::other)?;
        match &mut self.source {
            Source::Regular(file) => file.read(buf),
            Source::Stream { chunks, pending, eof } => {
                let n = pending.read(buf)?;
                if n != 0 || buf.is_empty() || *eof {
                    return Ok(n);
                }
                let chunk = receive(chunks, &self.control)??;
                *eof = chunk.is_empty();
                *pending = Cursor::new(chunk);
                pending.read(buf)
            }
        }
    }
}
