//! The models that stop, and what replaces them.
//!
//! Providers retire models. Once a day the master asks a model inventory (`[inventory]`, the check route of Talixio Cloud
//! Inventory) about its models: only names and prices are sent, and which ones serve. It is also told what the master is made of
//! (`components.rs`), for the published security flaws. The answer gives the current prices, the end dates and what
//! replaces each model. An agent holds an alias, never a model: the alias stays, the model behind it changes, for every
//! agent at once and without a restart.
//!
//! A model in use is replaced by itself when the inventory says the replacement is equivalent (same provider, same region,
//! same abilities, a close price) and its day has come. Otherwise the person is asked, through the approvals; without an
//! answer, the suggestion is used once the model has stopped for a day. Either way only if it is `harmless`: a model that
//! costs clearly more, or whose price or region is not known, is never used without a yes. Then nothing is replaced, the
//! journal says so, and what uses the model fails. Every change is told in the journal and can be undone.
//!
//! The answer comes from outside. It can only name models of the provider asked about, never an address or a key, and what it
//! proposes is checked again here (`fits`). Without an inventory, the end dates of the catalogue serve, and the person is
//! always asked. When the inventory does not answer, its last answer stays in use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::catalog;
use crate::model::Providers;
use crate::node::Node;

const CHECK: &str = "/api/v1/models/check";
const SOFTWARE: &str = "/api/v1/software";
const DAY: u64 = 86_400;
/// Asked about only this many days before the end: earlier, the answer may still change.
const ASK_DAYS: u64 = 30;
/// Without an answer, asked again after this many days.
const ASK_AGAIN_DAYS: u64 = 3;
/// Without the person's yes, a replacement costs at most this many times the old price (the inventory's own limit).
const PRICE_LIMIT: f64 = 1.25;
/// An answer is a few hundred kilobytes at most.
const MAX_ANSWER: usize = 4 << 20;
/// Models kept from one answer, and choices kept for one model.
const MAX_FOUND: usize = 1_000;
const MAX_CHOICES: usize = 10;

/// `[inventory]` in the master's configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryConfig {
    /// Address of the inventory, in https (or on this machine).
    pub url: String,
    /// A file holding a read-only key of the inventory.
    pub key_file: Option<PathBuf>,
    /// What to do when an equivalent exists: `auto` (replace, then tell) or `ask`.
    #[serde(default)]
    pub switch: Switch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    #[default]
    Auto,
    Ask,
}

impl InventoryConfig {
    pub fn validate(&self) -> Result<()> {
        if !reqwest::Url::parse(&self.url).is_ok_and(|url| {
            let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
            url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none() && (url.scheme() == "https" || (local && url.scheme() == "http"))
        }) {
            bail!("[inventory] url: an https address (or http on this machine), without credentials");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    pub output: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub model: String,
    pub price: Option<Price>,
}

/// What is known of one model.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub provider: String,
    pub model: String,
    /// It stops, or has stopped.
    pub stops: bool,
    pub ended: bool,
    /// `YYYY-MM-DD`.
    pub ends: Option<String>,
    pub price: Option<Price>,
    pub suggested: Option<String>,
    /// The inventory calls the suggestion equivalent, and would switch from that day.
    pub auto: bool,
    pub from: Option<String>,
    pub choices: Vec<Choice>,
}

/// What was decided for one model. `to` absent: the person keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub to: Option<String>,
    pub at: u64,
    /// `auto`, `stopped` (nobody had answered) or `person`.
    pub by: String,
}

/// `succession.json` in the state directory. Keys: `provider/model`, in lower case.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub read_at: u64,
    pub error: String,
    pub found: BTreeMap<String, Finding>,
    pub decided: BTreeMap<String, Decision>,
    /// When the person was last asked about a model.
    pub asked: BTreeMap<String, u64>,
}

