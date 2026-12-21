//! Native HEAD, conditional PUT and time-limited GET only.
use super::*;
use ring::{digest, hmac};
use std::{collections::BTreeMap, fmt::Write};
use url::Url;
pub(super) type Headers = BTreeMap<String, String>;
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}
pub(super) fn sha(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}
fn mac(algorithm: hmac::Algorithm, key: &[u8], data: &str) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(algorithm, key), data.as_bytes())
}
fn encode(v: &str) -> String {
    let mut out = String::new();
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            write!(&mut out, "%{b:02X}").unwrap();
        }
    }
    out
}
fn params(map: &Headers) -> String {
    map.iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}
impl Config {
    pub(super) fn namespace(&self) -> &'static str {
        match self.kind {
            Kind::TencentCos => "x-cos-",
            Kind::AliyunOss => "x-oss-",
            _ => "x-amz-",
        }
    }
    pub(super) fn url(&self, key: &str) -> Result<Url> {
        let bucket = &self.bucket;
        let region = &self.region;
        let base = match self.kind {
            Kind::TencentCos => format!("https://{bucket}.cos.{region}.myqcloud.com"),
            Kind::AliyunOss => format!("https://{bucket}.{region}.aliyuncs.com"),
            Kind::AwsS3 => {
                let domain = if region.starts_with("cn-") {
                    "amazonaws.com.cn"
                } else {
                    "amazonaws.com"
                };
                if bucket.contains('.') {
                    format!("https://s3.{region}.{domain}/{bucket}")
                } else {
                    format!("https://{bucket}.s3.{region}.{domain}")
                }
            }
            Kind::S3Compatible if self.path_style => format!("{}/{bucket}", self.endpoint),
            Kind::S3Compatible => format!(
                "https://{bucket}.{}",
                self.endpoint.strip_prefix("https://").ok_or(INVALID)?
            ),
        };
        Url::parse(&format!("{base}/{key}")).map_err(|_| INVALID)
    }
    pub(super) fn sign(
        &self,
        keys: &Keys,
        method: &str,
        url: &mut Url,
        h: &mut Headers,
        timestamp: i64,
        payload: &str,
    ) -> Result<()> {
        let read = method == "GET";
        let ttl = keys.expires.map_or(self.ttl as i64 * 60, |n| {
            (n - timestamp - 30).min(self.ttl as i64 * 60)
        });
        if ttl < 30 {
            return Err(KEYS);
        }
        let host = url[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
        let prefix = self.namespace();
        if !read && !keys.token.is_empty() {
            h.insert(format!("{prefix}security-token"), keys.token.clone());
        }
        if self.kind != Kind::AliyunOss {
            h.insert("host".into(), host);
        }
        if self.kind == Kind::TencentCos {
            let window = format!(
                "{};{}",
                timestamp - 5,
                timestamp + if read { ttl } else { 120 }
            );
            let list = h.keys().cloned().collect::<Vec<_>>().join(";");
            let plain = format!(
                "{}\n{}\n\n{}\n",
                method.to_lowercase(),
                url.path(),
                params(h)
            );
            let algo = hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY;
            let k = Zeroizing::new(hex(mac(algo, keys.secret.as_bytes(), &window).as_ref()));
            let hash =
                hex(digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, plain.as_bytes()).as_ref());
            let sig = hex(mac(algo, k.as_bytes(), &format!("sha1\n{window}\n{hash}\n")).as_ref());
            let fields = [
                ("q-sign-algorithm", "sha1"),
                ("q-ak", keys.access.as_str()),
                ("q-sign-time", &window),
                ("q-key-time", &window),
                ("q-header-list", &list),
                ("q-url-param-list", ""),
                ("q-signature", &sig),
            ];
            let auth = fields
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            if read {
                url.set_query(Some(&auth));
                if !keys.token.is_empty() {
                    url.query_pairs_mut()
                        .append_pair("x-cos-security-token", &keys.token);
                }
            } else {
                h.insert("authorization".into(), auth);
            }
            return Ok(());
        }
        let oss = self.kind == Kind::AliyunOss;
        let (algorithm, service, end, start) = if oss {
            ("OSS4-HMAC-SHA256", "oss", "aliyun_v4_request", "aliyun_v4")
        } else {
            ("AWS4-HMAC-SHA256", "s3", "aws4_request", "AWS4")
        };
        let region = if oss {
            self.region.strip_prefix("oss-").ok_or(INVALID)?
        } else {
            &self.region
        };
        let dt = OffsetDateTime::from_unix_timestamp(timestamp).map_err(|_| INVALID)?;
        let day = format!("{:04}{:02}{:02}", dt.year(), dt.month() as u8, dt.day());
        let date = format!(
            "{day}T{:02}{:02}{:02}Z",
            dt.hour(),
            dt.minute(),
            dt.second()
        );
        let scope = format!("{day}/{region}/{service}/{end}");
        let credential = format!("{}/{scope}", keys.access);
        let hash = if read || oss {
            "UNSIGNED-PAYLOAD"
        } else {
            payload
        };
        let mut query = Headers::new();
        if read {
            let names = if oss {
                [
                    "x-oss-signature-version",
                    "x-oss-credential",
                    "x-oss-date",
                    "x-oss-expires",
                    "x-oss-security-token",
                ]
            } else {
                [
                    "X-Amz-Algorithm",
                    "X-Amz-Credential",
                    "X-Amz-Date",
                    "X-Amz-Expires",
                    "X-Amz-Security-Token",
                ]
            };
            for (name, value) in names.into_iter().zip([
                algorithm,
                &credential,
                &date,
                &ttl.to_string(),
                &keys.token,
            ]) {
                if !value.is_empty() {
                    query.insert(name.into(), value.into());
                }
            }
            if !oss {
                query.insert("X-Amz-SignedHeaders".into(), "host".into());
            }
        } else {
            h.insert(format!("{prefix}date"), date.clone());
            h.insert(format!("{prefix}content-sha256"), hash.into());
        }
        let canonical = h
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>();
        let signed = if oss {
            String::new()
        } else {
            h.keys().cloned().collect::<Vec<_>>().join(";")
        };
        let path = if oss {
            format!("/{}{}", self.bucket, url.path())
        } else {
            url.path().to_string()
        };
        let query = params(&query);
        let request = format!("{method}\n{path}\n{query}\n{canonical}\n{signed}\n{hash}");
        let input = format!("{algorithm}\n{date}\n{scope}\n{}", sha(request.as_bytes()));
        let mut key = Zeroizing::new(format!("{start}{}", keys.secret).into_bytes());
        for step in [day.as_str(), region, service, end] {
            key = Zeroizing::new(mac(hmac::HMAC_SHA256, &key, step).as_ref().to_vec());
        }
        let sig = hex(mac(hmac::HMAC_SHA256, &key, &input).as_ref());
        if read {
            let name = if oss {
                "x-oss-signature"
            } else {
                "X-Amz-Signature"
            };
            url.set_query(Some(&format!("{query}&{name}={sig}")));
        } else {
            let authorization = if oss {
                format!("{algorithm} Credential={credential},Signature={sig}")
            } else {
                format!(
                    "{algorithm} Credential={credential}, SignedHeaders={signed}, Signature={sig}"
                )
            };
            h.insert("authorization".into(), authorization);
        }
        Ok(())
    }
}
