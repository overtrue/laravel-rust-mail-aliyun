//! Service provider for the Laravel for Rust `directmail` mailer.
use laravel::{
    config::{Config, Env, Section, mail::MailerConfig},
    container::Registrar,
    foundation::ServiceProvider,
    http::client::Client,
    mail::{Email, SentMessage, Transport},
    queue::Refused,
};
pub use overtrue_mail_aliyun::{DirectMail, Error, Letter};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Section)]
pub struct DirectMailConfig {
    #[env("ALIYUN_ACCESS_KEY_ID", default = "")]
    pub key: String,
    #[env("ALIYUN_ACCESS_KEY_SECRET", default = "")]
    pub secret: String,
    #[env("ALIYUN_REGION_ID", default = "cn-hangzhou")]
    pub region: String,
    #[env("ALIYUN_FROM_ADDRESS", default = "")]
    pub from_address: String,
    #[env("ALIYUN_FROM_ALIAS", default = "")]
    pub from_alias: String,
    #[env("ALIYUN_ADDRESS_TYPE", default = 1)]
    pub address_type: u8,
    #[env("ALIYUN_CLICK_TRACE", default = false)]
    pub click_trace: bool,
}

pub struct OvertrueDirectMailServiceProvider;

impl ServiceProvider for OvertrueDirectMailServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
        config
            .mail
            .add_mailer("directmail", MailerConfig::custom("directmail"));
    }

    fn register(&self, app: &mut Registrar) {
        app.mail().extend("directmail", async |app, _mailer| {
            let config = app.config().section::<DirectMailConfig>();
            Ok(DirectMailTransport::new(config)?)
        });
    }
}

pub struct DirectMailTransport {
    mail: DirectMail,
    from: String,
    alias: String,
    http: Client,
}

impl DirectMailTransport {
    pub fn new(config: &DirectMailConfig) -> Result<Self, Error> {
        let mut mail = DirectMail::new(&config.key, &config.secret, &config.region)?;
        mail.address_type = config.address_type;
        mail.click_trace = config.click_trace;
        let http = Client::new()
            .timeout(Duration::from_secs(15))
            .configure_transport(|transport| {
                transport
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
            });
        Ok(Self {
            mail,
            from: config.from_address.clone(),
            alias: config.from_alias.clone(),
            http,
        })
    }
}

impl Transport for DirectMailTransport {
    async fn send(&self, email: &Email) -> laravel::Result<SentMessage> {
        if !email.bcc().is_empty()
            || !email.attachments().is_empty()
            || !email.reply_to().is_empty()
        {
            return Err(Refused::new(
                "DirectMail does not support BCC, attachments or custom Reply-To",
            )
            .into());
        }
        let letter = Letter {
            from: if self.from.is_empty() {
                email.from().email()
            } else {
                &self.from
            },
            alias: if self.alias.is_empty() {
                email.from().name().unwrap_or_default()
            } else {
                &self.alias
            },
            to: email
                .to()
                .iter()
                .chain(email.cc())
                .map(|address| address.email())
                .collect(),
            subject: email.subject(),
            text: email.text(),
            html: email.html(),
            tag: email
                .headers()
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("X-Tag-Name"))
                .map(|(_, tag)| tag.as_str()),
        };
        let form = self
            .mail
            .signed_form(&letter)
            .map_err(|e| Refused::new(e.to_string()))?;
        let response = self
            .http
            .post(self.mail.endpoint())
            .form(form)
            .await
            .map_err(|_| Error::Connection)?;
        let status = response.status().as_u16();
        let body = response.json::<Value>().unwrap_or(Value::Null);
        match overtrue_mail_aliyun::receipt(status, &body) {
            Ok(id) => Ok(SentMessage::new(id)),
            Err(e) if status >= 500 || matches!(status, 408 | 409 | 429) => Err(e.into()),
            Err(e) => Err(Refused::new(e.to_string()).into()),
        }
    }
}