/// One change of the saved state at a time.
static CHANGES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn key(provider: &str, model: &str) -> String {
    format!("{provider}/{}", model.to_ascii_lowercase())
}

fn file(state_dir: &Path) -> PathBuf {
    state_dir.join("succession.json")
}

pub fn load(state_dir: &Path) -> Saved {
    std::fs::read_to_string(file(state_dir)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save(state_dir: &Path, saved: &Saved) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?;
    crate::connect::write_private(&file(state_dir), &text).map_err(|detail| {
        eprintln!("model succession: {detail}");
        "the master could not write its state directory (detail in its error output)".to_string()
    })
}

fn date(now: u64) -> String {
    crate::missions::date(now / DAY)
}

fn is_day(text: &str) -> bool {
    text.len() == 10 && text.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

// ---- reading the inventory ----

/// One line of the answer, with only what is used here and in the shape expected.
fn finding(line: &Value) -> Option<Finding> {
    let name = |v: &Value| v.as_str().filter(|m| crate::connect::model_name(m)).map(str::to_string);
    let day = |v: &Value| v.as_str().filter(|d| is_day(d)).map(str::to_string);
    let price = |v: &Value| {
        let part = |k: &str| v[k].as_f64().or_else(|| v[k].as_str()?.parse().ok()).filter(|p| (0.0..=100_000.0).contains(p));
        Some(Price { input: part("price_in")?, output: part("price_out")? })
    };
    let replacement = &line["replacement"];
    let mut choices: Vec<Choice> = Vec::new();
    for item in std::iter::once(replacement).chain(replacement["alternatives"].as_array().into_iter().flatten()) {
        if let Some(model) = name(&item["model"]).filter(|m| choices.len() < MAX_CHOICES && !choices.iter().any(|c| c.model == *m)) {
            choices.push(Choice { model, price: price(&item["usd"]) });
        }
    }
    // the inventory knows nothing of it, or its sources disagree: the catalogue is asked
    let verdict = line["verdict"].as_str().filter(|v| !["unknown", "verify"].contains(v))?;
    Some(Finding {
        provider: line["provider"].as_str().filter(|p| catalog::provider(p).is_some())?.to_string(),
        model: name(&line["model"])?,
        stops: matches!(verdict, "ended" | "retiring"),
        ended: verdict == "ended",
        ends: day(&line["ends_on"]),
        price: price(&line["usd"]),
        suggested: name(&replacement["model"]),
        auto: replacement["auto"] == true,
        from: day(&replacement["switch_on"]),
        choices,
    })
}

/// Sends to one route of the inventory, with its key.
async fn send(cfg: &InventoryConfig, route: &str, body: &Value) -> Result<reqwest::Response, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        // the key goes to the configured address only
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client.post(format!("{}{route}", cfg.url.trim_end_matches('/'))).json(body);
    if let Some(path) = &cfg.key_file {
        let key = std::fs::read_to_string(path).map_err(|e| {
            eprintln!("model inventory: {}: {e}", path.display());
            "its key file cannot be read".to_string()
        })?;
        request = request.bearer_auth(key.trim());
    }
    request.send().await.map_err(|e| format!("unreachable: {}", e.without_url()))
}

fn refused(response: &reqwest::Response) -> String {
    format!("it answered HTTP {}", response.status().as_u16())
}

/// Says what this master is made of. An inventory too old to know the route is left alone.
async fn tell_components(cfg: &InventoryConfig) -> Result<(), String> {
    let response = send(cfg, SOFTWARE, &crate::components::list()?).await?;
    if response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(());
    }
    Err(refused(&response))
}

