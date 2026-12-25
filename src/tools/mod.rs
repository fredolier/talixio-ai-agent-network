//! Les outils d'un agent. Chacun n'existe que si l'agent en a le droit, et chaque appel est revérifié.
//!
//! - `specs`: what the model is told of each tool, by the agent's rights
//! - `files`: reading and writing, always inside the directories granted
//! - `edit`, `search`: one passage replaced, a text found, with the same checks
//! - `children`: creating agents, talking to them, receiving their files
//! - `services`: the models other than the conversation's (sound, images, forecasts…)
//! - here: the dispatch, the commands, and what a child says to its parent

mod children;
mod edit;
mod files;
mod search;
mod services;
mod specs;

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

pub use children::restore_permanent;
pub use specs::specs;

use crate::node::Node;
use crate::policy::ExecRule;
use crate::protocol::{Msg, ReportKind};
use crate::secrets::Given;
use crate::spawn;

const MAX_OUTPUT: usize = 64 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

fn text<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    input[key].as_str().ok_or_else(|| format!("argument « {key} » manquant ou invalide"))
}

/// Travail bloquant sur les fichiers, hors du fil des tâches asynchrones.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

/// Exécute un outil. Le droit est revérifié ici, quoi que le modèle ait demandé.
pub async fn execute(node: &Arc<Node>, name: &str, input: &Value) -> Result<String, String> {
    if !input.is_object() {
        return Err("arguments illisibles : un objet JSON est attendu".into());
    }
    match name {
        "read_file" => files::read_file(node, input).await,
        "list_dir" => files::list_dir(node, input).await,
        "write_file" => files::write_file(node, input).await,
        "edit_file" => edit::edit_file(node, input).await,
        "search_files" => search::search_files(node, input).await,
        "make_dir" => files::make_dir(node, input).await,
        "role_file" => files::role_file(node, input).await,
        "run_command" => run_command(node, input).await,
        "list_provider_models" => {
            if node.providers.is_none() {
                return Err("outil inconnu ou non autorisé : list_provider_models".into());
            }
            crate::connect::listing(node, input["provider"].as_str().unwrap_or("").trim()).await
        }
        "spawn_agent" => children::spawn_agent(node, input, None).await,
        "send_to_agent" => children::send_to_agent(node, input),
        "fetch_from_agent" => children::fetch_from_agent(node, input).await,
        "open_exchange" => children::open_exchange(node, input),
        "stop_agent" => children::stop_agent(node, input),
        "audit_tree" => crate::audit::audit_tree(node, input),
        "propose_improvement" => crate::audit::propose(node, input),
        "propose_team" => crate::staffing::propose(node, input),
        "review_team" if node.role == crate::staffing::REVIEWER => crate::staffing::review(node, input),
        "list_agents" => children::list_agents(node),
        "memory_write" => {
            node.store.remember(text(input, "key")?, text(input, "content")?)?;
            Ok("note enregistrée".into())
        }
        "memory_read" => {
            let notes = node.store.notes()?;
            if notes.is_empty() {
                return Ok("mémoire vide".into());
            }
            Ok(notes.iter().map(|(key, content)| format!("## {key}\n{content}")).collect::<Vec<_>>().join("\n\n"))
        }
        "memory_search" => services::memory_search(node, input).await,
        "transcribe_audio" => services::transcribe_audio(node, input).await,
        "describe_image" => services::describe_image(node, input).await,
        "generate_image" => services::generate_image(node, input).await,
        "speak_text" => services::speak_text(node, input).await,
        "forecast" => services::forecast(node, input).await,
        "decide" => services::decide(node, input).await,
        "team_view" if node.uplink.is_none() => Ok(crate::staffing::view(node, input)),
        "audit_agent" if node.uplink.is_none() => crate::audit::audit_agent(node, input),
        "finish_api_mission" if node.uplink.is_none() => {
            crate::missions::finish(node, text(input, "id")?, text(input, "outcome")?, text(input, "summary")?, text(input, "evidence")?)
        }
        "ask_parent" => ask_parent(node, input),
        "message_agent" => node.write_to_peer(text(input, "to")?.trim(), text(input, "message")?, input["wait"].as_bool().unwrap_or(false)).await,
        "deliver_file" => {
            let id = crate::delivery::deliver(node, text(input, "path")?, input["title"].as_str().unwrap_or(""), input["mission"].as_str().unwrap_or("").trim()).await?;
            Ok(format!("delivered: {id}. The person finds it with the mission; name it in your report"))
        }
        "finish_mission" => finish_mission(node, input),
        other => Err(format!("outil inconnu ou non autorisé : {other}")),
    }
}

