use serde_json::Value;

type TestError = Box<dyn std::error::Error + Send + Sync>;

fn spec() -> Result<Value, TestError> {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json"))?;
    Ok(serde_json::from_str(&raw)?)
}

fn request_schema<'a>(spec: &'a Value, path: &str) -> Result<&'a Value, TestError> {
    let reference = spec["paths"][path]["post"]["requestBody"]["content"]["application/json"]
        ["schema"]["$ref"]
        .as_str()
        .ok_or("request body must reference a component schema")?;
    let name = reference
        .strip_prefix("#/components/schemas/")
        .ok_or("unexpected $ref target")?;
    Ok(&spec["components"]["schemas"][name])
}

fn response_codes(spec: &Value, path: &str) -> Result<Vec<String>, TestError> {
    let responses = spec["paths"][path]["post"]["responses"]
        .as_object()
        .ok_or("responses must be an object")?;
    Ok(responses.keys().cloned().collect())
}

#[test]
fn test_openapi_describes_store_endpoint() -> Result<(), TestError> {
    let spec = spec()?;
    assert!(spec["openapi"]
        .as_str()
        .ok_or("openapi version")?
        .starts_with("3.1"));

    let schema = request_schema(&spec, "/memory/store")?;
    assert_eq!(
        schema["required"],
        serde_json::json!(["project_id", "content"])
    );
    assert_eq!(schema["properties"]["metadata"]["type"], "object");
    assert_eq!(
        response_codes(&spec, "/memory/store")?,
        ["201", "400", "415", "422", "500", "502"]
    );
    Ok(())
}

#[test]
fn test_openapi_describes_search_endpoint() -> Result<(), TestError> {
    let spec = spec()?;
    let schema = request_schema(&spec, "/memory/search")?;
    assert_eq!(
        schema["required"],
        serde_json::json!(["project_id", "query"])
    );
    assert_eq!(schema["properties"]["limit"]["default"], 10);
    assert_eq!(
        response_codes(&spec, "/memory/search")?,
        ["200", "400", "415", "422", "500", "502"]
    );

    let record = &spec["components"]["schemas"]["MemoryRecord"];
    assert_eq!(
        record["required"],
        serde_json::json!(["id", "project_id", "content", "embedding", "metadata"])
    );
    Ok(())
}
