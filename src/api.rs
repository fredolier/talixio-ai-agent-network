//! Les points d'entrée réseau d'un agent : le lien pour ses enfants, et, chez le maître, l'API JSON.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;

use crate::access::{Caller, Scope, Tokens};
use crate::link::{serve_child, MAX_FRAME};
use crate::node::{Input, Node};
use crate::secret_eq;

#[derive(Clone)]
struct App {
    node: Arc<Node>,
    /// Jeton de l'API. Absent chez les agents enfants : ils n'exposent pas d'API.
    api_token: Option<Arc<String>>,
    /// Scoped tokens made by the operator (`talixio-agent token add`), next to the master's own.
    tokens: Arc<Tokens>,
    /// Places pour les connexions qui n'ont pas encore prouvé qui elles sont.
    handshakes: Arc<tokio::sync::Semaphore>,
}

/// Présentations simultanées au plus : un inconnu ne peut pas occuper le parent.
const MAX_HANDSHAKES: usize = 8;
/// Taille maximale d'un message envoyé au maître par l'API, en caractères.
const MAX_MESSAGE_CHARS: usize = 100_000;

/// Ouvre l'écoute, en TLS. `api_token` présent : l'API JSON du maître est servie aussi.
pub async fn start_listener(
    node: Arc<Node>,
    addr: SocketAddr,
    api_token: Option<String>,
    identity: crate::tls::Identity,
) -> Result<SocketAddr> {
    let listener = std::net::TcpListener::bind(addr).with_context(|| format!("écoute sur {addr}"))?;
    listener.set_nonblocking(true)?;
    let local = listener.local_addr()?;
    let mut router = Router::new().route("/link", get(link));
    if api_token.is_some() {
        router = router
            .route("/bridge", post(bridge))
            .route("/", get(|| async { asset("text/html; charset=utf-8", include_bytes!("../web/dist/index.html")) }))
            .route("/app.js", get(|| async { asset("text/javascript; charset=utf-8", include_bytes!("../web/dist/app.js")) }))
            .route("/app.css", get(|| async { asset("text/css; charset=utf-8", include_bytes!("../web/dist/app.css")) }))
            .route("/sans.woff2", get(|| async { asset("font/woff2", include_bytes!("../web/dist/sans.woff2")) }))
            .route("/mono.woff2", get(|| async { asset("font/woff2", include_bytes!("../web/dist/mono.woff2")) }))
            .route("/icon.svg", get(|| async { asset("image/svg+xml", include_bytes!("../web/dist/icon.svg")) }))
            .route("/manifest.webmanifest", get(|| async { asset("application/manifest+json", include_bytes!("../web/dist/manifest.webmanifest")) }))
            .route("/api/health", get(|| async { Json(json!({ "ok": true })) }))
            .route("/api/tree", get(tree))
            .route("/api/releases", get(releases))
            .route("/api/update", get(update).post(update_ask))
            .route("/api/update/hold", post(update_hold))
            .route("/api/update/check", post(update_check))
            .route("/api/models", get(models))
            .route("/api/roles", get(roles))
            .route("/api/catalogue", get(catalogue))
            .route("/api/activity", get(activity))
            .route("/api/events", get(events))
            .route("/api/messages", post(message))
            .route("/api/agents/{id}/stop", post(stop))
            .route("/api/missions", get(missions).post(mission_create))
            .route("/api/missions/review", get(missions_review))
            .route("/api/missions/{id}", get(mission))
            .route("/api/missions/{id}/stop", post(mission_stop))
            .route("/api/sessions", get(sessions).post(session_start))
            .route("/api/sessions/projects", get(session_projects))
            .route("/api/sessions/repositories", get(repositories).post(repository_set))
            .route("/api/sessions/tokens", get(git_tokens).post(git_token_set))
            .route("/api/sessions/tokens/remove", post(git_token_remove))
            .route("/api/sessions/{id}/stop", post(session_stop))
            .route("/api/files", get(files))
            .route("/api/files/{id}", get(file))
            .route("/api/spend", get(spend))
            .route("/api/audit", get(audit))
            .route("/api/improvements", get(improvements))
            .route("/api/improvements/{id}", post(improvement_decide))
            .route("/api/teams", get(teams))
            .route("/api/teams/proposals/{id}", post(team_decide))
            .route("/api/teams/drills", post(team_drill))
            .route("/api/teams/trials/{name}", post(team_trial))
            .route("/api/approvals", get(approvals))
            .route("/api/approvals/{id}", post(approval_answer))
            .route("/api/providers/{id}/connect", post(provider_connect))
            .route("/api/providers/{id}/disconnect", post(provider_disconnect))
            .route("/api/providers/{id}/oauth", post(oauth_start))
            .route("/api/providers/{id}/oauth/finish", post(oauth_finish))
            .route("/api/models/activate", post(model_activate))
            .route("/api/models/replace", post(model_replace))
            .route("/api/models/{alias}/deactivate", post(model_deactivate))
            .route("/api/models/{alias}/default", post(model_default))
            .route("/api/tasks", get(tasks).post(task_create))
            .route("/api/tasks/{id}", post(task_update))
            .route("/api/tasks/{id}/delete", post(task_delete))
            .route("/api/tasks/{id}/run", post(task_run))
            .route("/api/secrets", get(secrets).post(secret_create))
            .route("/api/secrets/{name}", post(secret_update))
            .route("/api/secrets/{name}/delete", post(secret_delete));
    }
    let router = router.layer(axum::middleware::map_response(harden));
    let app = router.with_state(App {
        node: node.clone(),
        api_token: api_token.map(Arc::new),
        tokens: Arc::new(Tokens::new(&node.state_dir)),
        handshakes: Arc::new(tokio::sync::Semaphore::new(MAX_HANDSHAKES)),
    });
    let _ = node.listen.set(local);
    let _ = node.cert.set(identity.fingerprint.clone());
    let tls = axum_server::tls_rustls::RustlsConfig::from_config(identity.server);
    tokio::spawn(async move {
        if let Err(e) = axum_server::from_tcp_rustls(listener, tls).serve(app.into_make_service()).await {
            eprintln!("écoute interrompue : {e}");
        }
    });
    Ok(local)
}

