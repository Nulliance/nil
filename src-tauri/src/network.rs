//! Shared HTTP helpers for private diagnostics and bounded, non-streaming replies.

use anyhow::{anyhow, Result};
use bytes::Bytes;
use futures::{Stream, StreamExt};

/// Connection errors should identify the service, never a complete URL, which
/// can contain credentials in its path, query or user information.
pub(crate) fn endpoint(raw: &str) -> String {
    reqwest::Url::parse(raw)
        .ok()
        .filter(|url| matches!(url.scheme(), "https" | "http"))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| "the configured endpoint".into())
}

pub(crate) async fn bounded_text(
    response: reqwest::Response,
    max: usize,
    label: &str,
) -> Result<String> {
    let declared = response.content_length();
    collect_text(response.bytes_stream(), declared, max, label).await
}

async fn collect_text(
    mut chunks: impl Stream<Item = reqwest::Result<Bytes>> + Unpin,
    declared: Option<u64>,
    max: usize,
    label: &str,
) -> Result<String> {
    let too_large = || anyhow!("{label} is larger than the {max} byte limit.");
    if declared.is_some_and(|len| len > max as u64) {
        return Err(too_large());
    }
    // Check *before* appending, including when there is no Content-Length.
    let mut data = Vec::with_capacity(declared.unwrap_or(0).min(64 * 1024) as usize);
    while let Some(part) = chunks.next().await {
        let bytes = part.map_err(reqwest::Error::without_url)?;
        if bytes.len() > max - data.len() {
            return Err(too_large());
        }
        data.extend_from_slice(&bytes);
    }
    // Preserve the old lossy decoding for non-UTF-8 pages. On the common
    // valid UTF-8 path, move the buffer into the String without copying it.
    Ok(String::from_utf8(data)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_service_origin_appears_in_endpoint_labels() {
        assert_eq!(
            endpoint("https://sample@example.org:9443/v1/notes?folder=work#today"),
            "https://example.org:9443"
        );
        assert_eq!(
            endpoint("http://localhost:11434/api"),
            "http://localhost:11434"
        );
        assert_eq!(endpoint("unconfigured"), "the configured endpoint");
    }

    #[tokio::test]
    async fn plain_text_respects_the_limit_before_growing_the_buffer() {
        let samples = ["café".as_bytes().split_at(4), (&b"hi"[..], &b"\xff"[..])];
        for (left, right) in samples {
            let chunks = || futures::stream::iter([Ok(Bytes::from(left)), Ok(Bytes::from(right))]);
            let expected = [left, right].concat();
            let len = expected.len();
            let actual = collect_text(chunks(), None, len, "Response").await.unwrap();
            assert_eq!(actual, String::from_utf8_lossy(&expected));
            for size in [Some(len as u64), None] {
                let err = collect_text(chunks(), size, len - 1, "Response")
                    .await
                    .unwrap_err();
                assert_eq!(
                    err.to_string(),
                    format!("Response is larger than the {} byte limit.", len - 1)
                );
            }
        }
    }
}
