//! Live Cloudflare calls for dedicated hosted stacks.

use reqwest::blocking::Client;
use reqwest::Method;
use watchdog_core::hosted::{AccountCall, CloudflareInvoker};

pub struct HttpCloudflareInvoker {
    token: String,
    client: Client,
}

impl HttpCloudflareInvoker {
    pub fn from_env() -> Result<Self, String> {
        let token = std::env::var("CLOUDFLARE_API_TOKEN")
            .map_err(|_| "CLOUDFLARE_API_TOKEN is not set".to_string())?;
        if token.trim().is_empty() {
            return Err("CLOUDFLARE_API_TOKEN is empty".into());
        }
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|_| "http client could not be built".to_string())?;
        Ok(Self { token, client })
    }
}

impl CloudflareInvoker for HttpCloudflareInvoker {
    fn invoke(
        &mut self,
        _account_id: &str,
        call: &AccountCall,
    ) -> Result<serde_json::Value, String> {
        let method = match call.method {
            "GET" => Method::GET,
            "POST" => Method::POST,
            "DELETE" => Method::DELETE,
            "PUT" => Method::PUT,
            "PATCH" => Method::PATCH,
            _ => return Err("unsupported cloudflare method".into()),
        };
        let url = format!("https://api.cloudflare.com/client/v4{}", call.path);
        let mut request = self
            .client
            .request(method, url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json");
        if let Some(body) = &call.body {
            request = request.body(body.clone());
        }
        let response = request
            .send()
            .map_err(|_| "cloudflare api request failed".to_string())?;
        let body = response
            .text()
            .map_err(|_| "cloudflare api response was not text".to_string())?;
        serde_json::from_str(&body).map_err(|_| "cloudflare api response was not JSON".to_string())
    }
}