/// Ce que la page a le droit de faire : charger ses propres fichiers et appeler sa propre API.
/// Ni script ni style en ligne, aucune ressource d'ailleurs, jamais dans un cadre.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; \
                   manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Un fichier de l'interface web, embarqué dans l'exécutable. Rien de secret : servi sans jeton.
fn asset(content_type: &'static str, body: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
        ],
        body,
    )
        .into_response()
}

/// Posé sur toute réponse qui ne le dit pas déjà : rien de ce que rend l'API (arbre, journal,
/// consignes des agents) n'est gardé par un cache, ni réinterprété par le navigateur.
async fn harden(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.entry(header::CACHE_CONTROL).or_insert(header::HeaderValue::from_static("no-store"));
    headers.entry(header::X_CONTENT_TYPE_OPTIONS).or_insert(header::HeaderValue::from_static("nosniff"));
    response
}

/// Les modèles que le maître peut appeler (`models`), et le catalogue : tous les fournisseurs
/// connus, connectés ou non (`providers`), et leurs modèles, activés ou non (`catalog`).
/// Jamais de clé, ni où elle est rangée.
async fn models(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&app, &headers, Scope::Read) {
        return response;
    }
    let catalog = app.node.providers.as_ref().map(|p| p.catalog()).unwrap_or_default();
    let mut body = crate::catalog::view(&catalog, &crate::connect::linked(&app.node.state_dir));
    crate::succession::mark(&app.node.state_dir, &mut body);
    // the models in use that stop, and what replaces them
    body["succession"] = crate::succession::view(&app.node);
    body["default"] = json!(app.node.model());
    // le modèle du maître vient de sa configuration : il ne se change pas d'ici
    body["default_fixed"] = json!(app.node.model_fixed);
    body["models"] = json!(catalog);
    // les alias activés depuis l'interface : eux seuls se désactivent d'ici
    body["activated"] = json!(crate::connect::activated());
    // routes over several models, with each model's daily caps, what it took today and its region
    if let Some(providers) = app.node.providers.as_ref() {
        let today = app.node.store.spend(crate::now_ms() / 86_400_000);
        let routes: Vec<Value> = providers
            .routes()
            .into_iter()
            .map(|(name, route)| {
                let models: Vec<Value> = route
                    .models
                    .iter()
                    .map(|alias| {
                        let limits = providers.candidates(alias).and_then(|(_, l)| l.into_iter().next()).map(|(_, l)| l).unwrap_or_default();
                        let used = today.iter().find(|(_, l)| l.alias == *alias).map(|(_, l)| l.clone()).unwrap_or_default();
                        json!({ "alias": alias, "europe": limits.europe, "calls_per_day": limits.calls_per_day, "tokens_per_day": limits.tokens_per_day,
                                "calls_today": used.calls, "tokens_today": used.input + used.output,
                                "at_cap": crate::model::over_cap(&limits, Some(&used)).is_some() })
                    })
                    .collect();
                json!({ "name": name, "europe_only": route.europe_only, "models": models })
            })
            .collect();
        body["routes"] = json!(routes);
    }
    Json(body).into_response()
}