/// A question to the parent.
fn ask_parent(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let uplink = node.uplink.as_ref().ok_or("cet agent n'a pas de parent")?;
    let question = match input["about"].as_str().map(str::trim).filter(|a| !a.is_empty()) {
        Some(about) => format!("[about another agent: « {} »] {}", crate::clean(about, 80, false), text(input, "question")?),
        None => text(input, "question")?.to_string(),
    };
    uplink.send_reliable(Msg::Report { kind: ReportKind::Question, text: question.clone() });
    node.mission.lock().unwrap().awaiting_parent = true;
    node.emit("report", format!("question au parent : {question}"));
    Ok("question transmise ; la réponse arrivera dans un prochain message".into())
}

/// Closes the mission with its report: refused while a child is still at work.
fn finish_mission(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let uplink = node.uplink.as_ref().ok_or("cet agent n'a pas de parent")?;
    let kind = match text(input, "outcome")? {
        "achieved" => ReportKind::Achieved,
        "impossible" => ReportKind::Impossible,
        other => return Err(format!("outcome inconnu : {other} (achieved ou impossible)")),
    };
    // conclure pendant que ses enfants travaillent, c'est rendre un résultat qu'on n'a pas :
    // le parent, croyant le travail fini, arrêterait la branche en plein effort
    let busy = node.busy_children();
    if !busy.is_empty() {
        return Err(format!(
            "mission non conclue : {} encore au travail ({}). Attends leur compte rendu (termine ton tour : il arrivera dans un message), \
             ou arrête avec stop_agent ceux dont tu n'as plus besoin, puis conclus.",
            if busy.len() == 1 { "un de tes enfants est" } else { "des enfants sont" },
            busy.join(", ")
        ));
    }
    let report = format!("{}\n\nPreuves : {}", text(input, "summary")?, text(input, "evidence")?);
    uplink.send_reliable(Msg::Report { kind, text: report.clone() });
    *node.mission.lock().unwrap() = Default::default();
    node.emit("report", format!("{} : {report}", kind.label()));
    Ok("compte rendu transmis ; tu es en pause jusqu'aux prochaines consignes".into())
}

/// Lit une sortie sans jamais garder plus de `MAX_OUTPUT` octets ; le reste est lu et jeté,
/// pour que le programme ne reste pas bloqué sur un tube plein.
pub(crate) async fn read_capped(stream: Option<impl AsyncRead + Unpin>) -> (Vec<u8>, bool) {
    let (mut kept, mut truncated) = (Vec::new(), false);
    let Some(mut stream) = stream else { return (kept, truncated) };
    let mut buffer = [0u8; 8192];
    while let Ok(n) = stream.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        let room = MAX_OUTPUT - kept.len();
        kept.extend_from_slice(&buffer[..n.min(room)]);
        truncated |= n > room;
    }
    (kept, truncated)
}

