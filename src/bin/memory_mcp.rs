use memory_tool::{
    infrastructure::memory_api_client::MemoryApiClient,
    mcp::{run_stdio, McpServer},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let server = McpServer::new(MemoryApiClient::from_env()?);
    run_stdio(server).await?;
    Ok(())
}