/// Le répertoire des rôles : chaque agent créé dans la grappe, avec ce qu'on lui a accordé ; et
/// les rôles installés par l'exploitant (paquets), que le maître peut donner à un agent.
async fn roles(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&app, &headers, Scope::Read) {
        return response;
    }
    let store = app.node.store.clone();
    let roles = tokio::task::spawn_blocking(move || store.roles()).await.unwrap_or_default();
    let installed: Vec<_> = app
        .node
        .pack_roles
        .iter()
        .map(|(name, role)| {
            json!({
                "name": name,
                "pack": role.pack,
                "version": role.version,
                "pack_id": role.pack_id,
                "description": role.role.description,
                "instructions": role.role.instructions,
                "model": role.role.model,
                "target": role.role.target,
                "exec": role.exec,
                "files": role.files.iter().map(|f| &f.name).collect::<Vec<_>>(),
            })
        })
        .collect();
    Json(json!({ "roles": roles, "installed": installed })).into_response()
}

/// What is installed and where agents may go, for the interface: the installed packs with
/// their commands and roles, the deployment targets (no key, no path of a key), and the shelf
/// of proposed packs, read as untrusted text. Read only.
async fn catalogue(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&app, &headers, Scope::Read) {
        return response;
    }
    let targets: Vec<_> = app
        .node
        .targets
        .iter()
        .map(|(name, target)| {
            json!({
                "name": name,
                "kind": target.kind,
                "host": target.host,
                "image": target.image,
                "packs": target.packs,
                "commands": target.capabilities.exec.iter().map(|r| &r.program).collect::<Vec<_>>(),
            })
        })
        .collect();
    let shelf = match app.node.shelf_dir.clone() {
        None => json!({ "configured": false, "entries": [] }),
        Some(dir) => {
            let denied = app.node.deny.clone();
            let shown = dir.display().to_string();
            match tokio::task::spawn_blocking(move || crate::shelf::read_kept(&dir, &denied)).await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(shelf) => json!({ "configured": true, "dir": shown, "entries": shelf.entries, "truncated": shelf.truncated }),
                Err(error) => json!({ "configured": true, "dir": shown, "entries": [], "error": error }),
            }
        }
    };
    Json(json!({ "packs": app.node.packs, "targets": targets, "shelf": shelf })).into_response()
}

/// Les notes de version, pour l'interface : la version qui tourne, puis toutes les notes.
async fn releases(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&app, &headers, Scope::Read) {
        return response;
    }
    Json(json!({ "version": crate::releases::VERSION, "releases": crate::releases::all() })).into_response()
}

/// The installed version, the latest published one, and how the last update went.
async fn update(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::update::view(&app.node)).into_response()
}

