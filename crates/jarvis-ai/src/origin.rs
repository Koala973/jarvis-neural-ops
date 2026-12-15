//! Shared by AI and voice so credential checks use the exact transport authority.
#[derive(PartialEq, Eq)]
pub(crate) struct Origin {
    pub host: String,
    pub port: u16,
    pub secure: bool,
}

impl Origin {
    pub fn parse(base: &str) -> Result<(Self, &str, &str), &'static str> {
        let invalid = || "请填写有效的 http:// 或 https:// API 地址";
        let base = base.trim();
        if base.contains(['#', '\\']) || base.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(invalid());
        }
        let (scheme, rest) = base.split_once("://").ok_or_else(invalid)?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return Err(invalid()),
        };
        let (rest, query) = rest.split_at(rest.find('?').unwrap_or(rest.len()));
        let (authority, prefix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, suffix) = if authority.starts_with('[') {
            let (ip, suffix) = authority.split_at(authority.find(']').ok_or_else(invalid)? + 1);
            let ip = ip[1..ip.len() - 1]
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| invalid())?;
            (format!("[{ip}]"), suffix)
        } else {
            let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            {
                return Err(invalid());
            }
            (host.to_ascii_lowercase(), suffix)
        };
        let port = if suffix.is_empty() {
            if secure {
                443
            } else {
                80
            }
        } else {
            suffix
                .strip_prefix(':')
                .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|&p| p > 0)
                .ok_or_else(invalid)?
        };

        let origin = Self { host, port, secure };
        if !secure && !origin.local() {
            return Err("非本机 API 地址必须使用 https://");
        }
        Ok((origin, prefix, query))
    }

    pub fn local(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
    }
}

pub(crate) fn same_origin(a: &str, b: &str) -> bool {
    matches!((Origin::parse(a), Origin::parse(b)), (Ok((left, ..)), Ok((right, ..))) if left == right)
}
