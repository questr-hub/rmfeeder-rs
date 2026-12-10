use reqwest::blocking::Client;
use url::Url;
use std::error::Error;

use crate::USER_AGENT;

pub fn normalize_url(input: &str) -> Result<String, Box<dyn Error>> {
    let parsed = Url::parse(input)?;
    Ok(parsed.into())
}

pub fn fetch_html(url: &str) -> Result<String, reqwest::Error> {
    let client = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let res = client.get(url).send()?.error_for_status()?;
    let bytes = res.bytes()?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        if let Ok(mut child) = std::process::Command::new("gzip")
            .arg("-dc")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = std::io::Write::write_all(&mut stdin, &bytes);
            }
            if let Ok(output) = child.wait_with_output()
                && output.status.success()
            {
                return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
            }
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::normalize_url;

    #[test]
    fn normalize_url_accepts_valid_http_urls() {
        let normalized = normalize_url("https://example.com/path?q=1").expect("valid URL");
        assert_eq!(normalized, "https://example.com/path?q=1");
    }

    #[test]
    fn normalize_url_rejects_invalid_urls() {
        assert!(normalize_url("not a url").is_err());
    }
}