/// Asks the machine for the latest published version. No body is read: there is nothing to choose.
async fn update_ask(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::update::ask(&app.node, &caller.name)),
        Err(denied) => denied,
    }
}

/// Stops the version announced from being installed by itself. No body is read either.
async fn update_hold(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::update::hold(&app.node, &caller.name)),
        Err(denied) => denied,
    }
}

/// Looks for a new version now. No body is read either.
async fn update_check(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::update::check(&app.node, &caller.name)),
        Err(denied) => denied,
    }
}

/// Le rappel du pont d'outils de `claude` : un message de son protocole, la réponse en retour.
/// Le jeton est celui d'un tour en cours, tiré au hasard pour lui, et ne donne rien d'autre :
/// poser les appels d'outils de ce tour, que l'agent exécutera avec ses propres droits.
async fn bridge(headers: HeaderMap, Json(message): Json<Value>) -> Response {
    if headers.contains_key(header::ORIGIN) {
        return error(StatusCode::FORBIDDEN, "réservé au pont");
    }
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    match crate::model::cli::bridge(token, message).await {
        None => error(StatusCode::UNAUTHORIZED, "tour inconnu"),
        Some(None) => StatusCode::NO_CONTENT.into_response(),
        Some(Some(reply)) => Json(reply).into_response(),
    }
}

async fn link(State(app): State<App>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    // un agent n'envoie jamais d'en-tête Origin : c'est une page web qui essaie de se connecter
    if headers.contains_key(header::ORIGIN) {
        return error(StatusCode::FORBIDDEN, "lien réservé aux agents");
    }
    let Ok(permit) = app.handshakes.clone().try_acquire_owned() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "trop de connexions en attente");
    };
    upgrade
        .max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| serve_child(app.node, socket, permit))
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// Who may call this route: the master's own token opens every route; a scoped token opens the
/// routes of its scope and below. Refused: 401 without a known token, 403 with too narrow a one.
#[allow(clippy::result_large_err)]
fn authorize(app: &App, headers: &HeaderMap, needed: Scope) -> Result<Caller, Response> {
    let expected = app.api_token.as_deref().ok_or_else(|| error(StatusCode::NOT_FOUND, "pas d'API ici"))?;
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let caller = if secret_eq(given, expected) {
        Caller { name: "owner".into(), scope: Scope::Admin }
    } else {
        app.tokens.check(given).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "jeton manquant ou invalide"))?
    };
    if caller.scope < needed {
        return Err(error(StatusCode::FORBIDDEN, &format!("token « {} » is limited to « {} »; this needs « {} »", caller.name, caller.scope.name(), needed.name())));
    }
    Ok(caller)
}

async fn tree(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(app.node.snapshot()).into_response()
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: u64,
    limit: Option<usize>,
}

async fn activity(State(app): State<App>, headers: HeaderMap, Query(q): Query<After>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    let log = app.node.activity.as_ref().expect("le maître tient le journal");
    Json(json!({ "events": log.after(q.after, q.limit.unwrap_or(500).min(5000)) })).into_response()
}

/// Le journal en continu (Server-Sent Events) : d'abord ce qui suit `after`, puis le direct.
async fn events(State(app): State<App>, headers: HeaderMap, Query(q): Query<After>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    let log = app.node.activity.as_ref().expect("le maître tient le journal");
    let live = BroadcastStream::new(log.live.subscribe());
    let replay = log.after(q.after, usize::MAX);
    let mut last = replay.last().map(|e| e.id).unwrap_or(q.after);
    // a token removed while the stream is open stops it at the next event
    let (still, still_headers) = (app.clone(), headers.clone());
    let stream = futures_util::stream::iter(replay).chain(live.filter_map(move |event| {
        let fresh = event.ok().filter(|e| e.id > last);
        if let Some(event) = &fresh {
            last = event.id;
        }
        async move { fresh }
    }).take_while(move |_| std::future::ready(authorize(&still, &still_headers, Scope::Read).is_ok())));
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> = Box::pin(stream.map(|event| {
        Ok(Event::default().id(event.id.to_string()).event(event.kind.clone()).data(serde_json::to_string(&event).unwrap_or_default()))
    }));
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

async fn message(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    let Some(text) = body["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "champ « text » manquant");
    };
    if text.chars().count() > MAX_MESSAGE_CHARS {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "message trop long");
    }
    if caller.scope < Scope::Admin {
        // a client with a scoped token is named in the journal, so that its messages can be told apart
        app.node.emit("api", format!("message from token « {} »", caller.name));
    }
    let _ = app.node.inbox.send(Input::User(text.to_string()));
    (StatusCode::ACCEPTED, Json(json!({ "accepted": true }))).into_response()
}

