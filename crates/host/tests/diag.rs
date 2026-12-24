//! Temporary: where Windows loses a connection's answer

use host::web::Web;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn bare(l: TcpListener, dup: bool) {
    for s in l.incoming() {
        std::thread::spawn(move || {
            let r = (|| -> std::io::Result<()> {
                let mut s = s?;
                let mut w = if dup { Some(s.try_clone()?) } else { None };
                let mut got = Vec::new();
                let mut b = [0u8; 4096];
                while !got.ends_with(b"\r\n\r\n") {
                    let n = s.read(&mut b)?;
                    if n == 0 {
                        return Err(std::io::Error::other(format!("eof after {}", got.len())));
                    }
                    got.extend_from_slice(&b[..n]);
                }
                let out =
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno";
                match &mut w {
                    Some(w) => w.write_all(out),
                    None => s.write_all(out),
                }
            })();
            if let Err(e) = r {
                println!("    server: {e}");
            }
        });
    }
}

fn ask(port: u16, whole: bool) -> Result<(), String> {
    let t = Instant::now();
    let at = |what: &str, n: usize, e: std::io::Error| {
        format!(
            "{what}: {:?} after {n} bytes, {:?}",
            e.raw_os_error(),
            t.elapsed()
        )
    };
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| at("connect", 0, e))?;
    let (path, none) = ("/", "");
    if whole {
        let r = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        s.write_all(r.as_bytes()).map_err(|e| at("write", 0, e))?;
    } else {
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{none}Connection: close\r\n\r\n"
        )
        .map_err(|e| at("write", 0, e))?;
    }
    let mut out = Vec::new();
    s.read_to_end(&mut out)
        .map_err(|e| at("read", out.len(), e))?;
    Ok(())
}

#[test]
fn diag() {
    for (server, wait, whole) in [
        ("ours", 0, false),
        ("ours", 500, false),
        ("ours", 0, true),
        ("bare", 0, false),
        ("bare", 0, true),
        ("bare dup", 0, false),
        ("bare dup", 500, false),
    ] {
        let mut lost = Vec::new();
        for round in 0..25 {
            let (l, port) = host::web::listen("127.0.0.1:0").unwrap();
            if server == "ours" {
                let (msgs, _inbox) = mpsc::channel();
                let web = Web::new(std::env::temp_dir(), "k".into(), port, msgs);
                std::thread::spawn(move || web.serve(l));
            } else {
                std::thread::spawn(move || bare(l, server == "bare dup"));
            }
            std::thread::sleep(Duration::from_millis(wait));
            std::thread::scope(|s| {
                let c: Vec<_> = (0..4)
                    .map(|_| {
                        s.spawn(|| {
                            (0..5)
                                .filter_map(|i| ask(port, whole).err().map(|e| (i, e)))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                for (n, c) in c.into_iter().enumerate() {
                    lost.extend(
                        c.join()
                            .unwrap()
                            .into_iter()
                            .map(|(i, e)| format!("round {round} client {n} request {i}: {e}")),
                    );
                }
            });
        }
        println!(
            "DIAG {server}, wait {wait} ms, whole {whole}: {} of 500 lost",
            lost.len()
        );
        for l in lost.iter().take(12) {
            println!("DIAG    {l}");
        }
    }
    panic!("diagnostics only");
}
