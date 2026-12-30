//! Alibaba Cloud DirectMail SingleSendMail with signed form requests.
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use sha1::Sha1;
use std::{collections::BTreeMap, time::Duration};
use time::{OffsetDateTime, macros::format_description};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid DirectMail field: {0}")]
    Invalid(&'static str),
    #[error("DirectMail connection failed")]
    Connection,
    #[error("DirectMail rejected the message (HTTP {0})")]
    Rejected(u16),
    #[error("missing or invalid DirectMail receipt")]
    InvalidReceipt,
}

/// A structured message. Each recipient must be a single bare email address.
#[derive(Default)]
pub struct Letter<'a> {
    pub from: &'a str,
    pub alias: &'a str,
    pub to: Vec<&'a str>,
    pub subject: &'a str,
    pub text: Option<&'a str>,
    pub html: Option<&'a str>,
    pub tag: Option<&'a str>,
}

#[derive(Clone)]
pub struct DirectMail {
    key: String,
    secret: String,
    region: String,
    endpoint: &'static str,
    version: &'static str,
    pub address_type: u8,
    pub click_trace: bool,
}

fn valid_address(value: &str) -> bool {
    value
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('@'))
        && !value.contains([',', ';', '<', '>'])
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl DirectMail {
    pub fn new(key: &str, secret: &str, region: &str) -> Result<Self, Error> {
        if key.trim().is_empty() || secret.trim().is_empty() {
            return Err(Error::Invalid("credentials"));
        }
        let (endpoint, version) = match region {
            "cn-hangzhou" => ("https://dm.aliyuncs.com/", "2015-11-23"),
            "ap-southeast-1" => ("https://dm.ap-southeast-1.aliyuncs.com/", "2017-06-22"),
            "ap-southeast-2" => ("https://dm.ap-southeast-2.aliyuncs.com/", "2017-06-22"),
            _ => return Err(Error::Invalid("RegionId")),
        };
        Ok(Self {
            key: key.into(),
            secret: secret.into(),
            region: region.into(),
            endpoint,
            version,
            address_type: 1,
            click_trace: false,
        })
    }

    pub fn endpoint(&self) -> &'static str {
        self.endpoint
    }

    /// Produce parameters for a single POST to this region's endpoint. Never log this form.
    pub fn signed_form(
        &self,
        letter: &Letter<'_>,
    ) -> Result<BTreeMap<&'static str, String>, Error> {
        if !valid_address(letter.from) {
            return Err(Error::Invalid("AccountName"));
        }
        if letter.to.is_empty() || letter.to.iter().any(|s| !valid_address(s)) {
            return Err(Error::Invalid("ToAddress"));
        }
        if self.address_type > 1 {
            return Err(Error::Invalid("AddressType"));
        }
        if letter.subject.trim().is_empty()
            || [letter.subject, letter.alias, letter.tag.unwrap_or("")]
                .iter()
                .any(|s| s.contains(['\r', '\n', '\0']))
        {
            return Err(Error::Invalid("headers"));
        }
        if letter.text.unwrap_or("").is_empty() && letter.html.unwrap_or("").is_empty() {
            return Err(Error::Invalid("body"));
        }
        let timestamp = OffsetDateTime::now_utc()
            .format(format_description!(
                "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
            ))
            .map_err(|_| Error::Invalid("Timestamp"))?;
        let mut fields = BTreeMap::from([
            ("AccountName", letter.from.to_owned()),
            ("ReplyToAddress", "true".into()),
            ("AddressType", self.address_type.to_string()),
            ("ToAddress", letter.to.join(",")),
            ("Subject", letter.subject.into()),
            ("ClickTrace", u8::from(self.click_trace).to_string()),
            ("Format", "json".into()),
            ("Action", "SingleSendMail".into()),
            ("Version", self.version.into()),
            ("AccessKeyId", self.key.clone()),
            ("Timestamp", timestamp),
            ("SignatureMethod", "HMAC-SHA1".into()),
            ("SignatureVersion", "1.0".into()),
            ("SignatureNonce", format!("{:032x}", rand::random::<u128>())),
            ("RegionId", self.region.clone()),
        ]);
        for (name, value) in [
            ("FromAlias", Some(letter.alias)),
            ("TagName", letter.tag),
            ("HtmlBody", letter.html),
            ("TextBody", letter.text),
        ] {
            if let Some(v) = value.filter(|s| !s.is_empty()) {
                fields.insert(name, v.into());
            }
        }
        fields.insert("Signature", signature(&fields, &self.secret));
        Ok(fields)
    }

    /// Send once, returning the provider's RequestId on acceptance.
    pub async fn send(&self, letter: &Letter<'_>) -> Result<String, Error> {
        let form = self.signed_form(letter)?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| Error::Connection)?;
        let response = client
            .post(self.endpoint())
            .form(&form)
            .send()
            .await
            .map_err(|_| Error::Connection)?;
        let status = response.status().as_u16();
        receipt(
            status,
            &response.json::<Value>().await.unwrap_or(Value::Null),
        )
    }
}

