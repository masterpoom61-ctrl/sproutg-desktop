use crate::V;
use reqwest::{Client, Proxy, Url};
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

static SLOTS: Semaphore = Semaphore::const_new(4);
const BAD: &str = "Проверьте адрес, порт и авторизацию";
const TIMEOUT: &str = "Таймаут 8 с";

fn endpoint(raw: &str) -> Result<Url, &'static str> {
    let line = raw.trim();
    if line.is_empty() || line.len() > 4096 || line.contains(['\n', '\r']) {
        return Err(BAD);
    }
    // O1 stores SOCKS5 as host:port:user:password. Parse the host and
    // port before treating @ inside a password as a URL delimiter.
    fn split_host(v: &str) -> Option<(&str, &str)> {
        if v.starts_with('[') {
            v.split_once("]:").map(|(h, r)| (&v[..h.len() + 1], r))
        } else {
            v.split_once(':')
        }
    }
    let (proto, body) = line
        .split_once("://")
        .filter(|(p, _)| !p.contains(':'))
        .unwrap_or(("", line));
    let host_port = split_host(body);
    let scheme = if proto.is_empty() {
        if host_port.is_some_and(|(_, tail)| tail.splitn(3, ':').count() == 3) {
            "socks5h"
        } else {
            "http"
        }
    } else {
        match proto.to_ascii_lowercase().as_str() {
            "http" => "http",
            "https" => "https",
            "socks" | "socks5" | "socks5h" => "socks5h",
            "socks4" | "socks4a" => "socks4a",
            _ => return Err("Неизвестный протокол"),
        }
    };
    if let Some((host, rest)) = host_port {
        if let Some((port, auth)) = rest.split_once(':') {
            if port.parse::<u16>().is_ok() {
                let (user, pass) = auth.split_once(':').ok_or(BAD)?;
                return credentials(scheme, &format!("{host}:{port}"), Some((user, pass)));
            }
        }
    }
    let (addr, auth) = if let Some((auth, host)) = body.rsplit_once('@') {
        (host, Some(auth.split_once(':').ok_or(BAD)?))
    } else if !body.starts_with('[') {
        let chunks: Vec<_> = body.split(':').collect();
        if let [user, pass, host, port] = chunks.as_slice() {
            return credentials(scheme, &format!("{host}:{port}"), Some((user, pass)));
        }
        (body, None)
    } else {
        (body, None)
    };
    credentials(scheme, addr, auth)
}
fn credentials(scheme: &str, addr: &str, auth: Option<(&str, &str)>) -> Result<Url, &'static str> {
    let port = addr
        .trim_end_matches('/')
        .rsplit_once(':')
        .ok_or(BAD)?
        .1
        .parse::<u16>()
        .map_err(|_| BAD)?;
    let mut url = Url::parse(&format!("{scheme}://{addr}")).map_err(|_| BAD)?;
    if port == 0
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(BAD);
    }
    if let Some((user, pass)) = auth {
        if user.is_empty() || pass.is_empty() || scheme == "socks4a" {
            return Err(BAD);
        }
        url.set_username(user).map_err(|_| BAD)?;
        url.set_password(Some(pass)).map_err(|_| BAD)?;
    }
    Ok(url)
}

