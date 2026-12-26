//! AWS Signature Version 4 in the `Authorization` header, as every S3-compatible storage takes it.
//! <https://docs.aws.amazon.com/AmazonS3/latest/developerguide/sig-v4-header-based-auth.html>

use fotela_protocol::Timestamp;
use ring::hmac;

use super::hex;

/// What is signed of a request, beside its time. The path and the query are signed as they are
/// sent, so they come here encoded ([`encode`], [`query`]).
pub(super) struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    /// Every header that is signed, `host` among them, by names in small letters, sorted.
    pub headers: &'a [(&'a str, String)],
    /// The SHA-256 of the body.
    pub body: &'a str,
}

/// The time as `x-amz-date` gives it: `20130524T000000Z`.
pub(super) fn stamp(now: Timestamp) -> String {
    now.to_string().replace(['-', ':'], "")
}

/// The value of `Authorization`. `stamp` is the one sent as `x-amz-date`.
pub(super) fn authorization(request: &Request, region: &str, key_id: &str, secret: &str, stamp: &str) -> String {
    let names: Vec<_> = request.headers.iter().map(|(name, _)| *name).collect();
    let names = names.join(";");
    let headers: String = request
        .headers
        .iter()
        .map(|(name, value)| format!("{name}:{}\n", value.trim()))
        .collect();
    let Request {
        method,
        path,
        query,
        body,
        ..
    } = request;
    let canonical = format!("{method}\n{path}\n{query}\n{headers}\n{names}\n{body}");

    let day = &stamp[..8];
    let scope = format!("{day}/{region}/s3/aws4_request");
    let canonical = hex(ring::digest::digest(&ring::digest::SHA256, canonical.as_bytes()).as_ref());
    let text = format!("AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{canonical}");

    let mac = |key: &[u8], text: &str| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes());
    let start = zeroize::Zeroizing::new(format!("AWS4{secret}"));
    let key = [region, "s3", "aws4_request"]
        .iter()
        .fold(mac(start.as_bytes(), day), |key, text| mac(key.as_ref(), text));
    let signature = hex(mac(key.as_ref(), &text).as_ref());
    format!("AWS4-HMAC-SHA256 Credential={key_id}/{scope},SignedHeaders={names},Signature={signature}")
}

/// Percent-encodes what is not a letter, a digit or one of `-._~`, and `/` unless `keep_slash`.
pub(super) fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte.into()),
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A query as it is signed: encoded and sorted.
pub(super) fn query(parameters: &[(&str, &str)]) -> String {
    let mut parts: Vec<_> = parameters
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name, false), encode(value, false)))
        .collect();
    parts.sort();
    parts.join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const WELCOME: &str = "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072";

    /// The four examples of Amazon's page (above), with the key, the bucket and the moment it gives.
    #[test]
    fn the_signatures_are_those_of_amazons_published_examples() {
        let examples = [
            (
                ("GET", encode("/test.txt", true), String::new(), EMPTY),
                vec![("range", "bytes=0-9")],
                "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41",
            ),
            (
                ("PUT", encode("/test$file.text", true), String::new(), WELCOME),
                vec![
                    ("date", "Fri, 24 May 2013 00:00:00 GMT"),
                    ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
                ],
                "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd",
            ),
            (
                ("GET", "/".into(), query(&[("lifecycle", "")]), EMPTY),
                vec![],
                "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
            ),
            (
                ("GET", "/".into(), query(&[("prefix", "J"), ("max-keys", "2")]), EMPTY),
                vec![],
                "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
            ),
        ];
        let stamp = stamp(Timestamp::parse("2013-05-24T00:00:00Z").unwrap());
        assert_eq!(stamp, "20130524T000000Z");
        for ((method, path, query, body), more, signature) in examples {
            let mut headers = vec![
                ("host", "examplebucket.s3.amazonaws.com".to_owned()),
                ("x-amz-content-sha256", body.to_owned()),
                ("x-amz-date", stamp.clone()),
            ];
            headers.extend(more.into_iter().map(|(name, value)| (name, value.to_owned())));
            headers.sort();
            let request = Request {
                method,
                path: &path,
                query: &query,
                headers: &headers,
                body,
            };
            let secret = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
            let line = authorization(&request, "us-east-1", "AKIAIOSFODNN7EXAMPLE", secret, &stamp);
            let names: Vec<_> = headers.iter().map(|h| h.0).collect();
            let expected = format!(
                "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders={},Signature={signature}",
                names.join(";")
            );
            assert_eq!(line, expected, "{method} {path}?{query}");
        }
    }

    #[test]
    fn what_is_not_plain_is_encoded_and_a_query_is_sorted() {
        assert_eq!(encode("a b/ü~+", true), "a%20b/%C3%BC~%2B");
        assert_eq!(encode("a/b=", false), "a%2Fb%3D");
        assert_eq!(query(&[("uploads", ""), ("a-b", "1 2")]), "a-b=1%202&uploads=");
    }
}
