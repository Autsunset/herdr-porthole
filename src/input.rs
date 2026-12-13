use crate::Result;
use std::net::Ipv6Addr;

pub fn page(raw: &str) -> Result<url::Url> {
    if raw.len() > 8192 || raw.contains(['\\', ' ']) || raw.chars().any(char::is_control) {
        return Err("无效地址或地址过长".into());
    }
    let authority = raw.split_once("://").ok_or("需要完整 HTTP(S) 地址")?.1;
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return Err("缺少主机、端口无效或地址中含有凭据".into());
    }
    let parsed = url::Url::parse(raw)?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.port() == Some(0) {
        return Err("仅支持 HTTP(S) 和有效端口".into());
    }
    Ok(parsed)
}

pub fn destination(raw: &str) -> Result<String> {
    let raw = raw.strip_prefix("ssh://").unwrap_or(raw);
    let (user, host_port) = raw.split_once('@').unwrap_or(("", raw));
    let valid = |value: &str| {
        !value.is_empty()
            && !value.starts_with('-')
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    };
    if raw.len() > 512 || raw.contains('@') && !valid(user) {
        return Err("无效的 SSH 用户".into());
    }
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (address, tail) = bracketed.split_once(']').ok_or("无效的 IPv6 地址")?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':').ok_or("无效的 SSH 端口")?)
        };
        (address.parse::<Ipv6Addr>()?.to_string(), port)
    } else if let Ok(ipv6) = host_port.parse::<Ipv6Addr>() {
        (ipv6.to_string(), None)
    } else {
        let (name, port) = host_port
            .split_once(':')
            .map_or((host_port, None), |(name, port)| (name, Some(port)));
        if !valid(name) {
            return Err("无效的 SSH 主机或别名".into());
        }
        (name.to_string(), port)
    };
    let user = if user.is_empty() {
        String::new()
    } else {
        format!("-l {user} ")
    };
    let port = match port {
        Some(value)
            if value.bytes().all(|byte| byte.is_ascii_digit()) && value.parse::<u16>()? > 0 =>
        {
            format!("-p {value} ")
        }
        Some(_) => return Err("无效的 SSH 端口".into()),
        None => String::new(),
    };
    Ok(format!("{user}{port}-- {host}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_origin_and_suffix() {
        for raw in [
            "http://localhost:3000/docs?a=b%2Fc#heading",
            "http://127.0.0.1:8080/?#",
            "https://[::1]:8443/",
            "http://192.168.1.100:8000/",
        ] {
            assert_eq!(page(raw).unwrap().as_str(), raw);
        }
        let parsed = page("https://例子.test/舷窗?lang=zh#intro").unwrap();
        assert!(parsed.host_str().unwrap().starts_with("xn--"));
        assert_eq!(parsed.fragment(), Some("intro"));
    }

    #[test]
    fn rejects_ambiguous_navigation() {
        for raw in [
            "file:///a",
            "http:///host",
            "http://bad:0",
            "http://user:pw@host",
            "http://a\\b",
            "http://a\nb",
        ] {
            assert!(page(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn accepts_machine_targets() {
        assert_eq!(destination("work-alias").unwrap(), "-- work-alias");
        assert_eq!(
            destination("ssh://me@work:22").unwrap(),
            "-l me -p 22 -- work"
        );
        assert_eq!(
            destination("me@[::1]:2222").unwrap(),
            "-l me -p 2222 -- ::1"
        );
    }

    #[test]
    fn rejects_untrusted_targets() {
        for raw in [
            "-L",
            "host -D 80",
            "a@@b",
            "@host",
            "alias:65536",
            "name:0",
            "host/other",
            "a\"b",
            "foo\nbar",
        ] {
            assert!(destination(raw).is_err(), "{raw}");
        }
    }
}
