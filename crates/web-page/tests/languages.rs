//! The web page in the language of the unit. A program of its own, because the language is one for the whole program.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{atomic::AtomicBool, Arc};
use velo_core::lang::{self, LANGUAGES};
use web_page::{serve, Hub};

#[test]
fn the_page_gets_the_language_of_the_unit_and_tools_get_english() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || serve(l, "123456", Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)), || {}));
    let ask = |request: &str| {
        let mut s = TcpStream::connect(at).unwrap();
        s.write_all(format!("{request} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        t.split_once("\r\n\r\n").unwrap().1.to_string()
    };
    assert_eq!(ask("GET /123456/language"), "{\"code\":\"en\",\"texts\":[]}");
    for (n, code) in LANGUAGES.iter().enumerate().skip(1) {
        lang::speak(n as u8);
        let t = ask("GET /123456/language");
        assert!(t.starts_with(&format!("{{\"code\":\"{code}\",\"texts\":[[\"")) && t.ends_with("\"]]}"), "{t:.90}");
        assert_eq!(t.matches("\"],[\"").count() + 1, lang::all().count());
        for (english, other) in [("Maps", lang::tr("Maps")), ("No answer from the unit.", lang::tr("No answer from the unit."))] {
            assert!(english != other && t.contains(&format!("[\"{english}\",\"{other}\"]")), "{other}");
        }
        // A quotation mark in a text does not end it.
        assert!(t.contains("[\"No region is called \\\"{}\\\". "));
        // The page looks up what the unit answers; the tools on a computer read it as it is.
        assert_eq!(ask("POST /123456/find?%20"), "type a name first");
        assert!(ask("GET /123456/words").contains("\"Speed\""));
    }
}
