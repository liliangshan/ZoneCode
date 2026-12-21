//! Resolve once, pin the checked addresses, and reject redirects, proxies and ambiguous writes.
use super::*;
use crate::public_https;
use reqwest::{Client, Method, Response};
use sign::{Headers, sha};
use url::Url;
fn error(e: reqwest::Error) -> &'static str {
    if e.is_timeout() { TIMEOUT } else { NETWORK }
}
fn status(code: u16) -> &'static str {
    match code {
        401 | 403 => "DENIED",
        404 => "BUCKET",
        301 | 307 | 400 => "REGION",
        408 | 504 => TIMEOUT,
        _ => NETWORK,
    }
}
#[cfg(test)]
tokio::task_local! {pub(super) static SERVER:std::net::SocketAddr;}

pub(super) struct Bucket<'a> {
    config: &'a Config,
    keys: &'a Keys,
    client: Client,
}
pub(super) struct Image {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub hash: String,
    pub ext: &'static str,
}
impl Image {
    pub(super) fn new(mime: &'static str, ext: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            mime,
            ext,
            hash: sha(&bytes),
            bytes,
        }
    }
}
impl<'a> Bucket<'a> {
    pub(super) async fn open(config: &'a Config, keys: &'a Keys) -> Result<Self> {
        let url = config.url("check")?;
        let host = url.domain().ok_or(INVALID)?;
        let builder = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(12));
        #[cfg(test)]
        if SERVER.try_with(|_| ()).is_ok() {
            return Ok(Self {
                config,
                keys,
                client: builder.build().map_err(error)?,
            });
        }
        let client = public_https::resolve(builder, host, url.port().unwrap_or(443))
            .await
            .map_err(|issue| match issue {
                public_https::Issue::Blocked => INVALID,
                public_https::Issue::Unavailable => NETWORK,
            })?
            .build()
            .map_err(error)?;
        Ok(Self {
            config,
            keys,
            client,
        })
    }
    async fn send(
        &self,
        method: Method,
        url: Url,
        h: Headers,
        body: Option<&[u8]>,
    ) -> Result<Response> {
        #[cfg(test)]
        let url = if let Ok(addr) = SERVER.try_with(|s| *s) {
            Url::parse(&format!(
                "http://{addr}{}",
                &url[url::Position::BeforePath..]
            ))
            .unwrap()
        } else {
            url
        };
        let mut request = self.client.request(method, url);
        for (key, value) in h {
            request = request.header(key, value);
        }
        if let Some(bytes) = body {
            request = request.body(bytes.to_vec());
        }
        request.send().await.map_err(error)
    }
    fn signed(&self, method: Method, key: &str, h: &mut Headers, hash: &str) -> Result<Url> {
        let mut url = self.config.url(key)?;
        self.config
            .sign(self.keys, method.as_str(), &mut url, h, now(), hash)?;
        Ok(url)
    }
    pub(super) fn link(&self, key: &str, access: Access) -> Result<Url> {
        match access {
            Access::Public => self.config.url(key),
            Access::Signed => self.signed(Method::GET, key, &mut Headers::new(), ""),
        }
    }
    async fn inspect(&self, key: &str, image: &Image, uid: Option<Uuid>) -> Result<bool> {
        let mut h = Headers::new();
        let url = self.signed(Method::HEAD, key, &mut h, &sha(b""))?;
        let r = self.send(Method::HEAD, url, h, None).await?;
        match r.status().as_u16() {
            404 => return Ok(false),
            200 => {}
            n => return Err(status(n)),
        }
        let header = |k: &str| {
            r.headers()
                .get(k)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
        };
        let prefix = self.config.namespace();
        let id = Uuid::parse_str(header(&format!("{prefix}meta-zonecode-upload-id")))
            .map_err(|_| VERIFY)?;
        if header("content-length").parse::<usize>().ok() != Some(image.bytes.len())
            || header("content-type").split(';').next() != Some(image.mime)
            || header(&format!("{prefix}meta-zonecode-sha256")) != image.hash
            || uid.is_some_and(|n| n != id)
        {
            return Err(VERIFY);
        }
        Ok(true)
    }
    async fn put(&self, key: &str, image: &Image) -> Result<Option<Uuid>> {
        let id = Uuid::new_v4();
        let prefix = self.config.namespace();
        let mut h = Headers::from([
            ("content-type".into(), image.mime.into()),
            (format!("{prefix}meta-zonecode-sha256"), image.hash.clone()),
            (format!("{prefix}meta-zonecode-upload-id"), id.to_string()),
        ]);
        let s3 = prefix == "x-amz-";
        if s3 {
            h.insert("if-none-match".into(), "*".into());
        } else {
            h.insert(format!("{prefix}forbid-overwrite"), "true".into());
        }
        let url = self.signed(Method::PUT, key, &mut h, &image.hash)?;
        let r = self.send(Method::PUT, url, h, Some(&image.bytes)).await?;
        match r.status().as_u16() {
            200 => Ok(Some(id)),
            412 if s3 => conditional_conflict(r, true).await,
            409 if !s3 => conditional_conflict(r, false).await,
            n => Err(status(n)),
        }
    }
    pub(super) async fn ensure(
        &self,
        key: &str,
        image: &Image,
        current: impl Fn() -> Result<()>,
    ) -> Result<()> {
        current()?;
        // S3 without ListBucket returns 403 for a missing key. Never infer absence:
        // try only the probed create-if-absent operation and require a successful HEAD.
        match self.inspect(key, image, None).await {
            Ok(true) => return Ok(()),
            Ok(false) | Err("DENIED") => {}
            Err(e) => return Err(e),
        }
        current()?;
        let id = self.put(key, image).await?;
        current()?;
        if !self.inspect(key, image, id).await? {
            return Err(VERIFY);
        }
        Ok(())
    }
    async fn check_read(&self, key: &str, image: &Image, access: Access) -> Result<bool> {
        let url = self.link(key, access)?;
        let mut r = self.send(Method::GET, url, Headers::new(), None).await?;
        match r.status().as_u16() {
            401 | 403 if access == Access::Public => return Ok(false),
            200 => {}
            n => return Err(status(n)),
        }
        let mut left = image.bytes.as_slice();
        while let Some(chunk) = r.chunk().await.map_err(error)? {
            left = left.strip_prefix(chunk.as_ref()).ok_or(VERIFY)?;
        }
        if !left.is_empty() {
            return Err(VERIFY);
        }
        Ok(true)
    }
}
/// A generic 409 (e.g. version conflict) is not proof of no-overwrite support.
async fn conditional_conflict(mut response: Response, s3: bool) -> Result<Option<Uuid>> {
    let mut xml = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(error)? {
        if xml.len() + chunk.len() > 16384 {
            return Err(VERIFY);
        }
        xml.extend_from_slice(&chunk);
    }
    let mut reader = quick_xml::Reader::from_reader(xml.as_slice());
    while let Ok(event) = reader.read_event() {
        match event {
            quick_xml::events::Event::Start(e) if e.name().as_ref() == "Code" => {
                if let Ok(quick_xml::events::Event::Text(code)) = reader.read_event()
                    && matches!(
                        (s3, code.as_ref()),
                        (true, "PreconditionFailed")
                            | (false, "FileAlreadyExists" | "ObjectAlreadyExists")
                    )
                {
                    return Ok(None);
                }
                break;
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    Err(VERIFY)
}
pub(super) fn sample(color: u8) -> Result<Image> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|_| VERIFY)?;
        writer.write_image_data(&[color]).map_err(|_| VERIFY)?;
        writer.finish().map_err(|_| VERIFY)?;
    }
    Ok(Image::new("image/png", "png", bytes))
}
pub(super) async fn test(config: &Config, keys: &Keys) -> Result<Access> {
    let bucket = Bucket::open(config, keys).await?;
    let key = format!("{}_probe/{}.png", config.prefix, Uuid::new_v4());
    let first = sample(11)?;
    let id = bucket.put(&key, &first).await?.ok_or(VERIFY)?;
    if bucket.put(&key, &sample(200)?).await?.is_some()
        || !bucket.inspect(&key, &first, Some(id)).await?
    {
        return Err(VERIFY);
    }
    if bucket.check_read(&key, &first, Access::Public).await? {
        return Ok(Access::Public);
    }
    bucket.check_read(&key, &first, Access::Signed).await?;
    Ok(Access::Signed)
}