/// Asks the inventory about these models. Only what was asked about is kept from its answer.
async fn ask(cfg: &InventoryConfig, models: &[Value]) -> Result<BTreeMap<String, Finding>, String> {
    let mut response = send(cfg, CHECK, &json!({ "models": models })).await?;
    if !response.status().is_success() {
        return Err(refused(&response));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("answer cut: {}", e.without_url()))? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_ANSWER {
            return Err("answer too large".into());
        }
    }
    let answer: Value = serde_json::from_slice(&body).map_err(|_| "unexpected answer".to_string())?;
    let lines = answer["data"]["findings"].as_array().ok_or("unexpected answer")?;
    let asked: std::collections::BTreeSet<String> = models.iter().map(|m| key(m["provider"].as_str().unwrap_or(""), m["model"].as_str().unwrap_or(""))).collect();
    Ok(lines.iter().filter_map(finding).map(|f| (key(&f.provider, &f.model), f)).filter(|(k, _)| asked.contains(k)).take(MAX_FOUND).collect())
}

// ---- what is known without an inventory ----

/// What the catalogue itself says of a model that stops: its date, and the models of the same provider and kind.
fn from_catalog(provider: &str, model: &str) -> Option<Finding> {
    let entry = catalog::model(provider, model).filter(|m| m.deprecated)?;
    let choices: Vec<Choice> = catalog::alternatives(entry)
        .into_iter()
        .filter(|m| same_place(provider, model, &m.id))
        .take(MAX_CHOICES)
        .map(|m| Choice { model: m.id.clone(), price: m.price_in.zip(m.price_out).map(|(input, output)| Price { input, output }) })
        .collect();
    Some(Finding {
        provider: provider.to_string(),
        model: entry.id.clone(),
        stops: true,
        ended: false,
        ends: entry.ends.clone(),
        price: None,
        suggested: choices.first().map(|c| c.model.clone()),
        auto: false,
        from: None,
        choices,
    })
}

fn known(saved: &Saved, provider: &str, model: &str) -> Option<Finding> {
    match saved.found.get(&key(provider, model)) {
        Some(found) if found.stops => Some(found.clone()),
        // the inventory knows the model and does not say it stops: it is fresher than the catalogue
        Some(_) => None,
        None => from_catalog(provider, model),
    }
}

/// At AKI.IO only the models tagged TL5 are processed in Germany: one of them is never replaced by another kind.
fn same_place(provider: &str, old: &str, new: &str) -> bool {
    provider != "aki" || !german(old) || german(new)
}

fn german(model: &str) -> bool {
    model.to_ascii_lowercase().ends_with("-tl5")
}

/// May this model take the place of the one that stops? One of the choices, processed in the same place, that the master
/// calls the same way. Never for an embedding model: every vector would have to be computed again.
fn fits(finding: &Finding, new: &str) -> bool {
    let Some(provider) = catalog::provider(&finding.provider) else { return false };
    let shape = |model: &str| catalog::declaration(provider, model);
    finding.choices.iter().any(|c| c.model == new)
        && same_place(&finding.provider, &finding.model, new)
        && match (shape(&finding.model), shape(new)) {
            (Some((_, "embedding", _)), _) => false,
            // a model that reads images is not replaced by one that does not
            (Some((api, nature, sees)), Some((new_api, new_nature, new_sees))) => api == new_api && nature == new_nature && (new_sees || !sees),
            _ => false,
        }
}

/// May it be used without the person's yes? It fits, both models are processed in a region that is known and the same, and
/// its price is known and not clearly higher.
fn harmless(f: &Finding, new: &str) -> bool {
    // a reseller sends each model where it wants; at AKI.IO, only TL5 says where
    let region_known = catalog::provider(&f.provider).is_some_and(|p| !p.reseller) && (f.provider != "aki" || german(&f.model));
    let listed = |model: &str| catalog::model(&f.provider, model).and_then(|m| Some(Price { input: m.price_in?, output: m.price_out? }));
    let old = f.price.or_else(|| listed(&f.model));
    let price = f.choices.iter().find(|c| c.model == new).and_then(|c| c.price).or_else(|| listed(new));
    let close = old.zip(price).is_some_and(|(old, new)| new.input <= old.input * PRICE_LIMIT && new.output <= old.output * PRICE_LIMIT);
    fits(f, new) && region_known && close
}