async fn stop(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Message) {
        return denied;
    }
    match app.node.stop_descendant(&id) {
        Ok(()) => Json(json!({ "stopping": id })).into_response(),
        Err(e) => error(StatusCode::NOT_FOUND, &e),
    }
}

/// Le résultat d'un changement demandé depuis l'interface : ce qui a été fait, ou pourquoi non.
fn changed(result: Result<Value, String>) -> Response {
    match result {
        Ok(done) => Json(done).into_response(),
        Err(reason) => error(StatusCode::BAD_REQUEST, &reason),
    }
}

/// Connecte un fournisseur du catalogue avec la clé saisie. La clé n'est ni journalisée, ni rendue.
async fn provider_connect(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::connect::connect(&app.node, &id, body["key"].as_str().unwrap_or("")).await)
}

async fn provider_disconnect(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::connect::disconnect(&app.node, &id).await)
}

/// Commence une autorisation dans le navigateur ; le retour ne peut viser que cette page-ci.
async fn oauth_start(State(app): State<App>, headers: HeaderMap, uri: axum::http::Uri, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    // en HTTP/2, l'hôte demandé est dans l'adresse de la requête, pas dans un en-tête
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).or(uri.authority().map(|a| a.as_str())).unwrap_or("");
    changed(crate::connect::oauth_start(&id, body["callback"].as_str().unwrap_or(""), host))
}

async fn oauth_finish(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::connect::oauth_finish(&app.node, &id, body["code"].as_str().unwrap_or("")).await)
}

async fn model_activate(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    let text = |key: &str| body[key].as_str().unwrap_or("");
    let alias = body["alias"].as_str().filter(|a| !a.is_empty());
    changed(crate::connect::activate(&app.node, text("provider"), text("model"), alias, body["calls"].as_u64()).await)
}

/// Replaces a model that stops by one of those proposed (`to`), or keeps it (`to` absent).
async fn model_replace(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    let text = |key: &str| body[key].as_str().unwrap_or("");
    changed(crate::succession::choose(&app.node, text("provider"), text("model"), body["to"].as_str(), "owner").await)
}

async fn model_deactivate(State(app): State<App>, headers: HeaderMap, Path(alias): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::connect::deactivate(&app.node, &alias).await)
}

/// Donne au maître son modèle, parmi ceux qu'il peut appeler. Sans effet si sa configuration le fixe.
async fn model_default(State(app): State<App>, headers: HeaderMap, Path(alias): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::connect::choose(&app.node, &alias).await)
}

/// Les tâches planifiées du maître : des consignes écrites d'avance, qu'il reçoit à heure fixe.
async fn tasks(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::schedule::list(&app.node)).into_response()
}

async fn task_create(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::schedule::create(&app.node, &body))
}

async fn task_update(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::schedule::update(&app.node, &id, &body))
}

async fn task_delete(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::schedule::delete(&app.node, &id))
}

/// The secrets for commands: listed without their values, which no route gives back.
async fn secrets(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    match &app.node.vault {
        Some(vault) => Json(vault.list()).into_response(),
        None => error(StatusCode::NOT_FOUND, "no vault here"),
    }
}

