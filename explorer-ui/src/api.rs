//! The bridge's routes, as the page calls them. The bridge serves the page too, so every path is
//! relative to the page's own origin.

use serde::de::DeserializeOwned;
use serde::Serialize;

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use altcanton_explorer_api::ApiError;
    use gloo_net::http::{Request, Response};

    async fn read<T: DeserializeOwned>(r: Response) -> Result<T, String> {
        if r.ok() {
            r.json::<T>().await.map_err(|e| format!("the bridge answered something unreadable: {e}"))
        } else {
            let status = r.status();
            match r.json::<ApiError>().await {
                Ok(e) => Err(e.error),
                Err(_) => Err(format!("the bridge answered HTTP {status}")),
            }
        }
    }

    pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
        let r = Request::get(path).send().await.map_err(|e| format!("the bridge is unreachable: {e}"))?;
        read(r).await
    }

    pub async fn post<B: Serialize, T: DeserializeOwned>(path: &str, body: &B) -> Result<T, String> {
        let r = Request::post(path).json(body).map_err(|e| e.to_string())?
            .send().await.map_err(|e| format!("the bridge is unreachable: {e}"))?;
        read(r).await
    }

    pub async fn sleep(ms: u32) { gloo_timers::future::TimeoutFuture::new(ms).await }
}

/// A native build exists only so that `cargo test` can run the model's tests. Nothing calls these.
#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    pub async fn get<T: DeserializeOwned>(_path: &str) -> Result<T, String> {
        Err("the explorer runs in a browser".into())
    }

    pub async fn post<B: Serialize, T: DeserializeOwned>(_path: &str, _body: &B) -> Result<T, String> {
        Err("the explorer runs in a browser".into())
    }

    pub async fn sleep(_ms: u32) { std::future::pending::<()>().await }
}

pub use imp::{get, post, sleep};