/// No recipient information, provider error messages or request contents are included in errors.
pub fn receipt(status: u16, body: &Value) -> Result<String, Error> {
    if !(200..300).contains(&status)
        || body.get("Code").is_some()
        || body
            .get("Success")
            .is_some_and(|v| v != true && v != "true")
    {
        return Err(Error::Rejected(status));
    }
    body["RequestId"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .map(str::to_owned)
        .ok_or(Error::InvalidReceipt)
}

fn encode(value: &str) -> String {
    const SAFE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(value, SAFE).to_string()
}

fn signature(fields: &BTreeMap<&str, String>, secret: &str) -> String {
    let canonical = fields
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let mut mac = Hmac::<Sha1>::new_from_slice(format!("{secret}&").as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(format!("POST&%2F&{}", encode(&canonical)).as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn matches_php_signature() {
        let fields = BTreeMap::from([
            ("Subject", "欢迎+ ~&*".into()),
            ("AccountName", "from@example.com".into()),
            ("ToAddress", "to@example.com,copy@example.com".into()),
        ]);
        assert_eq!(
            signature(&fields, "test-secret"),
            "QDa/BuUm39mGgOABl+u7u6rxzIw="
        );
    }

    #[test]
    fn region_defaults_and_recipient_validation() {
        assert!(DirectMail::new("key", "secret", "elsewhere").is_err());
        for region in ["cn-hangzhou", "ap-southeast-1", "ap-southeast-2"] {
            let mail = DirectMail::new("key", "secret", region).unwrap();
            let mut letter = Letter {
                from: "sender@example.com",
                to: vec!["a@example.com", "b@example.com"],
                subject: "主题",
                text: Some("Hello"),
                ..Default::default()
            };
            let form = mail.signed_form(&letter).unwrap();
            assert_eq!(
                form["Version"],
                if region == "cn-hangzhou" {
                    "2015-11-23"
                } else {
                    "2017-06-22"
                }
            );
            assert_eq!(form["RegionId"], region);
            assert_eq!(form["ClickTrace"], "0");
            assert_eq!(form["ToAddress"], "a@example.com,b@example.com");
            assert_ne!(
                form["SignatureNonce"],
                mail.signed_form(&letter).unwrap()["SignatureNonce"]
            );
            for bad in ["", "a@b,c@d", "a@b\r\nBcc: c@d", "@test", "a@@b"] {
                letter.to = vec![bad];
                assert!(matches!(
                    mail.signed_form(&letter),
                    Err(Error::Invalid("ToAddress"))
                ));
            }
        }
    }

    #[test]
    fn verifies_receipt() {
        let ok = json!({"RequestId":"id"});
        assert_eq!(receipt(200, &ok).unwrap(), "id");
        assert!(receipt(500, &ok).is_err());
        for flag in [json!(false), json!("false"), json!(null)] {
            assert!(receipt(200, &json!({"Success":flag, "RequestId":"id"})).is_err());
        }
        assert!(receipt(200, &json!({"Code":"Invalid","RequestId":"id"})).is_err());
        assert!(receipt(200, &json!({})).is_err());
    }
}
