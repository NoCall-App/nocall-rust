use nocall::{json, Client, Error};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default, Clone)]
struct Seen {
    line: String,
    headers: String,
    key: String,
    body: String,
}

const OK: &str = r#"{"data":{"tool":"who-calls","result":{"found":true}},"meta":{"unitsCharged":1}}"#;

fn setup(answers: Vec<(u16, &'static str, &'static str)>) -> (Client, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new("test-key").base_url(&format!("http://{}", listener.local_addr().unwrap()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for (status, extra, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = Seen::default();
            reader.read_line(&mut request.line).unwrap();
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap();
                match name.to_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "idempotency-key" => request.key = value.trim().into(),
                    _ => {}
                }
                request.headers += &header;
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            request.body = String::from_utf8(bytes).unwrap();
            log.lock().unwrap().push(request);
            write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len()).unwrap();
        }
    });
    (client, seen)
}

#[test]
fn who_calls() {
    let (client, seen) = setup(vec![(200, "", OK)]);
    let response = client.who_calls("+12025550123", Some("US")).unwrap();
    assert_eq!((&response.result, &response.meta["unitsCharged"]), (&json!({"found": true}), &json!(1)));
    let request = seen.lock().unwrap()[0].clone();
    assert!(request.line.starts_with("POST /v2/who-calls "));
    assert!(request.headers.contains("Authorization: Bearer test-key"));
    assert_eq!(serde_json::from_str::<nocall::Value>(&request.body).unwrap(), json!({"phone": "+12025550123", "country": "US"}));
}

#[test]
fn retry_keeps_the_idempotency_key() {
    let (client, seen) = setup(vec![(503, "Retry-After: 0\r\n", r#"{"error":{"code":"tool_warming"}}"#), (200, "", OK)]);
    client.who_calls("+12025550123", None).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].key.len() >= 8);
    assert_eq!(seen[0].key, seen[1].key);
}

#[test]
fn errors_are_not_retried() {
    let (client, seen) = setup(vec![
        (422, "", r#"{"error":{"code":"invalid_phone","message":"Bad phone","requestId":"r2"}}"#),
        (429, "Retry-After: 90000\r\n", r#"{"error":{"code":"quota_exceeded"}}"#),
    ]);
    let Err(Error::Api(error)) = client.who_calls("x", None) else { panic!("expected an API error") };
    assert_eq!((error.status, error.code.as_str(), error.request_id.as_deref()), (422, "invalid_phone", Some("r2")));
    let Err(Error::Api(error)) = client.who_calls("x", None) else { panic!("expected an API error") };
    assert_eq!(error.retry_after, Some(Duration::from_secs(90000)));
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn bulk_account_and_tool_names() {
    let (client, seen) = setup(vec![(200, "", r#"{"data":{"items":[]},"meta":{}}"#), (200, "", r#"{"data":{"key":{}},"meta":{}}"#)]);
    assert_eq!(client.bulk("phone-risk", vec![json!({"phone": "+12025550123"})]).unwrap().result, json!({"items": []}));
    assert_eq!(client.account().unwrap().result, json!({"key": {}}));
    let seen = seen.lock().unwrap();
    assert!(seen[0].line.starts_with("POST /v1/data/bulk-lookups "));
    assert!(seen[1].line.starts_with("GET /v1/data/account "));
    assert!(matches!(client.call("../v1/data/account", json!({})), Err(Error::Config(_))));
}
