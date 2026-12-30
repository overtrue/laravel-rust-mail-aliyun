use laravel::{
    Application,
    http::client,
    mail::{self, Attachment, Message},
};
use overtrue_laravel_mail_aliyun::OvertrueDirectMailServiceProvider;
use serde_json::json;
fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("MAIL_MAILER", "directmail"),
            ("MAIL_FROM_ADDRESS", "fallback@example.com"),
            ("ALIYUN_FROM_ADDRESS", "from@example.com"),
            ("ALIYUN_FROM_ALIAS", "项目组"),
            ("ALIYUN_ACCESS_KEY_ID", "key"),
            ("ALIYUN_ACCESS_KEY_SECRET", "test-secret"),
            ("ALIYUN_ADDRESS_TYPE", "0"),
            ("ALIYUN_CLICK_TRACE", "true"),
        ])
        .with_providers(|p| {
            p.add(OvertrueDirectMailServiceProvider);
        })
        .create()
}
fn letter() -> Message {
    Message::new()
        .subject("欢迎！")
        .text("你好")
        .html("<p>你好</p>")
        .header("X-Tag-Name", "test")
}
#[laravel::test(app=create)]
async fn sends_signed_form() -> laravel::Result<()> {
    let http = client::fake().with("dm.aliyuncs.com/*", json!({"RequestId":"accepted"}));
    mail::to("someone@example.com")
        .cc("copy@example.com")
        .send(letter())
        .await?;
    http.assert_sent(|request| {
        let data = request.data();
        data["AccountName"] == "from@example.com"
            && data["FromAlias"] == "项目组"
            && data["ToAddress"] == "someone@example.com,copy@example.com"
            && data["TagName"] == "test"
            && data["TextBody"] == "你好"
            && data["HtmlBody"] == "<p>你好</p>"
            && data["AddressType"] == "0"
            && data["ClickTrace"] == "1"
            && data["Signature"].is_string()
            && !data.to_string().contains("test-secret")
    });
    Ok(())
}

#[laravel::test(app=create)]
async fn rejects_unsupported_fields_before_transport() -> laravel::Result<()> {
    let http = client::fake();
    for message in [
        letter().bcc("private@example.com"),
        letter().reply_to("other@example.com"),
        letter().attach(Attachment::from_bytes("body", "doc.txt")),
    ] {
        assert!(mail::to("someone@example.com").send(message).await.is_err());
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app=create)]
async fn does_not_accept_an_error_receipt() -> laravel::Result<()> {
    let http = client::fake().with(
        "dm.aliyuncs.com/*",
        json!({"Code":"Invalid","Message":"untrusted","RequestId":"error"}),
    );
    let result = mail::to("someone@example.com").send(letter()).await;
    assert!(result.is_err());
    http.assert_sent(|_| true);
    Ok(())
}
