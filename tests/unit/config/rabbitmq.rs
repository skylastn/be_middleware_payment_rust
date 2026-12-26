use app::config::rabbitmq::RabbitMqSettings;

fn sample(vhost: &str, password: &str) -> RabbitMqSettings {
    RabbitMqSettings {
        url: None,
        host: String::from("127.0.0.1"),
        port: 5672,
        vhost: vhost.to_owned(),
        username: String::from("mw-user"),
        password: password.to_owned(),
        queue: String::from("default"),
        exchange: String::from("default"),
        exchange_type: String::from("direct"),
        exchange_passive: false,
        exchange_durable: true,
        exchange_auto_delete: false,
        retry_after: 90,
    }
}

#[test]
fn builds_encoded_amqp_url_for_default_and_named_vhosts() {
    let default_vhost = sample("/", "p@ss:w/rd!");
    assert_eq!(
        default_vhost.amqp_url(),
        "amqp://mw-user:p%40ss%3Aw%2Frd%21@127.0.0.1:5672/%2F"
    );

    let named_vhost = sample("middleware-payment", "secret");
    assert_eq!(
        named_vhost.amqp_url(),
        "amqp://mw-user:secret@127.0.0.1:5672/middleware-payment"
    );
}

#[test]
fn explicit_url_wins_over_parts() {
    let mut settings = sample("/", "ignored");
    settings.url = Some(String::from("amqps://u:p@broker.internal:5671/vhost"));

    assert_eq!(
        settings.amqp_url(),
        "amqps://u:p@broker.internal:5671/vhost"
    );
}
