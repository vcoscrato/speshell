//! HTTP/1.1 responses from the local whisper and Tailscale services. The IPN
//! stream can run indefinitely, so only individual messages are bounded.

use futures_lite::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};
use std::io::{self, ErrorKind};

pub const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_HEADERS: usize = 32 * 1024;

enum Framing {
    Length(usize),
    Chunked,
    UntilEof,
}

pub struct Response<R> {
    pub status: u16,
    framing: Framing,
    reader: R,
}

async fn line(reader: &mut (impl AsyncBufRead + Unpin), limit: usize) -> io::Result<String> {
    let mut line = String::new();
    reader.take(limit as u64).read_line(&mut line).await?;
    if !line.ends_with('\n') {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(line)
}

impl<R: AsyncBufRead + Unpin> Response<R> {
    pub async fn read(mut reader: R) -> io::Result<Self> {
        let first = line(&mut reader, MAX_HEADERS).await?;
        let mut parts = first.split_whitespace();
        if !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
            return Err(ErrorKind::InvalidData.into());
        }
        let status = parts.next().and_then(|s| s.parse().ok()).filter(|code| (100..600).contains(code)).ok_or(ErrorKind::InvalidData)?;
        let mut remaining = MAX_HEADERS - first.len();
        let mut framing = Framing::UntilEof;
        loop {
            let header = line(&mut reader, remaining).await?;
            remaining -= header.len();
            if header.trim().is_empty() {
                return Ok(Self { status, framing, reader });
            }
            let (key, value) = header.split_once(':').ok_or(ErrorKind::InvalidData)?;
            if key.eq_ignore_ascii_case("transfer-encoding") {
                if !value.trim().eq_ignore_ascii_case("chunked") || !matches!(framing, Framing::UntilEof) {
                    return Err(ErrorKind::InvalidData.into());
                }
                framing = Framing::Chunked;
            } else if key.eq_ignore_ascii_case("content-length") {
                if !matches!(framing, Framing::UntilEof) {
                    return Err(ErrorKind::InvalidData.into());
                }
                framing = Framing::Length(value.trim().parse().map_err(|_| ErrorKind::InvalidData)?);
            }
        }
    }

    pub async fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.framing {
            Framing::Length(0) => Ok(None),
            Framing::Chunked => {
                let header = line(&mut self.reader, MAX_HEADERS).await?;
                let size = header.split(';').next().unwrap_or_default().trim();
                let size = usize::from_str_radix(size, 16).map_err(|_| ErrorKind::InvalidData)?;
                if size == 0 {
                    // The last chunk ends with optional trailers and an empty line.
                    let mut remaining = MAX_HEADERS;
                    loop {
                        let trailer = line(&mut self.reader, remaining).await?;
                        remaining -= trailer.len();
                        if trailer == "\r\n" {
                            break;
                        }
                        if !trailer.contains(':') {
                            return Err(ErrorKind::InvalidData.into());
                        }
                    }
                    self.framing = Framing::Length(0);
                    return Ok(None);
                }
                if size > MAX_BODY {
                    return Err(ErrorKind::InvalidData.into());
                }
                let mut chunk = vec![0; size];
                self.reader.read_exact(&mut chunk).await?;
                let mut end = [0; 2];
                self.reader.read_exact(&mut end).await?;
                if &end != b"\r\n" {
                    return Err(ErrorKind::InvalidData.into());
                }
                Ok(Some(chunk))
            }
            Framing::Length(_) | Framing::UntilEof => {
                let bytes = self.reader.fill_buf().await?;
                let count = match &mut self.framing {
                    Framing::Length(left) => {
                        if bytes.is_empty() {
                            return Err(ErrorKind::UnexpectedEof.into());
                        }
                        let count = bytes.len().min(*left);
                        *left -= count;
                        count
                    }
                    _ => bytes.len(),
                };
                let piece = bytes[..count].to_vec();
                self.reader.consume(count);
                Ok((count > 0).then_some(piece))
            }
        }
    }

    pub async fn body(mut self) -> io::Result<Vec<u8>> {
        let mut body = Vec::new();
        while let Some(piece) = self.next().await? {
            if piece.len() > MAX_BODY - body.len() {
                return Err(ErrorKind::InvalidData.into());
            }
            body.extend(piece);
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;

    fn read(raw: &[u8]) -> io::Result<(u16, Vec<u8>)> {
        block_on(async {
            let response = Response::read(raw).await?;
            Ok((response.status, response.body().await?))
        })
    }

    #[test]
    fn reads_fixed_chunked_and_close_delimited_replies() {
        assert_eq!(read(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloextra").unwrap(), (200, b"hello".to_vec()));
        assert_eq!(
            read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n5;x=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: 1\r\n\r\n").unwrap().1,
            b"hello world"
        );
        assert_eq!(read(b"HTTP/1.0 404 Error\r\n\r\nmissing").unwrap(), (404, b"missing".to_vec()));
    }

    #[test]
    fn rejects_invalid_sizes_incomplete_bodies_and_ambiguous_framing() {
        for tail in [
            "Content-Length: -3\r\n\r\n",
            "Content-Length: 4\r\n\r\nhi",
            "Transfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n",
            "Transfer-Encoding: chunked\r\n\r\n2\r\nhixx0\r\n",
            "Transfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n",
            "Transfer-Encoding: chunked\r\n\r\n0\r\n",
            "Transfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n",
        ] {
            assert!(read(format!("HTTP/1.1 200 OK\r\n{tail}").as_bytes()).is_err());
        }
        assert!(read(&vec![b'x'; MAX_HEADERS + 1]).is_err());
    }
}
