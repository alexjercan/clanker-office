//! A small HTTP/1.1 server side for one request on each connection. It accepts only what an MCP client sends.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::rpc::is_supported_version;

pub const PATH: &str = "/mcp";
const HEADER_MAX: usize = 8 << 10;
pub const BODY_MAX: usize = 16 << 20;
pub const RESPONSE_MAX: usize = 16 << 20;
/// The time to receive a request, and the time to send a response.
const IO_TIME: Duration = Duration::from_secs(5);
/// The time for the client to read an early answer.
const LINGER: Duration = Duration::from_secs(1);

const JSON_TYPE: &str = "application/json";
const EVENT_TYPE: &str = "text/event-stream";
const TEXT_TYPE: &str = "text/plain; charset=utf-8";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Accepted,
    BadRequest,
    Unauthorized,
    NotFound,
    MethodNotAllowed,
    LengthRequired,
    TooLarge,
    UnsupportedType,
    HeadersTooLarge,
}

impl Status {
    const fn line(self) -> &'static str {
        match self {
            Self::Ok => "200 OK",
            Self::Accepted => "202 Accepted",
            Self::BadRequest => "400 Bad Request",
            Self::Unauthorized => "401 Unauthorized",
            Self::NotFound => "404 Not Found",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::LengthRequired => "411 Length Required",
            Self::TooLarge => "413 Content Too Large",
            Self::UnsupportedType => "415 Unsupported Media Type",
            Self::HeadersTooLarge => "431 Request Header Fields Too Large",
        }
    }

    const fn header(self) -> &'static str {
        match self {
            Self::Unauthorized => "WWW-Authenticate: Bearer\r\n",
            Self::MethodNotAllowed => "Allow: POST\r\n",
            _ => "",
        }
    }

    /// The cause, for a person who reads the log of a client.
    fn text(self) -> String {
        match self {
            Self::TooLarge => format!(
                "The request body is larger than the limit of {} MiB.",
                BODY_MAX >> 20
            ),
            _ => String::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Kind {
    /// A JSON-RPC message with this length.
    Post(usize),
    /// The client wants messages of the server.
    Events,
}

/// The headers of an accepted request.
#[derive(Debug, PartialEq, Eq)]
pub struct Head {
    pub kind: Kind,
    /// The value of the `Authorization` header.
    pub authorization: String,
}

/// The known headers. Each can be in a request one time only.
#[derive(Default)]
struct Headers<'a> {
    host: Option<&'a str>,
    authorization: Option<&'a str>,
    content_length: Option<&'a str>,
    content_type: Option<&'a str>,
    connection: Option<&'a str>,
    protocol_version: Option<&'a str>,
    session: Option<&'a str>,
    origin: Option<&'a str>,
    accept: Option<&'a str>,
}

const REFUSED: [&str; 4] = ["transfer-encoding", "trailer", "expect", "upgrade"];

fn is_token(text: &str) -> bool {
    let known = |c: u8| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c);
    !text.is_empty() && text.bytes().all(known)
}

fn is_json(value: &str) -> bool {
    let (media, parameter) = match value.split_once(';') {
        Some((media, parameter)) => (media, Some(parameter.trim_matches([' ', '\t']))),
        None => (value, None),
    };
    let utf8 = |text: &str| {
        text.eq_ignore_ascii_case("charset=utf-8") || text.eq_ignore_ascii_case("charset=\"utf-8\"")
    };
    media
        .trim_matches([' ', '\t'])
        .eq_ignore_ascii_case(JSON_TYPE)
        && parameter.is_none_or(utf8)
}

