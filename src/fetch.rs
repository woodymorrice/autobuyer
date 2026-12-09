//! HTTP fetching with a minimum pause between requests.

use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use reqwest::blocking::{Client, RequestBuilder};

use crate::config::FetchConfig;

pub struct Fetcher {
    client: Client,
    delay: Duration,
    last_request: Option<Instant>,
}

impl Fetcher {
    pub fn new(config: &FetchConfig) -> Result<Self> {
        let client = Client::builder()
            .user_agent(&config.user_agent)
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            client,
            delay: Duration::from_millis(config.delay_ms),
            last_request: None,
        })
    }

    /// Fetches `url` as text, first waiting out whatever remains of the delay since the last
    /// request. Non-success HTTP statuses are errors.
    pub fn get(&mut self, url: &str) -> Result<String> {
        self.wait_turn();
        let request = self.client.get(url);
        Self::send(request, url)
    }

    /// Posts `form` to `url` as an HTML form and returns the response text. Waits like
    /// [`Fetcher::get`].
    pub fn post_form(&mut self, url: &str, form: &[(&str, &str)]) -> Result<String> {
        self.wait_turn();
        let request = self.client.post(url).form(form);
        Self::send(request, url)
    }

    fn wait_turn(&mut self) {
        if let Some(last) = self.last_request
            && let Some(remaining) = self.delay.checked_sub(last.elapsed())
        {
            thread::sleep(remaining);
        }
        self.last_request = Some(Instant::now());
    }

    fn send(request: RequestBuilder, url: &str) -> Result<String> {
        let response = request
            .send()
            .with_context(|| format!("requesting {url}"))?
            .error_for_status()
            .with_context(|| format!("requesting {url}"))?;
        response
            .text()
            .with_context(|| format!("reading body of {url}"))
    }
}
