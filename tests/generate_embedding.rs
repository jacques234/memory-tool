use memory_tool::infrastructure::ollama_client::generate_embedding;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

#[tokio::test]
async fn test_generate_embedding_returns_vector(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    std::env::set_var("OLLAMA_HOST", format!("http://{address}"));

    let expected = vec![0.25_f32; 768];
    let response_body = json!({
        "model": "nomic-embed-text",
        "embeddings": [expected.clone()]
    })
    .to_string();

    let server = thread::spawn(
        move || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            let (mut stream, _) = listener.accept()?;
            let mut reader = BufReader::new(stream.try_clone()?);
            let mut request_line = String::new();
            reader.read_line(&mut request_line)?;
            assert_eq!(request_line.trim_end(), "POST /api/embed HTTP/1.1");

            let mut content_length = None;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header)? == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "incomplete headers",
                    )
                    .into());
                }
                if header == "\r\n" {
                    break;
                }
                let normalized = header.to_ascii_lowercase();
                if let Some(value) = normalized.strip_prefix("content-length:") {
                    content_length = Some(value.trim().parse::<usize>()?);
                }
            }

            let length = content_length.ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "missing Content-Length")
            })?;
            let mut request_body = vec![0_u8; length];
            reader.read_exact(&mut request_body)?;
            let request_json: Value = serde_json::from_slice(&request_body)?;
            assert_eq!(request_json["model"], "nomic-embed-text");
            assert_eq!(request_json["input"], "hello");

            let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
            stream.write_all(response.as_bytes())?;
            Ok(())
        },
    );

    let embedding = generate_embedding("hello").await?;
    assert_eq!(embedding, expected);

    server
        .join()
        .map_err(|_| std::io::Error::other("mock server panicked"))??;
    Ok(())
}