/// `text` has all lines of the headers, without the empty line at the end.
pub fn parse(text: &[u8], address: &str) -> Result<Head, Status> {
    let bad = Status::BadRequest;
    let text = std::str::from_utf8(text).map_err(|_| bad)?;
    let mut lines = text.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some("HTTP/1.1"), None) = (
        request.next(),
        request.next(),
        request.next(),
        request.next(),
    ) else {
        return Err(bad);
    };
    if !is_token(method) || target.is_empty() {
        return Err(bad);
    }
    let mut headers = Headers::default();
    for line in lines {
        // A line that starts with a space continues the last line. That is obsolete.
        let (name, value) = line.split_once(':').ok_or(bad)?;
        let value = value.trim_matches([' ', '\t']);
        if !is_token(name) || value.bytes().any(|c| (c < b' ' && c != b'\t') || c == 127) {
            return Err(bad);
        }
        let name = name.to_ascii_lowercase();
        if REFUSED.contains(&name.as_str()) {
            return Err(bad);
        }
        let place = match name.as_str() {
            "host" => &mut headers.host,
            "authorization" => &mut headers.authorization,
            "content-length" => &mut headers.content_length,
            "content-type" => &mut headers.content_type,
            "connection" => &mut headers.connection,
            "mcp-protocol-version" => &mut headers.protocol_version,
            "mcp-session-id" => &mut headers.session,
            "origin" => &mut headers.origin,
            // A client can send more than one, so take the last.
            "accept" => {
                headers.accept = Some(value);
                continue;
            }
            _ => continue,
        };
        if value.is_empty() || place.replace(value).is_some() {
            return Err(bad);
        }
    }
    // The exact host stops a web page that uses another name for this address.
    if headers.host != Some(address) || headers.origin.is_some() {
        return Err(bad);
    }
    if target != PATH {
        return Err(Status::NotFound);
    }
    if headers
        .protocol_version
        .is_some_and(|version| !is_supported_version(version))
    {
        return Err(bad);
    }
    let length = headers
        .content_length
        .map(|text| {
            if text.bytes().all(|c| c.is_ascii_digit()) {
                Ok(text.parse::<usize>().unwrap_or(usize::MAX))
            } else {
                Err(bad)
            }
        })
        .transpose()?;
    let kind = match method {
        "POST" => {
            let length = length.ok_or(Status::LengthRequired)?;
            if length > BODY_MAX {
                return Err(Status::TooLarge);
            }
            if !headers.content_type.is_some_and(is_json) {
                return Err(Status::UnsupportedType);
            }
            Kind::Post(length)
        }
        "GET" if length.is_some_and(|length| length > 0) => return Err(bad),
        "GET"
            if headers
                .accept
                .is_some_and(|accept| accept.contains(EVENT_TYPE)) =>
        {
            Kind::Events
        }
        _ => return Err(Status::MethodNotAllowed),
    };
    let authorization = headers.authorization.unwrap_or_default();
    if !authorization.bytes().all(|c| (b' '..127).contains(&c)) {
        return Err(bad);
    }
    Ok(Head {
        kind,
        authorization: authorization.to_owned(),
    })
}

/// One connection.
pub struct Connection {
    stream: TcpStream,
    buffer: Vec<u8>,
}

/// Why there is no request.
pub enum Refusal {
    /// The client is gone or too slow.
    Closed,
    Status(Status),
}

impl From<io::Error> for Refusal {
    fn from(_: io::Error) -> Self {
        Self::Closed
    }
}

impl From<Status> for Refusal {
    fn from(status: Status) -> Self {
        Self::Status(status)
    }
}

const END: &[u8] = b"\r\n\r\n";

