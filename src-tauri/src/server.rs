use serde::{Serialize, Deserialize};
use std::time::Duration;
use tokio::{net::{lookup_host, UdpSocket}, time::timeout};

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Server {
    query_type: String,
    host: String,
    port: u16,
    url: String,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    online: bool,
    players: u32,
    max_players: u32,
}

const QUERY: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\0";
const WAIT: Duration = Duration::from_millis(2500);

fn challenge(bytes: &[u8]) -> Option<&[u8]> {
    bytes.strip_prefix(b"\xff\xff\xff\xffA")?.get(..4)
}

fn parse(bytes: &[u8]) -> Option<Status> {
    // 프로토콜 바이트 뒤의 서버명, 맵, 폴더, 게임명은 널 문자로 끝난다.
    let mut tail = bytes.strip_prefix(b"\xff\xff\xff\xffI")?.get(1..)?;
    for _ in 0..4 {
        tail = tail.get(tail.iter().position(|b| *b == 0)? + 1..)?;
    }
    Some(Status { online: true, players: *tail.get(2)? as u32, max_players: *tail.get(3)? as u32 })
}

async fn a2s(server: &Server) -> Option<Status> {
    let addr = lookup_host((server.host.as_str(), server.port)).await.ok()?.next()?;
    let socket = UdpSocket::bind(if addr.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await.ok()?;
    socket.connect(addr).await.ok()?;
    let mut buf = [0; 4096];
    socket.send(QUERY).await.ok()?;
    let mut n = socket.recv(&mut buf).await.ok()?;
    if let Some(token) = challenge(&buf[..n]) {
        socket.send(&[QUERY, token].concat()).await.ok()?;
        n = socket.recv(&mut buf).await.ok()?;
    }
    parse(&buf[..n])
}

async fn query(server: &Server) -> Option<Status> {
    match server.query_type.as_str() {
        "a2s" if server.port > 0 => a2s(server).await,
        "http" => {
            let (scheme, _) = server.url.split_once("://")?;
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return None;
            }
            let url = reqwest::Url::parse(&server.url).ok()?;
            reqwest::Client::new().get(url).timeout(WAIT)
                .header(reqwest::header::USER_AGENT, "NindoranPalworldLauncher/1.0")
                .send().await.ok()?.error_for_status().ok()?.json().await.ok()
        }
        _ => None,
    }
}

pub async fn status(server: Server) -> Status {
    timeout(WAIT, query(&server)).await.ok().flatten().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_and_truncated_packets() {
        let data = b"\xff\xff\xff\xffI\x11Server\0Map\0Folder\0Palworld\0\x23\x12\x06\x0c";
        assert_eq!(parse(data), Some(Status { online:true, players:6, max_players:12 }));
        for i in 0..data.len() { assert!(parse(&data[..i]).is_none()); }
    }
    #[test]
    fn challenge_token() {
        let data = b"\xff\xff\xff\xffA\x00\x01\x02\xff";
        assert_eq!(challenge(data), Some(&data[5..]));
        assert!(challenge(&data[..8]).is_none());
        assert!(parse(data).is_none());
    }
}