/// One change to the vault, written in the journal by name: who may use what, never a value.
fn secret_change(app: &App, what: &str, name: &str, change: impl FnOnce(&crate::secrets::Vault) -> Result<Value, String>) -> Response {
    let Some(vault) = &app.node.vault else {
        return error(StatusCode::NOT_FOUND, "no vault here");
    };
    let result = change(vault);
    if let Ok(view) = &result {
        let to = match (view["command"].as_str(), view["roles"].as_array()) {
            (Some(command), Some(roles)) => format!(
                " — {} of {}, for {}{}{}",
                view["variable"].as_str().unwrap_or(""),
                command,
                roles.iter().filter_map(Value::as_str).chain(view["master"].as_bool().unwrap_or(false).then_some("the master")).collect::<Vec<_>>().join(", "),
                if view["remote"].as_bool().unwrap_or(false) { ", other machines included" } else { "" },
                if view["enabled"].as_bool().unwrap_or(true) { "" } else { " (disabled)" },
            ),
            _ => String::new(),
        };
        app.node.emit("secret", format!("secret {} {what} from the interface{to}", crate::clean(name, 40, false)));
    }
    changed(result)
}

async fn secret_create(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    secret_change(&app, "added", body["name"].as_str().unwrap_or(""), |vault| vault.create(&body))
}

async fn secret_update(State(app): State<App>, headers: HeaderMap, Path(name): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    secret_change(&app, "changed", &name, |vault| vault.update(&name, &body))
}

async fn secret_delete(State(app): State<App>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    secret_change(&app, "deleted", &name, |vault| vault.delete(&name))
}

async fn task_run(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Admin) {
        return denied;
    }
    changed(crate::schedule::run_now(&app.node, &id))
}

/// The missions given through the API, newest first: id, state, result, spend.
async fn missions(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::missions::list(&app.node)).into_response()
}

#[derive(Deserialize)]
struct Review {
    n: Option<usize>,
    days: Option<u64>,
}

/// Missions drawn at random for the person's monthly review (PRD J7-3).
async fn missions_review(State(app): State<App>, headers: HeaderMap, Query(q): Query<Review>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::missions::review(&app.node, q.n.unwrap_or(5).clamp(1, 20), q.days.unwrap_or(30).clamp(1, 400))).into_response()
}

/// One mission, with a summary of the master's thread while it worked on it.
async fn mission(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    match crate::missions::get(&app.node, &id) {
        Some(mission) => Json(mission).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such mission"),
    }
}

#[derive(Deserialize)]
struct OfMission {
    mission: Option<String>,
}

/// The files the agents delivered (decision 84), newest first; of one mission with `?mission=`.
async fn files(State(app): State<App>, headers: HeaderMap, Query(q): Query<OfMission>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(json!({ "files": crate::delivery::list(&app.node, q.mission.as_deref()) })).into_response()
}

/// The content of one of them: always a download of plain bytes, whatever the agent wrote in it.
async fn file(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    match crate::delivery::open(&app.node, &id).await {
        Some((file, bytes)) => ([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", file.id))], bytes).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such file"),
    }
}

async fn mission_create(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    match crate::missions::create(&app.node, &body, &caller.name) {
        Ok(mission) => (StatusCode::CREATED, Json(mission)).into_response(),
        Err(reason) => error(StatusCode::BAD_REQUEST, &reason),
    }
}

async fn mission_stop(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    changed(crate::missions::stop(&app.node, &id, &caller.name))
}

/// The code sessions on the sessions' machine, and the projects they may work on: what the `code` pack answers.
async fn sessions(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Read) {
        Ok(_) => changed(crate::sessions::list(&app.node).await),
        Err(denied) => denied,
    }
}

async fn session_projects(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Read) {
        Ok(_) => changed(crate::sessions::projects(&app.node).await),
        Err(denied) => denied,
    }
}

/// Every repository the git tokens reach, and what the person decided for each. Names of clients are among them: not for every token.
async fn repositories(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(_) => changed(crate::projects::list(&app.node).await),
        Err(denied) => denied,
    }
}

/// Opens a repository to sessions, closes it or gives it to a client: a right given, so a person's scope.
async fn repository_set(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::projects::set(&app.node, &body, &caller.name).await),
        Err(denied) => denied,
    }
}

