use super::{Meter, Total, INPUT, READ, WRITE};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::Read,
    sync::{Arc, LazyLock},
    time::Duration,
};

pub const PRICE_URL: &str =
    "https://raw.githubusercontent.com/vrnrn/vorkspace/vorkspacev2/pricing/models.json";
const INCLUDED: &str = include_str!("../../../../pricing/models.json");
const MAX_BYTES: usize = 256 * 1024;
#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rates {
    pub input: f64,
    pub cached_input: f64,
    pub output: f64,
    /// Empty for OpenAI models without separate cache write prices.
    pub cache_write: BTreeMap<String, f64>,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tier {
    pub above_input_tokens: u64,
    #[serde(flatten)]
    pub rates: Rates,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub name: String,
    pub provider: String,
    pub long_context: Option<Tier>,
    #[serde(flatten)]
    pub rates: Rates,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Book {
    currency: String,
    unit_tokens: u64,
    pub as_of: String,
    tier: String,
    sources: BTreeMap<String, String>,
    pub models: BTreeMap<String, Model>,
}

#[derive(Debug, Clone)]
pub struct PriceSource {
    pub book: Arc<Book>,
    pub updated: Option<u64>,
    pub checked: Option<u64>,
}

impl Model {
    pub fn write_keys(&self) -> [&'static str; 2] {
        if self.provider == "anthropic" {
            ["5m", "1h"]
        } else {
            ["30m", "12h"]
        }
    }
    fn valid(&self) -> bool {
        let valid = |r: &Rates| {
            let price = |v: f64| v.is_finite() && v > 0. && v <= 10000.;
            let writes = if r.cache_write.is_empty() {
                self.provider == "openai"
            } else {
                r.cache_write.len() == 2
                    && self
                        .write_keys()
                        .iter()
                        .all(|k| r.cache_write.get(*k).is_some_and(|&v| price(v)))
            };
            price(r.input) && price(r.cached_input) && price(r.output) && writes
        };
        matches!(self.provider.as_str(), "openai" | "anthropic")
            && !self.name.trim().is_empty()
            && self.name.len() <= 90
            && !self.name.chars().any(char::is_control)
            && valid(&self.rates)
            && self.long_context.as_ref().is_none_or(|t| {
                t.above_input_tokens > 0
                    && valid(&t.rates)
                    && self.rates.cache_write.is_empty() == t.rates.cache_write.is_empty()
            })
    }
}

impl Book {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let invalid = "The model pricing file is invalid.";
        if raw.len() > MAX_BYTES {
            return Err(invalid.into());
        }
        let book: Book = serde_json::from_str(raw).map_err(|_| invalid)?;
        if book.currency != "USD"
            || book.unit_tokens != 1_000_000
            || book.tier != "standard"
            || book.as_of.len() != 10
            || !chrono::NaiveDate::parse_from_str(&book.as_of, "%Y-%m-%d")
                .is_ok_and(|d| d.to_string() == book.as_of)
            || book.models.is_empty()
            || book.models.len() > 512
            || book.models.iter().any(|(id, m)| {
                id.is_empty()
                    || id.len() > 128
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
                    || !m.valid()
            })
        {
            return Err(invalid.into());
        }
        Ok(book)
    }

    /// GitHub usually serves exactly the bundled file. Share the validated
    /// copy on each dashboard read, including after a successful refresh.
    pub(crate) fn from_cache(raw: &str) -> Option<Arc<Self>> {
        let bundled = Self::bundled();
        if raw == INCLUDED {
            return Some(bundled);
        }
        let saved = Self::parse(raw).ok()?;
        (saved.as_of >= bundled.as_of).then(|| Arc::new(saved))
    }

    pub fn bundled() -> Arc<Self> {
        static BUNDLED: LazyLock<Arc<Book>> = LazyLock::new(|| {
            Arc::new(Book::parse(INCLUDED).expect("validated bundled model prices"))
        });
        BUNDLED.clone()
    }

    pub fn model(&self, key: &str) -> Option<&Model> {
        let (key, _) = crate::catalog::split_context(key);
        self.models.get(key).or_else(|| {
            crate::catalog::dated_model_base(key).and_then(|base| self.models.get(base))
        })
    }

    pub fn quote(&self, provider: &str, key: &str, usage: &Meter, request_known: bool) -> Total {
        let mut total = Total {
            tokens: usage.tokens,
            ..Default::default()
        };
        let Some(model) = self.model(key).filter(|m| {
            matches!(
                (provider, m.provider.as_str()),
                ("codex", "openai") | ("claude", "anthropic")
            )
        }) else {
            total.unpriced = total.count();
            return total;
        };
        let prompt = total.tokens[INPUT]
            .saturating_add(total.tokens[READ])
            .saturating_add(total.tokens[WRITE]);
        let rates = match &model.long_context {
            Some(t) if prompt > t.above_input_tokens && request_known => &t.rates,
            Some(t) if prompt > t.above_input_tokens => {
                // A saved turn total might represent many short requests.
                // Do not apply a long-context premium to the entire turn.
                total.uncertain_tier = true;
                &model.rates
            }
            _ => &model.rates,
        };
        let [input, read, write, output] = usage.tokens;
        let write_cost = if write == 0 {
            0.
        } else if rates.cache_write.is_empty() {
            total.unpriced = write;
            0.
        } else {
            let [short, long] = model.write_keys();
            let extended = usage.extended_writes.min(write);
            rates.cache_write[short] * (write - extended) as f64
                + rates.cache_write[long] * extended as f64
        };
        total.cost = [
            rates.input * input as f64,
            rates.cached_input * read as f64,
            write_cost,
            rates.output * output as f64,
        ]
        .map(|v| v / self.unit_tokens as f64);
        total
    }

    /// Only the public rate file is requested. No session, model, usage
    /// information or credentials leave the app.
    pub fn download() -> Result<String, String> {
        Self::fetch(PRICE_URL)
    }

    fn fetch(url: &str) -> Result<String, String> {
        let response = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(8))
            .redirects(0)
            .build()
            .get(url)
            .call()
            .map_err(|_| "Couldn’t fetch model pricing from GitHub.")?;
        if response.status() != 200 {
            return Err("GitHub didn’t return a pricing file.".into());
        }
        let mut raw = String::new();
        response
            .into_reader()
            .take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut raw)
            .map_err(|_| "Couldn’t read the pricing file.")?;
        Self::parse(&raw)?;
        Ok(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    // Serve a single file over the real client. Only tests can supply a URL.
    fn download(status: &str, file: &str) -> Result<String, String> {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/pricing/models.json",
            socket.local_addr().unwrap()
        );
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (mut stream, _) = socket.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                assert_eq!(lines.next().unwrap(), "GET /pricing/models.json HTTP/1.1");
                for line in lines.take_while(|line| !line.is_empty()) {
                    let header = line.to_ascii_lowercase();
                    assert!(!header.starts_with("authorization:") && !header.starts_with("cookie:"));
                }
                write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",file.len()).unwrap();
                stream.write_all(file.as_bytes()).unwrap();
            });
            let result = Book::fetch(&url);
            server.join().unwrap();
            result
        })
    }

    #[test]
    fn fetch_accepts_new_models_and_rejects_redirects_corrupt_or_oversized_data() {
        let mut prices: serde_json::Value = serde_json::from_str(INCLUDED).unwrap();
        prices["models"]["new-model"] = prices["models"]["gpt-6.1-sol"].clone();
        let file = prices.to_string();
        let downloaded = download("200 OK", &file).unwrap();
        assert_eq!(downloaded, file);
        assert!(Book::parse(&downloaded)
            .unwrap()
            .model("new-model")
            .is_some());
        assert!(download("302 Found\r\nLocation: /other", &file).is_err());
        assert!(download("404 Not Found", &file).is_err());
        assert!(download("200 OK", "<html>not a price list</html>").is_err());
        let oversized = file.clone() + &" ".repeat(MAX_BYTES + 1 - file.len());
        assert!(download("200 OK", &oversized).is_err());
    }
}
