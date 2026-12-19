# NoCall Rust SDK

Official Rust client for the [NoCall API](https://nocall.io): phone number lookup, who is calling, spam call and SMS scam checks, for phone numbers from every country.

> **Status: beta.** Install it from this repository; it is not in a package registry yet.

## Install

A blocking client, built on ureq.

```toml
# Cargo.toml
[dependencies]
nocall = { git = "https://github.com/NoCall-App/nocall-rust" }
```

## Use

Create an API key in [your NoCall account](https://nocall.io/en/account#api) and set it as `NOCALL_API_KEY` on your server. Never put it in an app, a web page or a repository.

```rust
use nocall::Client;

fn main() -> Result<(), nocall::Error> {
    let nocall = Client::from_env()?; // reads NOCALL_API_KEY

    let response = nocall.who_calls("+12025550123", Some("US"))?;
    println!("{} {}", response.result["risk"], response.meta);
    Ok(())
}
```

Every tool of the API works the same way: pass its name and its input.

```rust
use nocall::json;

nocall.call("sms-check", json!({ "message": "Your parcel is held. Pay at https://example.invalid", "language": "en", "country": "GB" }))?;
nocall.call("link-check", json!({ "url": "https://example.com/login", "country": "US" }))?;
nocall.bulk("phone-risk", vec![json!({ "phone": "+12025550123" }), json!({ "phone": "+34600111222" })])?;
nocall.account()?; // credits left, free
```

The [API reference](https://github.com/NoCall-App/nocall-docs/blob/main/docs/api/api.md) lists all the tools, their input and their result. Missing data does not prove that a number is safe.

## Errors

```rust
match nocall.who_calls("123", None) {
    Err(nocall::Error::Api(error)) => eprintln!("{} {} {} {:?}", error.status, error.code, error.message, error.request_id),
    other => println!("{other:?}"),
}
```

## Credits and retries

A lookup costs 1 credit. Invalid input and errors are free.

Network problems, server errors and short waits asked by the API are retried, 2 times at most. Each lookup carries one idempotency key and every retry reuses it, so it is not charged twice. An exhausted quota is never retried.

Change the timeout, the retries or the address with `Client::new(key).base_url(...).timeout(...).max_retries(...)`.

## Links

- Guides and API reference: [NoCall-App/nocall-docs](https://github.com/NoCall-App/nocall-docs)
- OpenAPI: [api.nocall.io/v2/openapi.json](https://api.nocall.io/v2/openapi.json)
- Support: [support@nocall.io](mailto:support@nocall.io)

## License

[MIT](LICENSE) © Byteguard Sociedad Limitada