/// The git tokens: which forges have one, whose, until when. Never a token.
async fn git_tokens(State(app): State<App>, headers: HeaderMap) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(_) => changed(crate::tokens::list(&app.node).await),
        Err(denied) => denied,
    }
}

/// Gives the token of a forge, in the place of the one it had: tried there first. No route gives it back.
async fn git_token_set(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::tokens::set(&app.node, &body, &caller.name).await),
        Err(denied) => denied,
    }
}

async fn git_token_remove(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => changed(crate::tokens::remove(&app.node, &body, &caller.name).await),
        Err(denied) => denied,
    }
}

/// Opens a session the person talks to, without a model in between.
async fn session_start(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => changed(crate::sessions::start(&app.node, &body, &caller.name).await),
        Err(denied) => denied,
    }
}

async fn session_stop(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => changed(crate::sessions::stop(&app.node, &id, &caller.name).await),
        Err(denied) => denied,
    }
}

#[derive(Deserialize)]
struct Days {
    days: Option<u64>,
}

/// What the master sent to providers, per day (UTC) and model alias: calls, failures, tokens.
/// Counts only, no price: the assistant keeps the quota register and the prices. Also the caps
/// and the use of `claude` turns (subscription), which have no token count of their own here.
/// The tree's indicators, computed without a model (PRD J7-1, R219: the master itself is
/// audited from outside, by the assistant).
async fn audit(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    let events = app.node.activity.as_ref().map(|log| log.after(0, usize::MAX));
    let tree = app.node.snapshot();
    match crate::audit::indicators(&tree, events.as_deref(), None, crate::now_ms()) {
        Ok(rows) => {
            let summary = crate::audit::synthesis(&rows);
            Json(json!({ "master": { "name": tree.name, "tokens": tree.tokens_used, "status": format!("{:?}", tree.status).to_lowercase() }, "agents": rows, "summary": summary })).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

/// The improvement notebook (PRD J7-2): the agents' proposals, newest first.
async fn improvements(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(json!({ "improvements": app.node.store.improvements(200) })).into_response()
}

/// A person decides on a proposal: `{"decision": "accepted" | "refused", "note": "…"}`. Writes
/// the decision only; applying an accepted change stays a person's act (a role, a pack, a config).
async fn improvement_decide(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    let decision = body["decision"].as_str().unwrap_or("");
    if !["accepted", "refused"].contains(&decision) {
        return error(StatusCode::BAD_REQUEST, "decision: accepted or refused");
    }
    let note = crate::clean(body["note"].as_str().unwrap_or(""), 1000, true);
    if !app.node.store.improvement_decide(id, decision, &note) {
        return error(StatusCode::NOT_FOUND, "no open proposal by that number");
    }
    app.node.emit("message", format!("improvement {id} {decision} by {}", caller.name));
    Json(json!({ "id": id, "state": decision })).into_response()
}

/// The team factory (decision 70): proposals, the team's roles in force with their versions and how
/// their agents did, and the history of versions.
async fn teams(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::staffing::overview(&app.node)).into_response()
}

/// A drill for the reviewer (decision 70): a proposal with a planted defect, or a clean one, and a mission for the
/// master to have it reviewed; scored in `GET /api/teams`. `{"kind": …}` optional. Scope `message`, like a mission.
async fn team_drill(State(app): State<App>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Message) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    let made = if body["for"].as_str() == Some("auditor") {
        crate::staffing::audit_drill(&app.node, body["kind"].as_str(), &caller.name)
    } else {
        crate::staffing::drill(&app.node, body["kind"].as_str(), &caller.name)
    };
    match made {
        Ok(out) => (StatusCode::CREATED, Json(out)).into_response(),
        Err(message) => error(StatusCode::BAD_REQUEST, &message),
    }
}

/// A person ends an A/B trial: `{"decision": "adopt" | "drop", "note": "…", "force": false}`. Scope `approve`.
async fn team_trial(State(app): State<App>, headers: HeaderMap, Path(name): Path<String>, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    let adopt = match body["decision"].as_str().unwrap_or("") {
        "adopt" => true,
        "drop" => false,
        _ => return error(StatusCode::BAD_REQUEST, "decision: adopt or drop"),
    };
    let note = crate::clean(body["note"].as_str().unwrap_or(""), 1000, true);
    match crate::staffing::trial_decide(&app.node, &name, adopt, body["force"].as_bool().unwrap_or(false), &note) {
        Ok(()) => {
            let name = crate::clean(&name, 80, false);
            app.node.emit("message", format!("A/B trial of {name} {} by {}", if adopt { "adopted" } else { "dropped" }, caller.name));
            Json(json!({ "name": name, "state": if adopt { "adopted" } else { "dropped" } })).into_response()
        }
        Err((code, message)) => error(StatusCode::from_u16(code).unwrap_or(StatusCode::CONFLICT), &message),
    }
}

/// A person decides on a team proposal: `{"decision": "approve" | "refuse", "note": "…", "force": false}`.
/// Approved, its roles take effect at once (no restart); unreviewed, only with `force`.
async fn team_decide(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    let approve = match body["decision"].as_str().unwrap_or("") {
        "approve" => true,
        "refuse" => false,
        _ => return error(StatusCode::BAD_REQUEST, "decision: approve or refuse"),
    };
    let note = crate::clean(body["note"].as_str().unwrap_or(""), 1000, true);
    let force = body["force"].as_bool().unwrap_or(false);
    let skip_trial = body["skip_trial"].as_bool().unwrap_or(false);
    match crate::staffing::decide(&app.node, id, approve, force, skip_trial, &note) {
        Ok(changed) => {
            app.node.emit(
                "message",
                format!("team proposal {id} {} by {}{}", if approve { "approved" } else { "refused" }, caller.name, if changed.is_empty() { String::new() } else { format!(": {}", changed.join(", ")) }),
            );
            Json(json!({ "id": id, "state": if approve { "approved" } else { "refused" }, "changed": changed })).into_response()
        }
        Err((code, message)) => error(StatusCode::from_u16(code).unwrap_or(StatusCode::CONFLICT), &message),
    }
}

async fn spend(State(app): State<App>, headers: HeaderMap, Query(q): Query<Days>) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    let days = q.days.unwrap_or(7).clamp(1, 400);
    let today = crate::now_ms() / 86_400_000;
    let store = app.node.store.clone();
    let rows = tokio::task::spawn_blocking(move || store.spend(today + 1 - days)).await.unwrap_or_default();
    let mut total = crate::store::SpendLine::default();
    let lines: Vec<Value> = rows
        .into_iter()
        .map(|(day, line)| {
            total.calls += line.calls;
            total.failed += line.failed;
            total.input += line.input;
            total.output += line.output;
            total.cache_read += line.cache_read;
            total.cache_write += line.cache_write;
            let mut row = serde_json::to_value(&line).unwrap_or_default();
            row["day"] = json!(day);
            row["date"] = json!(crate::missions::date(day));
            row
        })
        .collect();
    Json(json!({
        "today": today,
        "days": days,
        "lines": lines,
        "total": { "calls": total.calls, "failed": total.failed, "input": total.input, "output": total.output, "cache_read": total.cache_read, "cache_write": total.cache_write },
        "claude": crate::model::cli::usage(),
    }))
    .into_response()
}

/// Runs waiting for a person's approval (D9), and the recent answers.
async fn approvals(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Err(denied) = authorize(&app, &headers, Scope::Read) {
        return denied;
    }
    Json(crate::approvals::list(&app.node)).into_response()
}

/// A person's answer: `{"decision": "approve" | "refuse", "note": "…"}`. Needs an `approve`
/// token: the client relays what the person said, it never decides.
async fn approval_answer(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let caller = match authorize(&app, &headers, Scope::Approve) {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    changed(crate::approvals::answer(&app.node, &id, &body, &caller.name))
}