async fn run_command(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let program = Path::new(text(input, "program")?);
    let args: Vec<String> = match &input["args"] {
        Value::Null => Vec::new(),
        Value::Array(items) => items
            .iter()
            .map(|a| a.as_str().map(str::to_string).ok_or("les arguments doivent être des chaînes"))
            .collect::<Result<_, _>>()?,
        _ => return Err("« args » doit être une liste de chaînes".into()),
    };
    let (rule, args) = node.caps.check_exec(program, &args, &node.deny)?;
    // la commande d'un paquet : son programme doit être encore celui qui a été installé
    crate::pack::check_program(rule)?;
    // a gated command waits for a person's yes to this very run (D9), asked up to the master
    if rule.approval {
        let ask = crate::approvals::Ask {
            agent: node.name.clone(),
            program: program.display().to_string(),
            args: args.clone(),
            reason: input["reason"].as_str().unwrap_or("").to_string(),
        };
        if !ask.faithful() {
            return Err("not run: this command needs a person's approval, and its arguments cannot be shown as they are (more than 64, longer than 500 characters, or with control characters)".into());
        }
        node.emit("tool", format!("waiting for a person to approve {} {}", ask.program, ask.args.join(" ")));
        node.approval(ask).await.map_err(|e| format!("not run: {e}"))?;
        // the program is checked again: it may have been replaced while the person read
        crate::pack::check_program(rule)?;
    }
    // the secrets this command accepts: asked of the master for this run, set for this command
    // alone, kept nowhere else
    let given = if rule.secrets.is_empty() { Vec::new() } else { node.secrets_for(rule).await };
    let Ran { code, stdout, stderr } = run_program(node, rule, &args, given).await?;

    let show = |(bytes, truncated): &(Vec<u8>, bool)| {
        format!("{}{}", String::from_utf8_lossy(bytes), if *truncated { "\n… [sortie tronquée]" } else { "" })
    };
    let code = code.map(|c| c.to_string()).unwrap_or_else(|| "interrompu".into());
    let mut result = format!("code de sortie : {code}\n--- sortie ---\n{}", show(&stdout));
    if !stderr.0.is_empty() {
        result.push_str(&format!("\n--- erreurs ---\n{}", show(&stderr)));
    }
    Ok(result)
}

/// What a command printed (cut at `MAX_OUTPUT`: `true`), without the secrets it was given.
pub(crate) struct Ran {
    pub code: Option<i32>,
    pub stdout: (Vec<u8>, bool),
    pub stderr: (Vec<u8>, bool),
}

/// Runs the program of a rule whose arguments were checked, with nothing but `given` in its environment.
pub(crate) async fn run_program(node: &Node, rule: &ExecRule, args: &[String], given: Vec<Given>) -> Result<Ran, String> {
    let cwd = rule.cwd.clone().unwrap_or_else(std::env::temp_dir);

    let mut command = Command::new(&rule.program);
    command
        .args(args)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    spawn::apply_safe_env(&mut command);
    for variable in &given {
        command.env(&variable.name, &variable.value);
    }
    // last, so that nothing given above can take its place: a command that builds a place for agents (an image) copies
    // this very executable into it
    if let Ok(exe) = std::env::current_exe() {
        command.env("TALIXIO_AGENT", exe);
    }
    // son propre groupe de process : à la fin, tout ce que la commande a lancé part avec elle
    crate::os::isolate(&mut command);
    let mut child = command.spawn().map_err(|e| format!("lancement impossible : {e}"))?;
    let group = crate::os::adopt(&mut child)?;
    node.running.lock().unwrap().insert(group);
    let stdout = tokio::spawn(read_capped(child.stdout.take()));
    let stderr = tokio::spawn(read_capped(child.stderr.take()));
    // two minutes, unless the installed pack declared a longer run for this command
    let limit = rule.timeout.map_or(COMMAND_TIMEOUT, Duration::from_secs);
    let status = tokio::time::timeout(limit, child.wait()).await;
    // la commande est finie, ou trop longue : tout son groupe part avec elle, ce qui ferme ses sorties
    crate::os::kill_group(group);
    node.running.lock().unwrap().remove(&group);
    let collect = |reader| async {
        // un process sorti du groupe peut encore tenir la sortie : on ne l'attend pas
        match tokio::time::timeout(Duration::from_secs(5), reader).await {
            Ok(Ok(read)) => read,
            _ => (Vec::new(), true),
        }
    };
    let (mut stdout, mut stderr) = (collect(stdout).await, collect(stderr).await);
    // the model never reads a secret, even one the command printed
    crate::secrets::redact(&mut stdout.0, stdout.1, &given);
    crate::secrets::redact(&mut stderr.0, stderr.1, &given);
    drop(given);
    let Ok(status) = status else {
        return Err(format!("commande interrompue après {} s", limit.as_secs()));
    };
    Ok(Ran { code: status.ok().and_then(|s| s.code()), stdout, stderr })
}