// ---- replacing ----

/// The replacements in force, for the table of models.
fn replacements(saved: &Saved) -> BTreeMap<String, String> {
    saved.decided.iter().filter_map(|(k, d)| d.to.clone().map(|to| (k.clone(), to))).collect()
}

/// At startup: the models already replaced stay replaced.
pub fn install(providers: &Providers, state_dir: &Path) -> Result<()> {
    providers.replace(replacements(&load(state_dir)))
}

/// Writes a decision and applies it at once. Nothing is kept if the table refuses it.
fn decide(node: &Node, saved: &mut Saved, k: &str, to: Option<String>, by: &str, now: u64) -> Result<(), String> {
    let providers = node.providers.as_ref().ok_or("only the master holds models")?;
    let mut next = saved.clone();
    next.decided.insert(k.to_string(), Decision { to, at: now, by: by.to_string() });
    providers.replace(replacements(&next)).map_err(|e| format!("{e:#}"))?;
    if let Err(e) = save(&node.state_dir, &next) {
        let _ = providers.replace(replacements(saved));
        return Err(e);
    }
    *saved = next;
    Ok(())
}

/// A question for the person: which model stops, and what is suggested.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub provider: String,
    pub model: String,
    pub to: String,
    pub ends: Option<String>,
    /// The suggestion would never be used without a yes.
    pub needs_yes: bool,
}

fn when(ends: &Option<String>) -> String {
    ends.as_deref().map_or("soon (no date given)".to_string(), |d| format!("on {d}"))
}

/// Once a day: reads the inventory, replaces what has an equivalent, and gives back what to ask the person.
pub async fn tick(node: &Node, cfg: Option<&InventoryConfig>, now: u64) -> Result<Vec<Question>, String> {
    let providers = node.providers.as_ref().ok_or("only the master holds models")?;
    let _guard = CHANGES.lock().await;
    let mut saved = load(&node.state_dir);
    if let Some(cfg) = cfg {
        match ask(cfg, &to_check(providers)).await {
            Ok(found) => {
                (saved.found, saved.read_at, saved.error) = (found, now, String::new());
                if let Err(e) = tell_components(cfg).await {
                    node.emit("status", format!("the model inventory did not take the list of what the master is made of: {}", crate::clean(&e, 200, false)));
                }
            }
            Err(e) => {
                saved.error = crate::clean(&e, 200, false);
                node.emit("status", format!("model inventory not read ({}): its last answer stays in use", saved.error));
            }
        }
    }
    let today = date(now);
    let mut questions = Vec::new();
    for (provider, model) in providers.in_use() {
        let k = key(&provider, &model);
        let Some(f) = known(&saved, &provider, &model).filter(|_| !saved.decided.contains_key(&k)) else { continue };
        let suggested = f.suggested.clone().filter(|to| fits(&f, to));
        let aliases = providers.aliases_of(&provider, &model).join(", ");
        let sure = suggested.as_ref().is_some_and(|to| harmless(&f, to));
        // stopped for a day at least
        let over = f.ended || f.ends.as_ref().is_some_and(|ends| *ends < today);
        if let Some(to) = suggested.clone().filter(|_| sure && f.auto && cfg.is_some_and(|c| c.switch == Switch::Auto)) {
            if over || f.from.as_ref().is_some_and(|from| *from <= today) {
                decide(node, &mut saved, &k, Some(to.clone()), "auto", now)?;
                node.emit("status", format!("model replaced: « {model} » stops {}; {aliases} now uses « {to} », equivalent and from the same provider. To go back: page « Models »", when(&f.ends)));
            }
            continue;
        }
        match suggested {
            Some(to) if over && sure => {
                decide(node, &mut saved, &k, Some(to.clone()), "stopped", now)?;
                node.emit("status", format!("model replaced: « {model} » has stopped and nobody had chosen; {aliases} now uses « {to} ». To choose another: page « Models »"));
            }
            _ if f.ends.as_ref().is_some_and(|ends| *ends > date(now + ASK_DAYS * DAY)) => {}
            _ if saved.asked.get(&k).is_some_and(|at| now < at + ASK_AGAIN_DAYS * DAY) => {}
            Some(to) => {
                saved.asked.insert(k, now);
                node.emit("status", if over {
                    format!("« {model} » has stopped and nothing replaces it: « {to} » is not sure to stay in the same region at a close price, which takes your yes. What uses {aliases} fails until you choose, page « Models »")
                } else {
                    format!("« {model} » ({aliases}) stops {}: choose what replaces it, page « Models ». Suggested: « {to} »", when(&f.ends))
                });
                questions.push(Question { provider, model, to, ends: f.ends, needs_yes: !sure });
            }
            None => {
                saved.asked.insert(k, now);
                node.emit("status", format!("« {model} » ({aliases}) stops {} and nothing can take its place by itself: enable another model, page « Models »", when(&f.ends)));
            }
        }
    }
    save(&node.state_dir, &saved)?;
    Ok(questions)
}