impl Connection {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            buffer: Vec::new(),
        }
    }

    pub async fn head(&mut self, address: &str) -> Result<Head, Refusal> {
        timeout(IO_TIME, self.read_head(address))
            .await
            .unwrap_or(Err(Refusal::Closed))
    }

    async fn read_head(&mut self, address: &str) -> Result<Head, Refusal> {
        let mut checked = 0;
        loop {
            let limit = self.buffer.len().min(HEADER_MAX);
            if let Some(end) = self.buffer[checked..limit]
                .windows(END.len())
                .position(|part| part == END)
            {
                let end = checked + end;
                let head = parse(&self.buffer[..end], address)?;
                self.buffer.drain(..end + END.len());
                return Ok(head);
            }
            if limit == HEADER_MAX {
                return Err(Status::HeadersTooLarge.into());
            }
            checked = limit.saturating_sub(END.len() - 1);
            if self.stream.read_buf(&mut self.buffer).await? == 0 {
                return Err(Refusal::Closed);
            }
        }
    }

    pub async fn body(&mut self, length: usize) -> Result<Vec<u8>, Refusal> {
        let read = async {
            while self.buffer.len() < length {
                if self.stream.read_buf(&mut self.buffer).await? == 0 {
                    return Err(Refusal::Closed);
                }
            }
            Ok(())
        };
        timeout(IO_TIME, read)
            .await
            .unwrap_or(Err(Refusal::Closed))?;
        if self.buffer.len() > length {
            return Err(Status::BadRequest.into());
        }
        Ok(std::mem::take(&mut self.buffer))
    }

    async fn write(&mut self, parts: [&[u8]; 2]) -> io::Result<()> {
        let write = async {
            for part in parts {
                self.stream.write_all(part).await?;
            }
            Ok(())
        };
        timeout(IO_TIME, write)
            .await
            .unwrap_or(Err(io::ErrorKind::TimedOut.into()))
    }

    /// Send the answer and close the connection. An error means that the client is gone.
    pub async fn answer(mut self, status: Status, json: Option<Vec<u8>>) -> io::Result<()> {
        let (kind, body) = match json {
            Some(body) => (JSON_TYPE, body),
            None => (TEXT_TYPE, status.text().into_bytes()),
        };
        let content = if body.is_empty() {
            String::new()
        } else {
            format!("Content-Type: {kind}\r\n")
        };
        let head = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\n{content}{}Cache-Control: no-store\r\nConnection: close\r\n\r\n",
            status.line(),
            body.len(),
            status.header()
        );
        self.write([head.as_bytes(), &body]).await?;
        self.stream.shutdown().await?;
        // Input that nobody read makes the system drop the answer. So read it for a short time.
        let drain = async {
            let mut rest = [0; 4096];
            while matches!(self.stream.read(&mut rest).await, Ok(count) if count > 0) {}
        };
        let _ = timeout(LINGER, drain).await;
        Ok(())
    }

    /// Start an endless answer with events.
    pub async fn start_events(&mut self) -> io::Result<()> {
        let head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {EVENT_TYPE}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            Status::Ok.line()
        );
        self.write([head.as_bytes(), b""]).await
    }

    pub async fn event(&mut self, json: &str) -> io::Result<()> {
        let event = format!("event: message\ndata: {json}\n\n");
        self.write([event.as_bytes(), b""]).await
    }

    /// Wait until the client closes the connection.
    pub async fn closed(&mut self) {
        let mut rest = [0; 256];
        while matches!(self.stream.read(&mut rest).await, Ok(count) if count > 0) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "127.0.0.1:4000";

    fn post(more: &str) -> String {
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {ADDRESS}\r\nContent-Length: 2\r\nContent-Type: application/json{more}"
        )
    }

    fn status(text: &str) -> Status {
        parse(text.as_bytes(), ADDRESS).expect_err(text)
    }

    #[test]
    fn a_normal_request_passes() {
        let head = parse(
            post("; charset=UTF-8\r\nAuthorization:  Bearer x \r\nMCP-Protocol-Version: 2025-06-18\r\nX-A:")
                .as_bytes(),
            ADDRESS,
        )
        .unwrap();
        assert_eq!(head.kind, Kind::Post(2));
        assert_eq!(head.authorization, "Bearer x");
        let events =
            format!("GET /mcp HTTP/1.1\r\nHost: {ADDRESS}\r\nAccept: text/event-stream, */*");
        assert_eq!(
            parse(events.as_bytes(), ADDRESS).unwrap().kind,
            Kind::Events
        );
    }

    #[test]
    fn each_wrong_request_has_its_status() {
        use Status::*;
        for more in [
            "\r\nOrigin: http://example.com",
            "\r\nHost: 127.0.0.1:4000",
            "\r\nAuthorization: a\r\nauthorization: b",
            "\r\nAuthorization:",
            "\r\nAuthorization: a\r\n b",
            "\r\nTransfer-Encoding: chunked",
            "\r\nTrailer: x",
            "\r\nExpect: 100-continue",
            "\r\nUpgrade: h2c",
            "\r\nMCP-Protocol-Version: 2020-01-01",
            "\r\nno colon",
            "\r\nBad Name: x",
            "\r\nX: a\nb: c",
            "\r\nAuthorization: \u{e9}",
        ] {
            assert_eq!(status(&post(more)), BadRequest, "{more:?}");
        }
        for (from, to, expected) in [
            ("HTTP/1.1", "HTTP/1.0", BadRequest),
            ("127.0.0.1:4000", "localhost:4000", BadRequest),
            ("/mcp", "/", NotFound),
            ("/mcp", "/mcp?x", NotFound),
            ("POST", "PUT", MethodNotAllowed),
            ("Content-Length: 2\r\n", "", LengthRequired),
            ("Content-Length: 2", "Content-Length: -2", BadRequest),
            ("Content-Length: 2", "Content-Length: +2", BadRequest),
            ("Content-Length: 2", "Content-Length: 16777217", TooLarge),
            (
                "Content-Length: 2",
                "Content-Length: 99999999999999999999999",
                TooLarge,
            ),
            ("application/json", "text/plain", UnsupportedType),
            (
                "application/json",
                "application/json; charset=latin1",
                UnsupportedType,
            ),
        ] {
            assert_eq!(status(&post("").replace(from, to)), expected, "{to}");
        }
        let get = format!("GET /mcp HTTP/1.1\r\nHost: {ADDRESS}");
        assert_eq!(status(&get), MethodNotAllowed);
        assert_eq!(status(&format!("{get}\r\nContent-Length: 1")), BadRequest);
        assert_eq!(status(""), BadRequest);
        assert_eq!(status(&format!("\r\n{}", post(""))), BadRequest);
    }

    #[test]
    fn the_error_names_the_body_limit() {
        assert_eq!(
            Status::TooLarge.text(),
            "The request body is larger than the limit of 16 MiB."
        );
    }
}
