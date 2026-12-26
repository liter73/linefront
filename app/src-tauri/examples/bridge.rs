//! Окно в обычном браузере, для разработки и проверок: раздаёт собранные страницы и отвечает на
//! те же просьбы, что и программа, но по HTTP.
//!
//! cargo run -p linefront-app --example bridge -- <папка страниц> <папка миров> [порт]

use linefront_app::desk::{Desk, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut next = |what: &str| args.next().unwrap_or_else(|| panic!("не указано: {what}"));
    let pages = PathBuf::from(next("папка страниц"));
    let desk = Arc::new(Desk::new(next("папка миров").into()));
    let port = args.next().map_or(0, |port| port.parse().expect("порт"));
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("порт занят");
    // Проверки читают эту строку, чтобы узнать адрес.
    println!("http://{}/", listener.local_addr().expect("адрес"));
    for stream in listener.incoming().flatten() {
        let (pages, desk) = (pages.clone(), Arc::clone(&desk));
        std::thread::spawn(move || {
            // Браузер вправе оборвать соединение, это не ошибка.
            let _ = serve(&stream, &pages, &desk);
        });
    }
}

fn serve(stream: &TcpStream, pages: &Path, desk: &Desk) -> std::io::Result<()> {
    let mut input = BufReader::new(stream);
    loop {
        let mut head = String::new();
        if input.read_line(&mut head)? == 0 {
            return Ok(());
        }
        let mut length = 0;
        loop {
            let mut line = String::new();
            input.read_line(&mut line)?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                break;
            };
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        input.read_exact(&mut body)?;
        let target = head.split(' ').nth(1).unwrap_or("/");
        let (status, kind, answer) = if target == "/ask" {
            let request = serde_json::from_slice::<Request>(&body).map_err(|e| e.to_string());
            match request.and_then(|r| desk.answer(r).map_err(|e| e.to_string())) {
                Ok(bytes) => ("200 OK", "application/octet-stream", bytes),
                Err(text) => (
                    "422 Refused",
                    "text/plain; charset=utf-8",
                    text.into_bytes(),
                ),
            }
        } else {
            page(pages, target)
        };
        let mut output = stream;
        write!(
            output,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\n\r\n",
            answer.len()
        )?;
        output.write_all(&answer)?;
    }
}

fn page(pages: &Path, target: &str) -> (&'static str, &'static str, Vec<u8>) {
    let path = target.split('?').next().unwrap_or_default();
    let path = Path::new(path.trim_start_matches('/'));
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    let path = if path.as_os_str().is_empty() {
        Path::new("index.html")
    } else {
        path
    };
    let kind = match path.extension().and_then(|end| end.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    match std::fs::read(pages.join(path)) {
        Ok(bytes) if inside => ("200 OK", kind, bytes),
        _ => ("404 Not Found", "text/plain", Vec::new()),
    }
}