/// Names and prices: the catalogue's models and those in use, marked `used`. Nothing else leaves.
fn to_check(providers: &Providers) -> Vec<Value> {
    let mut out: BTreeMap<String, Value> = catalog::checkable()
        .map(|m| {
            let mut line = json!({ "provider": m.provider, "model": m.id, "kind": m.nature });
            for (name, price) in [("price_in", m.price_in), ("price_out", m.price_out)] {
                if let Some(price) = price {
                    line[name] = json!(price);
                }
            }
            (key(&m.provider, &m.id), line)
        })
        .collect();
    for (provider, model) in providers.in_use() {
        out.entry(key(&provider, &model)).or_insert_with(|| json!({ "provider": provider, "model": model }))["used"] = json!(true);
    }
    out.into_values().collect()
}

/// The person's choice: one of the models proposed, or none to keep (or take back) the one that stops.
pub async fn choose(node: &Node, provider: &str, model: &str, to: Option<&str>, by: &str) -> Result<Value, String> {
    let _guard = CHANGES.lock().await;
    let mut saved = load(&node.state_dir);
    let k = key(provider, model);
    let found = known(&saved, provider, model);
    match to {
        Some(to) if !found.as_ref().is_some_and(|f| fits(f, to)) => return Err("choose one of the models proposed".into()),
        None if found.is_none() && !saved.decided.contains_key(&k) => return Err("this model does not stop and was not replaced".into()),
        _ => {}
    }
    decide(node, &mut saved, &k, to.map(str::to_string), "person", crate::now_ms() / 1000)?;
    let what = to.map_or("kept".to_string(), |to| format!("replaced by « {to} »"));
    node.emit("status", format!("model « {} » {what} by « {} »", crate::clean(model, 80, false), crate::clean(by, 40, false)));
    Ok(json!({ "model": model, "to": to }))
}

/// Asks the person through the approvals (Talixio AI Assistant shows them): yes takes the suggestion, no keeps the model.
/// Without an answer, the question comes back the next day.
async fn question(node: Arc<Node>, q: Question) {
    let caution = if q.needs_yes { " It costs clearly more, or its price or region is not known: it is never used without your yes." } else { "" };
    let ask = crate::approvals::Ask {
        agent: "master".into(),
        program: "replace-model".into(),
        args: vec![q.model.clone(), q.to.clone()],
        reason: format!("The provider stops « {} » {}. Yes: the agents that use it move to « {} », from the same provider.{caution} No: it is kept until it stops. Other choices: page « Models » of the fleet.", q.model, when(&q.ends), q.to),
    };
    let answer = node.approval(ask).await;
    let to = match &answer {
        Ok(()) => Some(q.to.as_str()),
        Err(e) if e.starts_with(crate::approvals::REFUSED) => None,
        Err(_) => return,
    };
    // meanwhile the person may have chosen on the page: that choice stays
    if load(&node.state_dir).decided.contains_key(&key(&q.provider, &q.model)) {
        return;
    }
    if let Err(e) = choose(&node, &q.provider, &q.model, to, "approval").await {
        node.emit("status", format!("model « {} » not replaced: {e}", q.model));
    }
}

