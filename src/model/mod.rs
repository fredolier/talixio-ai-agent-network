//! Les modèles : un format neutre, et un connecteur par famille d'API.

pub mod anthropic;
pub mod cli;
pub(crate) mod copied;
mod openai;
pub mod repair;
pub mod service;

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::ModelConfig;

pub use anthropic::Anthropic;
pub use openai::OpenAi;
pub use service::{Nature, Service, ServiceError, ServiceFail, ServiceRequest, ServiceResponse};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelRequest {
    /// Alias du modèle dans la configuration du maître.
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelResponse {
    pub message: Message,
    pub usage: Usage,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Block>,
    /// Le message tel que le fournisseur l'a renvoyé. Renvoyé à l'identique au même
    /// fournisseur : certains y gardent un état (raisonnement) qu'il ne faut pas perdre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text { text: String },
    ToolUse { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, content: String, is_error: bool },
    /// Une image jointe à une question (`data` : en base64).
    Image { media_type: String, data: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// Schéma JSON des arguments.
    pub parameters: Value,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output).saturating_add(self.cache_read).saturating_add(self.cache_write)
    }
}

impl Message {
    pub fn user(content: Vec<Block>) -> Self {
        Self { role: Role::User, content, raw: None }
    }

    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn tool_uses(&self) -> Vec<(String, String, Value)> {
        self.content
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { id, name, input } => Some((id.clone(), name.clone(), input.clone())),
                _ => None,
            })
            .collect()
    }
}

/// Un connecteur vers un modèle précis.
pub enum Provider {
    Anthropic(Anthropic),
    OpenAi(OpenAi),
    /// La commande `claude`, avec l'abonnement du compte du maître.
    ClaudeCode(cli::ClaudeCode),
}

impl Provider {
    /// `origin` : l'agent qui demande. Seul un connecteur qui tient une session par agent s'en sert.
    pub async fn complete(&self, origin: &str, request: &ModelRequest) -> Result<ModelResponse> {
        match self {
            Provider::ClaudeCode(p) => p.complete(origin, request).await,
            Provider::Anthropic(p) => p.complete(request).await,
            Provider::OpenAi(p) => p.complete(request).await,
        }
    }
}

/// Les modèles du maître, par alias. C'est ici, et seulement ici, que vivent les clés.
/// La table peut changer pendant que le maître tourne (un modèle activé depuis l'interface) :
/// un appel prend son connecteur sous le verrou, puis le relâche avant d'attendre le fournisseur.
pub struct Providers {
    http: reqwest::Client,
    table: std::sync::RwLock<Table>,
}

#[derive(Default)]
struct Table {
    by_alias: BTreeMap<String, std::sync::Arc<Provider>>,
    /// Les modèles qui ne tiennent pas une conversation.
    services: BTreeMap<String, std::sync::Arc<Service>>,
    /// Ce qu'on peut montrer de chaque modèle : jamais la clé, ni où elle est rangée.
    catalog: Vec<ModelInfo>,
    /// Daily caps and region of each conversation model.
    limits: BTreeMap<String, Limits>,
    /// Routes: aliases answered by the first allowed model of a list.
    routes: BTreeMap<String, crate::config::RouteConfig>,
    /// Each alias as it was declared, to build it again when its model is replaced.
    declared: BTreeMap<String, ModelConfig>,
    /// The models replaced (`provider/model` to the new model): the alias stays.
    replaced: BTreeMap<String, String>,
}

/// A model ready to be called, with what is shown of it.
struct Ready {
    connector: Connector,
    info: ModelInfo,
    limits: Limits,
}

enum Connector {
    Chat(std::sync::Arc<Provider>),
    Service(std::sync::Arc<Service>),
}

