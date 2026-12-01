//! A one-request HTTP server: enough to see what the clients send
//! and how they read what comes back, without the network.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

/// What the server received.
pub struct Seen {
    pub request_line: String,
    pub headers: Vec<(String, String)>,
    pub body: serde_json::Value,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Answers one request with `status` and `body`; returns the base
/// URL and what was asked.
pub fn serve_once(status: u16, body: &str) -> (String, JoinHandle<Seen>) {
    let (base, handle) = serve(vec![(status, body)]);
    (
        base,
        std::thread::spawn(move || handle.join().unwrap().remove(0)),
    )
}

/// Answers one request per reply, in order; returns the base URL and
/// what each request was.
pub fn serve(replies: Vec<(u16, &str)>) -> (String, JoinHandle<Vec<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let replies: Vec<(u16, String)> = replies
        .into_iter()
        .map(|(s, b)| (s, b.to_owned()))
        .collect();
    let handle = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|(status, body)| answer(&listener, status, &body))
            .collect()
    });
    (base, handle)
}

fn answer(listener: &TcpListener, status: u16, body: &str) -> Seen {
    let (stream, _) = listener.accept().unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let len: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, v)| v.parse().unwrap());
    let mut raw = vec![0u8; len];
    reader.read_exact(&mut raw).unwrap();
    let mut stream = stream;
    write!(
            stream,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    stream.flush().unwrap();
    Seen {
        request_line: request_line.trim_end().to_owned(),
        headers,
        body: serde_json::from_slice(&raw).unwrap_or(serde_json::Value::Null),
    }
}