/// Every day, from the start of the master.
pub async fn run(node: Arc<Node>, cfg: Option<InventoryConfig>) {
    loop {
        match tick(&node, cfg.as_ref(), crate::now_ms() / 1000).await {
            Ok(questions) => questions.into_iter().for_each(|q| drop(tokio::spawn(question(node.clone(), q)))),
            Err(e) => node.emit("status", format!("models that stop: {e}")),
        }
        tokio::time::sleep(Duration::from_secs(DAY)).await;
    }
}

// ---- for the page ----

/// The models in use that stop, and those replaced; with the inventory's state.
pub fn view(node: &Node) -> Value {
    let saved = load(&node.state_dir);
    let Some(providers) = &node.providers else { return Value::Null };
    let mut items = Vec::new();
    for (provider, model) in providers.configured() {
        let k = key(&provider, &model);
        let (found, decided) = (known(&saved, &provider, &model), saved.decided.get(&k));
        if found.is_none() && decided.is_none() {
            continue;
        }
        let choices: Vec<&Choice> = found.iter().flat_map(|f| f.choices.iter().filter(|c| fits(f, &c.model))).collect();
        items.push(json!({
            "provider": provider, "model": model, "ends": found.as_ref().and_then(|f| f.ends.clone()), "choices": choices,
            "suggested": found.as_ref().and_then(|f| f.suggested.clone()), "auto": found.as_ref().is_some_and(|f| f.auto && f.suggested.as_ref().is_some_and(|to| harmless(f, to))),
            "from": found.as_ref().and_then(|f| f.from.clone()), "decided": decided, "aliases": providers.aliases_of(&provider, &model),
        }));
    }
    json!({ "read_at": saved.read_at, "error": saved.error, "items": items })
}