impl Table {
    fn put(&mut self, ready: Ready) {
        let alias = ready.info.alias.clone();
        self.catalog.retain(|m| m.alias != alias);
        self.limits.insert(alias.clone(), ready.limits);
        match ready.connector {
            Connector::Chat(provider) => drop(self.by_alias.insert(alias, provider)),
            Connector::Service(service) => drop(self.services.insert(alias, service)),
        }
        self.catalog.push(ready.info);
        self.catalog.sort_by(|a, b| a.alias.cmp(&b.alias));
    }
}

/// A replacement may itself be replaced; past this many steps the list goes round in circles.
const MAX_STEPS: usize = 5;

/// The models in the place of this one at this machine, in order: itself, what replaced it, what replaced that one…
fn successors(replaced: &BTreeMap<String, String>, host: &str, model: &str) -> Vec<String> {
    let mut chain = vec![model.to_string()];
    if let Some(provider) = crate::catalog::provider_at(host) {
        while let Some(next) = chain.last().and_then(|m| replaced.get(&crate::succession::key(&provider.id, m))).filter(|_| chain.len() <= MAX_STEPS) {
            chain.push(next.clone());
        }
    }
    chain
}

/// What a model may still take today, and where it is hosted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub calls_per_day: Option<u64>,
    pub tokens_per_day: Option<u64>,
    pub europe: bool,
}

/// Un modèle du maître tel que l'API le montre.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ModelInfo {
    pub alias: String,
    pub provider: String,
    pub model: String,
    /// Machine qui sert le modèle (sans chemin ni identifiants éventuels de l'adresse).
    pub host: String,
    pub effort: Option<String>,
    pub max_tokens: Option<u64>,
    /// Une clé est configurée (fichier ou variable d'environnement).
    pub has_key: bool,
    /// `llm`, `transcription`, `speech`, `image`, `embedding`, `forecast` ou `decision`.
    pub nature: String,
    /// `llm` : le modèle sait lire une image.
    pub vision: bool,
    /// The model that was asked for, when this one took its place (`succession`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

