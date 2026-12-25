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
    let (protocol, body) = line.split_once("://").unwrap_or(("http", line));
    let scheme = match protocol.to_ascii_lowercase().as_str() {
        "http" => "http",
        "https" => "https",
        "socks" | "socks5" | "socks5h" => "socks5h",
        "socks4" | "socks4a" => "socks4a",
        _ => return Err("Неизвестный протокол"),
    };
    let (addr, auth) = if let Some((auth, host)) = body.rsplit_once('@') {
        (host, Some(auth.split_once(':').ok_or(BAD)?))
    } else if body.starts_with('[') {
        (body, None)
    } else {
        let parts: Vec<_> = body.split(':').collect();
        match parts.as_slice() {
            [host, port, user, pass] if port.parse::<u16>().is_ok() => {
                return credentials(scheme, &format!("{host}:{port}"), Some((user, pass)))
            }
            [user, pass, host, port] => {
                return credentials(scheme, &format!("{host}:{port}"), Some((user, pass)))
            }
            _ => (body, None),
        }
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
