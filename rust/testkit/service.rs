//! A stand-in service that gives the same answer to every request. Shared by the tests of every crate: `#[path = "../../testkit/service.rs"] mod service;`
use std::io::{Read, Write};
/// Its address.
pub fn always(body: String) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming() {
        let (mut s, mut b) = (s.unwrap(), [0u8; 4096]);
        if s.read(&mut b).is_err() { continue }      // the asker hung up
        s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).ok();      // it may hang up here too: its test sees that, not this thread
    });
    at
}