impl Providers {
    pub fn from_config(models: &BTreeMap<String, ModelConfig>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(600))
            // jamais d'autre adresse que celle de la configuration : ni requête rejouée ailleurs, ni clé qui suit
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let providers = Self { http, table: Default::default() };
        for (alias, cfg) in models {
            providers.add(alias, cfg, cfg.api_key()?)?;
        }
        Ok(providers)
    }

    /// Ajoute un modèle. Refusé si l'alias existe déjà : on ne remplace pas un modèle en service.
    pub fn add(&self, alias: &str, cfg: &ModelConfig, key: String) -> Result<()> {
        let replaced = self.table.read().unwrap().replaced.clone();
        let ready = self.build(alias, cfg, key, &replaced)?;
        let mut table = self.table.write().unwrap();
        if table.catalog.iter().any(|m| m.alias == alias) || table.routes.contains_key(alias) {
            bail!("un modèle porte déjà l'alias « {alias} »");
        }
        table.declared.insert(alias.to_string(), cfg.clone());
        table.put(ready);
        Ok(())
    }

    /// Changes which models are replaced, and builds again the aliases it touches; all of them, or none.
    pub fn replace(&self, replaced: BTreeMap<String, String>) -> Result<()> {
        let (declared, shown) = {
            let table = self.table.read().unwrap();
            (table.declared.clone(), table.catalog.clone())
        };
        let mut ready = Vec::new();
        for info in &shown {
            let Some(cfg) = declared.get(&info.alias) else { continue };
            if successors(&replaced, &info.host, &cfg.model).last() != Some(&info.model) {
                ready.push(self.build(&info.alias, cfg, cfg.api_key()?, &replaced)?);
            }
        }
        let mut table = self.table.write().unwrap();
        table.replaced = replaced;
        for item in ready {
            // an alias removed meanwhile does not come back
            if table.declared.contains_key(&item.info.alias) {
                table.put(item);
            }
        }
        Ok(())
    }

    /// The models of the catalogue's providers behind the aliases, each once: `(provider, model)`.
    pub fn in_use(&self) -> Vec<(String, String)> {
        self.followed(|chain| chain.last().cloned().into_iter().collect())
    }

    /// The same, with those that were asked for and replaced since.
    pub fn configured(&self) -> Vec<(String, String)> {
        self.followed(|chain| chain)
    }

    fn followed(&self, pick: impl Fn(Vec<String>) -> Vec<String>) -> Vec<(String, String)> {
        let table = self.table.read().unwrap();
        let mut out = Vec::new();
        for info in &table.catalog {
            // a model of this machine, or behind the `claude` command, follows its own versions
            let Some(provider) = crate::catalog::provider_at(&info.host).filter(|p| p.trust != "L" && !p.cli()) else { continue };
            let Some(cfg) = table.declared.get(&info.alias) else { continue };
            for model in pick(successors(&table.replaced, &info.host, &cfg.model)) {
                let item = (provider.id.clone(), model);
                if !out.contains(&item) {
                    out.push(item);
                }
            }
        }
        out
    }

    /// The aliases that were given this model of this provider, replaced since or not.
    pub fn aliases_of(&self, provider: &str, model: &str) -> Vec<String> {
        let table = self.table.read().unwrap();
        let of = |info: &&ModelInfo| {
            crate::catalog::provider_at(&info.host).is_some_and(|p| p.id == provider)
                && table.declared.get(&info.alias).is_some_and(|cfg| successors(&table.replaced, &info.host, &cfg.model).iter().any(|m| m == model))
        };
        table.catalog.iter().filter(of).map(|info| info.alias.clone()).collect()
    }

    /// The connector of a declared model, with the model that took its place if it was replaced.
    fn build(&self, alias: &str, cfg: &ModelConfig, key: String, replaced: &BTreeMap<String, String>) -> Result<Ready> {
        let nature = match cfg.nature.as_deref() {
            None => Nature::Llm,
            Some(name) => Nature::parse(name).ok_or_else(|| anyhow!("modèle « {alias} » : nature inconnue « {name} »"))?,
        };
        if cfg.vision && nature != Nature::Llm {
            bail!("modèle « {alias} » : `vision` ne vaut que pour un modèle de nature llm");
        }
        let default_url = match cfg.provider.as_str() {
            "anthropic" => "https://api.anthropic.com",
            "elevenlabs" => "https://api.elevenlabs.io",
            // pas d'adresse : c'est la commande `claude` de la machine du maître qui appelle
            "claude-code" => "claude://claude-code.invalid",
            _ => "https://api.openai.com",
        };
        let host = reqwest::Url::parse(cfg.base_url.as_deref().unwrap_or(default_url))
            .ok()
            .and_then(|u| u.host_str().map(|h| match u.port() { Some(p) => format!("{h}:{p}"), None => h.to_string() }))
            .unwrap_or_default();
        let model = successors(replaced, &host, &cfg.model).pop().unwrap_or_else(|| cfg.model.clone());
        let asked = &cfg.model;
        let cfg = &ModelConfig { model: model.clone(), ..cfg.clone() };
        let info = ModelInfo {
            alias: alias.to_string(),
            provider: cfg.provider.clone(),
            model: cfg.model.clone(),
            host,
            effort: cfg.effort.clone(),
            max_tokens: cfg.max_tokens,
            has_key: !key.is_empty(),
            nature: nature.as_str().to_string(),
            vision: cfg.vision,
            replaces: (*asked != model).then(|| asked.clone()),
        };
        let connector = if nature != Nature::Llm {
            Connector::Service(std::sync::Arc::new(Service::new(self.http.clone(), cfg, key, nature).with_context(|| format!("modèle « {alias} »"))?))
        } else {
            Connector::Chat(std::sync::Arc::new(match cfg.provider.as_str() {
                "anthropic" => Provider::Anthropic(Anthropic::new(self.http.clone(), cfg, key)?),
                // OpenAI, Gemini, Mistral, Ollama, vLLM, OpenRouter… : la même API, une autre adresse
                "openai" => Provider::OpenAi(OpenAi::new(self.http.clone(), cfg, key)?),
                "claude-code" => Provider::ClaudeCode(cli::ClaudeCode::new(cfg).with_context(|| format!("modèle « {alias} »"))?),
                other => bail!("modèle « {alias} » : fournisseur inconnu « {other} » (anthropic, openai ou claude-code)"),
            }))
        };
        let limits = Limits {
            calls_per_day: cfg.max_calls_per_day,
            tokens_per_day: cfg.max_tokens_per_day,
            // the subscription's `claude` answers from Anthropic, outside Europe
            europe: cfg.europe.unwrap_or(cfg.provider != "claude-code" && crate::catalog::europe_at(&info.host)),
        };
        Ok(Ready { connector, info, limits })
    }

    /// Retire un modèle : les appels en cours finissent, les suivants sont refusés.
    pub fn remove(&self, alias: &str) -> bool {
        let mut table = self.table.write().unwrap();
        let known = table.catalog.iter().any(|m| m.alias == alias);
        table.catalog.retain(|m| m.alias != alias);
        table.by_alias.remove(alias);
        table.services.remove(alias);
        table.limits.remove(alias);
        table.declared.remove(alias);
        known
    }

    pub fn catalog(&self) -> Vec<ModelInfo> {
        self.table.read().unwrap().catalog.clone()
    }

    pub fn aliases(&self) -> Vec<String> {
        let table = self.table.read().unwrap();
        table.catalog.iter().map(|m| m.alias.clone()).chain(table.routes.keys().cloned()).collect()
    }

    /// La nature de chaque modèle, telle qu'on la dit aux agents (`vision` : un llm qui lit les images).
    /// A route is a conversation model to the agents.
    pub fn natures(&self) -> BTreeMap<String, String> {
        let table = self.table.read().unwrap();
        let mut natures: BTreeMap<String, String> =
            table.catalog.iter().map(|m| (m.alias.clone(), if m.vision { "vision".to_string() } else { m.nature.clone() })).collect();
        natures.extend(table.routes.keys().map(|r| (r.clone(), "llm".to_string())));
        natures
    }

    /// Sets the routes (from the configuration, checked there). A route's models must exist now.
    pub fn set_routes(&self, routes: &BTreeMap<String, crate::config::RouteConfig>) -> Result<()> {
        let mut table = self.table.write().unwrap();
        for (name, route) in routes {
            if table.catalog.iter().any(|m| m.alias == *name) {
                bail!("route « {name} » : a model has this alias");
            }
            if let Some(missing) = route.models.iter().find(|a| !table.by_alias.contains_key(*a)) {
                bail!("route « {name} » : no conversation model « {missing} »");
            }
        }
        table.routes = routes.clone();
        Ok(())
    }

    /// The routes, for the API: name, models in order, whether Europe only.
    pub fn routes(&self) -> BTreeMap<String, crate::config::RouteConfig> {
        self.table.read().unwrap().routes.clone()
    }

    /// Who may answer a call to this alias, in order, with each one's limits: the alias itself,
    /// or a route's models (only the European ones for a route that says so; those removed
    /// since are left out). `None`: neither a model nor a route.
    pub fn candidates(&self, alias: &str) -> Option<(bool, Vec<(String, Limits)>)> {
        let table = self.table.read().unwrap();
        if let Some(route) = table.routes.get(alias) {
            let list = route
                .models
                .iter()
                .filter(|a| table.by_alias.contains_key(*a))
                .filter_map(|a| table.limits.get(a).map(|l| (a.clone(), l.clone())))
                .filter(|(_, l)| !route.europe_only || l.europe)
                .collect();
            return Some((true, list));
        }
        table.limits.get(alias).map(|l| (false, vec![(alias.to_string(), l.clone())]))
    }

    /// Appelle un modèle de service. La nature demandée doit être celle du modèle.
    pub async fn service(&self, request: &ServiceRequest) -> Result<ServiceResponse, ServiceError> {
        let service = {
            let table = self.table.read().unwrap();
            table.services.get(&request.model).cloned().ok_or_else(|| {
                ServiceError::Refused(match table.by_alias.contains_key(&request.model) {
                    true => "ce modèle tient une conversation : il ne rend pas ce service".to_string(),
                    false => "modèle inconnu".to_string(),
                })
            })?
        };
        service.call(&request.input).await
    }

    pub async fn complete(&self, origin: &str, request: &ModelRequest) -> Result<ModelResponse> {
        let provider = self.table.read().unwrap().by_alias.get(&request.model).cloned();
        let provider = provider.ok_or_else(|| anyhow!("modèle inconnu : « {} »", request.model))?;
        provider.complete(origin, request).await
    }
}