async fn probe(raw: &str, destination: &str) -> Result<(), &'static str> {
    let proxy = Proxy::all(endpoint(raw)?).map_err(|_| BAD)?;
    let client = Client::builder()
        .no_proxy()
        .proxy(proxy)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Ошибка инициализации TLS")?;
    let response = client.get(destination).send().await.map_err(|e| {
        if e.is_timeout() {
            TIMEOUT
        } else {
            let mut cause = std::error::Error::source(&e);
            while let Some(c) = cause {
                let msg = c.to_string().to_ascii_lowercase();
                if msg.contains("auth") || msg.contains("407") {
                    return "Отказ авторизации";
                }
                if msg.contains("certificate") {
                    return "Ошибка сертификата HTTPS";
                }
                cause = c.source();
            }
            "Ошибка соединения через прокси"
        }
    })?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        407 => Err("Отказ авторизации"),
        _ => Err("Ошибка ответа HTTPS"),
    }
}
pub async fn check(raw: &str) -> V {
    let Ok(_permit) = SLOTS.acquire().await else {
        return V::Null;
    };
    let start = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        probe(raw, "https://www.gstatic.com/generate_204"),
    )
    .await
    .unwrap_or(Err(TIMEOUT));
    json!({"ok":result.is_ok(),"ms":start.elapsed().as_millis(),"message":result.err().unwrap_or("HTTPS доступен")})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn o1_credentials_use_socks5() {
        let proxy = endpoint("127.0.0.1:1080:user:pass@word:more").unwrap();
        assert_eq!(proxy.scheme(), "socks5h");
        assert!(endpoint("127.0.0.1:0:bad:100").is_err());
        assert_eq!(
            endpoint("socks5://host:1080:user:pass").unwrap().scheme(),
            "socks5h"
        );
        assert_eq!(proxy.username(), "user");
        assert_eq!(proxy.password(), Some("pass%40word%3Amore"));
        assert_eq!(
            endpoint("http://host:8080:user:pass").unwrap().scheme(),
            "http"
        );
    }
    #[tokio::test]
    async fn authenticated_socks5_tunnel() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("{}:user:pass@word:more", server.local_addr().unwrap());
        let proxy_thread = std::thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let read = |s: &mut std::net::TcpStream, n: usize| {
                let mut data = vec![0; n];
                s.read_exact(&mut data).unwrap();
                data
            };
            let hello = read(&mut socket, 2);
            assert_eq!(hello[0], 5);
            assert!(read(&mut socket, hello[1] as usize).contains(&2));
            socket.write_all(&[5, 2]).unwrap();
            let auth = read(&mut socket, 2);
            assert_eq!(auth[0], 1);
            assert!(read(&mut socket, auth[1] as usize) == b"user");
            let size = read(&mut socket, 1)[0];
            assert!(read(&mut socket, size as usize) == b"pass@word:more");
            socket.write_all(&[1, 0]).unwrap();
            assert_eq!(read(&mut socket, 4), [5, 1, 0, 3]);
            let len = read(&mut socket, 1)[0];
            assert!(read(&mut socket, len as usize) == b"example.org");
            assert_eq!(read(&mut socket, 2), 443u16.to_be_bytes());
            socket
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                .unwrap();
            // TLS ClientHello, no connection to an external server.
            assert_eq!(read(&mut socket, 1)[0], 22);
        });
        assert!(probe(&proxy, "https://example.org/").await.is_err());
        proxy_thread.join().unwrap();
    }
    #[test]
    fn supported_formats() {
        for value in [
            "example.org:8080:u:p",
            "u:p:example.org:8080",
            "http://u:p@example.org:8080",
            "socks5://u:p@example.org:8080",
        ] {
            let url = endpoint(value).unwrap();
            assert_eq!(url.username(), "u");
            assert_eq!(url.password(), Some("p"));
            assert_eq!(url.port(), Some(8080));
        }
        assert!(endpoint("ftp://proxy:80").is_err());
        assert!(endpoint("host:0").is_err());
        assert_eq!(endpoint("[::1]:8080").unwrap().port(), Some(8080));
    }
    #[tokio::test]
    async fn port_open_is_not_https() {
        use std::io::{Read, Write};
        for code in [407, 200] {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("user:password@{}", server.local_addr().unwrap());
            let task = std::thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut buf = [0; 4096];
                let size = socket.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..size]).to_ascii_lowercase();
                assert!(req.starts_with("connect example.org:443 "));
                assert!(req.contains("proxy-authorization: basic "));
                write!(socket, "HTTP/1.1 {code} Proxy\r\n\r\n").unwrap();
            });
            assert!(probe(&url, "https://example.org/").await.is_err());
            task.join().unwrap();
        }
    }
}