/// The catalogue as the page shows it: with the inventory's prices and end dates.
pub fn mark(state_dir: &Path, view: &mut Value) {
    let saved = load(state_dir);
    for line in view["catalog"].as_array_mut().into_iter().flatten() {
        let Some(found) = saved.found.get(&key(line["provider"].as_str().unwrap_or(""), line["id"].as_str().unwrap_or(""))) else { continue };
        if let Some(price) = found.price.filter(|_| line["price_in"].is_number()) {
            (line["price_in"], line["price_out"], line["estimated"]) = (json!(price.input), json!(price.output), json!(false));
        }
        line["deprecated"] = json!(found.stops);
        line["ends"] = json!(found.ends);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(provider: &str, model: &str, to: &str) -> Finding {
        finding(&json!({ "provider": provider, "model": model, "verdict": "retiring", "replacement": { "model": to, "auto": true } })).unwrap()
    }

    #[test]
    fn a_replacement_stays_in_the_same_place_and_of_the_same_kind() {
        let takes = |provider: &str, old: &str, new: &str| fits(&found(provider, old, new), new);
        assert!(takes("aki", "deepseek-v4.1-flash-1017-tl5", "deepseek-v4.1-flash-1214-tl5"));
        // the same release, but processed outside Germany
        assert!(!takes("aki", "deepseek-v4.1-flash-1017-tl5", "deepseek-v4.1-flash-1214"));
        // a model that reads images is not replaced by one that does not
        assert!(!takes("mistral", "pixtral-large", "mistral-small-latest"));
        // every vector would have to be computed again
        assert!(!takes("mistral", "mistral-embed", "mistral-small-latest"));
        // only what was proposed
        assert!(!fits(&found("aki", "deepseek-v4.1-flash-1017-tl5", "kolibri-1-tl5"), "deepseek-v4.1-flash-1214-tl5"));
    }

    #[test]
    fn nothing_dearer_or_from_an_unknown_region_goes_without_a_yes() {
        let harmless = |provider: &str, old: &str, new: &str, before: Value, after: Value| {
            let line = json!({ "provider": provider, "model": old, "verdict": "ended", "usd": before, "replacement": { "model": new, "auto": true, "usd": after } });
            super::harmless(&finding(&line).unwrap(), new)
        };
        let usd = |input: f64, output: f64| json!({ "price_in": input, "price_out": output });
        let (old, new) = ("ancien-tl5", "nouveau-tl5");
        assert!(harmless("aki", old, new, usd(0.4, 1.0), usd(0.5, 1.25)));
        assert!(!harmless("aki", old, new, usd(0.4, 1.0), usd(0.51, 1.0)), "dearer to read");
        assert!(!harmless("aki", old, new, usd(0.4, 1.0), usd(0.4, 1.3)), "dearer to write");
        assert!(!harmless("aki", old, new, usd(0.4, 1.0), Value::Null), "new price unknown");
        assert!(!harmless("aki", old, new, Value::Null, usd(0.4, 1.0)), "old price unknown");
        assert!(!harmless("aki", "ancien", "nouveau", usd(0.4, 1.0), usd(0.4, 1.0)), "processed anywhere");
        assert!(!harmless("openrouter", "a/ancien", "a/nouveau", usd(0.4, 1.0), usd(0.4, 1.0)), "a reseller");
    }

    #[test]
    fn without_an_inventory_the_former_aki_names_stop_with_their_model_and_are_asked_about() {
        for (model, end) in [("gpt-oss-120b", "2027-01-07"), ("mistral4-119b", "2027-01-07"), ("qwen3.8-27b", "2027-01-07"), ("glm5.3-754b", "2027-01-15")] {
            let f = known(&Saved::default(), "aki", model).unwrap_or_else(|| panic!("{model} is not said to stop"));
            assert_eq!(f.ends.as_deref(), Some(end), "{model}");
            let to = f.suggested.clone().unwrap_or_else(|| panic!("nothing is suggested for {model}"));
            assert!(fits(&f, &to) && !harmless(&f, &to), "{model}: asked, never replaced without a yes");
        }
    }

    #[test]
    fn a_model_the_inventory_does_not_know_is_left_to_the_catalogue() {
        assert!(finding(&json!({ "provider": "aki", "model": "m", "verdict": "unknown" })).is_none());
    }

    #[test]
    fn an_answer_is_reduced_to_names_dates_and_prices() {
        assert!(finding(&json!({ "provider": "unknown", "model": "x" })).is_none());
        assert!(finding(&json!({ "provider": "aki", "model": "a\r\nX: y" })).is_none());
        let f = finding(&json!({ "provider": "aki", "model": "m", "verdict": "ended", "ends_on": "tomorrow", "usd": { "price_in": -1, "price_out": 2 },
            "replacement": { "model": "../v1", "auto": "yes", "alternatives": [{ "model": "a", "usd": { "price_in": "0.5", "price_out": 1 } }, { "model": "a" }, 3] } })).unwrap();
        assert!(f.ended && f.ends.is_none() && f.price.is_none() && f.suggested.is_none() && !f.auto);
        assert_eq!(f.choices, [Choice { model: "a".into(), price: Some(Price { input: 0.5, output: 1.0 }) }]);
    }

    #[test]
    fn the_inventory_address_is_https_or_this_machine() {
        let ok = |url: &str| InventoryConfig { url: url.into(), key_file: None, switch: Switch::Auto }.validate().is_ok();
        assert!(ok("https://inventory.example.com") && ok("https://inventory.example.com/tools/") && ok("http://127.0.0.1:8080"));
        for bad in ["http://inventory.example.com", "https://u:p@example.com", "https://example.com/?x=1", "ftp://example.com", "example.com", ""] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