/// Why a model may not take another call today, if it may not: its daily caps against what the
/// master counted today for it.
pub fn over_cap(limits: &Limits, today: Option<&crate::store::SpendLine>) -> Option<String> {
    let (calls, tokens) = today.map_or((0, 0), |l| (l.calls, l.input + l.output));
    if limits.calls_per_day.is_some_and(|cap| calls >= cap) {
        return Some(format!("{calls} calls today, cap {}", limits.calls_per_day.unwrap_or(0)));
    }
    if limits.tokens_per_day.is_some_and(|cap| tokens >= cap) {
        return Some(format!("{tokens} tokens today, cap {}", limits.tokens_per_day.unwrap_or(0)));
    }
    None
}

/// Envoi JSON avec nouvelles tentatives sur 429, 5xx et erreurs de connexion. A connection kept open that the
/// provider closes just as it is used again counts among these: seen in the middle of a mission, it cost the agent its turn.
pub(crate) async fn post_json(
    http: &reqwest::Client,
    url: &str,
    headers: &reqwest::header::HeaderMap,
    body: &Value,
) -> Result<Value> {
    const ATTEMPTS: u32 = 3;
    let mut attempt = 1;
    loop {
        let sent = http.post(url).headers(headers.clone()).json(body).send().await;
        let (error, retry_after) = match sent {
            Ok(resp) => {
                let status = resp.status();
                let retry_after = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok());
                let text = match resp.text().await {
                    Ok(text) if status.is_success() => return serde_json::from_str(&text).map_err(|e| anyhow!("réponse illisible du modèle : {e}")),
                    Ok(text) => text,
                    Err(_) => String::new(),
                };
                let detail = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                    .unwrap_or_else(|| text.chars().take(500).collect());
                let error = anyhow!("erreur du modèle (HTTP {}) : {detail}", status.as_u16());
                let retryable = status.as_u16() == 429 || status.as_u16() == 408 || status.is_server_error()
                    // an answer cut on the way: its status said yes, its text never came
                    || status.is_success();
                if !retryable {
                    return Err(error);
                }
                (error, retry_after)
            }
            // sans l'adresse appelée : elle peut porter un secret en paramètre
            Err(e) if e.is_connect() || e.is_timeout() || e.is_request() => (anyhow!("modèle injoignable : {}", e.without_url()), None),
            Err(e) => return Err(anyhow!("appel du modèle : {}", e.without_url())),
        };
        if attempt >= ATTEMPTS {
            return Err(error);
        }
        let delay = retry_after.unwrap_or(1 << attempt).min(30);
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        attempt += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connection the provider closes without a word, then an answer cut short: the call is made again.
    #[tokio::test]
    async fn a_call_lost_on_the_way_is_made_again() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for answer in ["", "HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"ok\"", "HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"ok\":true}"] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 4096]).await;
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        let answer = post_json(&reqwest::Client::new(), &url, &Default::default(), &serde_json::json!({})).await.unwrap();
        assert_eq!(answer, serde_json::json!({ "ok": true }));
        server.await.unwrap();
    }
}
