# Laravel Rust Mail Aliyun

[overtrue/laravel-mail-aliyun](https://github.com/overtrue/laravel-mail-aliyun) 的 Rust 版本。通过阿里云邮件推送 [SingleSendMail](https://www.alibabacloud.com/help/en/direct-mail/singlesendmail) 接口发送纯文本或 HTML 邮件。需要 Rust 1.99 或更高版本。

## Laravel for Rust

```toml
[dependencies]
laravel-rust = "=0.7.0"
overtrue-laravel-mail-aliyun = "0.1"
```

在应用构建器上注册服务提供者。

```rust
use overtrue_laravel_mail_aliyun::OvertrueDirectMailServiceProvider;

let app = laravel::Application::configure()
    .with_providers(|providers| {
        providers.add(OvertrueDirectMailServiceProvider);
    })
    .create();
```

设置环境变量，密钥由部署环境注入。请使用已在对应地域配置好的发信地址和回信地址。

```dotenv
MAIL_MAILER=directmail
MAIL_FROM_ADDRESS=sender@example.com
MAIL_FROM_NAME=Example
ALIYUN_ACCESS_KEY_ID=
ALIYUN_ACCESS_KEY_SECRET=
ALIYUN_REGION_ID=cn-hangzhou
ALIYUN_ADDRESS_TYPE=1
ALIYUN_CLICK_TRACE=false
```

可用 `ALIYUN_FROM_ADDRESS` 和 `ALIYUN_FROM_ALIAS` 覆盖消息发件人地址和名称。未设置时沿用 Laravel 邮件的发件人。支持杭州、新加坡和悉尼三个地域，对应 `cn-hangzhou`、`ap-southeast-1`、`ap-southeast-2`。

```rust
use laravel::mail::{self, Message};

async fn welcome() -> laravel::Result<()> {
    mail::to("reader@example.com")
        .send(Message::new()
            .subject("欢迎")
            .header("X-Tag-Name", "welcome")
            .text("欢迎加入")
            .html("<p>欢迎加入</p>"))
        .await?;
    Ok(())
}
```

- 与 PHP 版本一致，To、Cc 合并到 `ToAddress`，收件人均按可见地址处理。Laravel 0.7.0 不提供独立信封来指定其中部分地址。需要保护收件人隐私时请逐封发送。
- 不支持 Bcc、附件、内嵌图片附件或自定义 Reply-To。遇到这些字段会在发出请求前报错。回信地址由阿里云发信账号管理。
- 自定义邮件头仅提取 `X-Tag-Name`。服务端接受后将 `RequestId` 用作 Laravel 消息 ID，投递结果另查阿里云记录。
- 客户端设置 15 秒超时，关闭重定向与自动重试。连接错误和 HTTP 408、409、429、5xx 可由 Laravel 队列重试。超时后服务端可能已接收邮件，重试时需考虑重复投递。

## 独立 Rust 库

```toml
[dependencies]
overtrue-mail-aliyun = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use overtrue_mail_aliyun::{DirectMail, Letter};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = DirectMail::new(
        &std::env::var("ALIYUN_ACCESS_KEY_ID")?,
        &std::env::var("ALIYUN_ACCESS_KEY_SECRET")?,
        "cn-hangzhou",
    )?;
    let request_id = client.send(&Letter {
        from: "sender@example.com",
        to: vec!["reader@example.com"],
        subject: "欢迎",
        text: Some("欢迎加入"),
        ..Default::default()
    }).await?;
    println!("{request_id}");
    Ok(())
}
```

单个地址请使用不带显示名的邮箱字符串。签名表单包含正文、地址和签名，请勿写入日志。

## 验证

`cargo test --workspace --locked` 覆盖 PHP 签名样本、地域参数、收件人校验、错误回执以及 Laravel 模拟 HTTP 请求。测试不会发送真实邮件。

MIT
