# Talixio Agent Network — spécification

Ce document fixe ce que le système doit faire, les décisions prises et ce qui reste ouvert.
Il fait foi : toute décision nouvelle y est reportée dans le même commit que le code.
L'avancement tâche par tâche est dans [PLAN.md](PLAN.md).
La liste exhaustive de ce qui a été demandé, phrase d'origine à l'appui, avec un critère
d'acceptation par demande, est dans [EXIGENCES.md](EXIGENCES.md) ; l'état constaté par une
vérification indépendante est dans [VERIFICATION.md](VERIFICATION.md).

## 1. Vision

Des agents IA autonomes écrits en Rust. Chaque agent est un petit process qui tourne sur
n'importe quelle machine et n'importe quel OS. On lui donne un modèle, des instructions et des
droits limités. Un agent peut créer d'autres agents, sur sa machine ou ailleurs, et leur
confier des missions : cela forme une grappe en arbre, pilotée depuis l'agent du sommet.

Toute l'intelligence est dans les prompts, les outils et la communication ; la technique reste
simple et rigoureuse sur la sécurité.

Exemples visés :

- un agent d'audit de sécurité installé sur une VM, qui diagnostique et rend compte ; son parent
  décide ensuite d'envoyer un agent correcteur, avec d'autres droits ;
- un agent d'optimisation d'un serveur (fichiers système, performances) ;
- une équipe d'agents créée pour une mission longue (promouvoir une marque sur le web) ;
- un assistant installé sur le poste d'une personne, qui l'aide dans son travail et discute avec elle.

## 2. Vocabulaire

| Terme | Sens |
|---|---|
| Agent | Un process `talixio-agent` : un modèle, des instructions, des droits, des outils. |
| Maître (niveau 0) | L'agent du sommet. Il détient les clés des modèles et sert l'API et l'interface. |
| Parent / enfant | Un agent qui en crée un autre est son parent. |
| Grappe | L'arbre formé par le maître et toute sa descendance. |
| Droits | Ce qu'un agent peut faire : lire, écrire, exécuter, créer des enfants, quels modèles, quel budget. |
| Mission | Un objectif et un critère de réussite mesurable, confiés par un parent. |
| Lien | La connexion entre un enfant et son parent. |

## 3. Exigences

État : ✅ fait · 🟡 partiel · ⬜ à faire · ❓ à étudier.

### Agent

| N° | Exigence | État |
|---|---|---|
| A1 | Un seul exécutable Rust et des fichiers de configuration, rien d'autre à déployer. L'interface web fait exception, mais elle est embarquée dans l'exécutable du maître. | 🟡 exécutable seul fait (5,2 Mo, SQLite et TLS compris) ; interface embarquée (5 fichiers statiques, sans étape de construction) |
| A2 | Tourne sur Linux, macOS et Windows. | 🟢 Les trois compilent et passent les tests en intégration continue (`ubuntu-latest`, `macos-latest`, `windows-latest`), test de bout en bout compris. Les protections sont écrites deux fois, dans `src/os.rs`, parce qu'elles reposent sur des mécanismes propres à chaque système. **Windows** : fichiers secrets fermés par une liste de droits protégée (le compte, SYSTEM, Administrateurs) et vérifiés à l'ouverture (propriétaire, chaque entrée) ; ouverture sans suivre les liens ni les points d'analyse ; chaque commande lancée dans un Job Object qui tue toute sa descendance avec elle, et l'agent lui-même dans un Job qui emporte tout s'il meurt ; process fermé aux autres comptes. **macOS** : code Unix commun, `PT_DENY_ATTACH` ; pas de PDEATHSIG, la descendance est tuée par groupe de process. **Restes** : (1) sous Windows, le propriétaire d'un process peut réécrire ses droits : la fermeture du process y est un frein, pas une garantie ; (2) le déploiement SSH suppose une cible POSIX, un agent Windows ne peut pas encore être une cible ; (3) `tests/deploy.rs` (faux `ssh` en script shell) et un test d'outils ne tournent que sous Unix ; (4) essais faits sur les machines de l'intégration continue, jamais sur un poste réel. |
| A3 | Se connecte à n'importe quel modèle : Anthropic, et tout serveur compatible OpenAI (OpenAI, Gemini, Mistral, Ollama, vLLM, OpenRouter), comme dans Talixio AI Assistant. | ✅ |
| A4 | Exécutable de petite taille. | ✅ profil de compilation optimisé en taille |
| A5 | Peut être installé en service ou en démon sur une machine. | 🟡 `talixio-agent service install` (décision 28, v0.11.0) : le maître repart au démarrage de la machine et après une panne. Linux : unité systemd, vérifiée par `systemd-analyze`, pas encore essayée sur une machine qui redémarre. macOS (launchd) et Windows (tâche planifiée à l'ouverture de session, sans relance) : écrits, non essayés. Les agents déclarés permanents sont recréés au redémarrage (décision 30). |
| A6 | Le premier agent installé sur une machine peut y tourner en service et servir de relais pour lancer les autres. | ❓ |

### Droits et cloisonnement

| N° | Exigence | État |
|---|---|---|
| D1 | Tout est refusé par défaut. Les droits sont : lecture de dossiers, écriture de dossiers, commandes autorisées, création d'enfants, modèles, budget. | ✅ |
| D2 | Les commandes sont une liste fermée, sans shell : un programme (chemin absolu) et des arguments contrôlés position par position. Un argument libre n'est jamais une option ; un chemin passé à une commande est vérifié contre les droits de lecture ou d'écriture. | ✅ dans le process ; voir D5 |
| D3 | Un enfant ne reçoit jamais plus de droits que son parent. | ✅ |
| D4 | Chaque appel d'outil est revérifié par le process, quoi que le modèle demande. | ✅ |
| D5 | Cloisonnement par l'OS en plus du contrôle interne : utilisateur dédié, conteneur, Landlock/seccomp sous Linux, chroot selon les cas. | ⬜ **tant qu'il manque, une commande autorisée a tous les droits du compte du process** (§7) |
| D6 | Les clés des modèles ne vivent qu'au niveau 0 (coffre). Les appels de modèle des enfants remontent de parent en parent jusqu'au maître. | 🟡 relais fait ; clés lues dans un fichier en 0600 ou dans l'environnement du maître, mémoire et environnement du process fermés aux autres process ; pas encore de coffre chiffré |
| D7 | Budget de tokens par agent, descendance comprise, contrôlé par le parent. Chaque appel réserve sa part avant de partir ; le budget du maître vaut pour toute la grappe. | ✅ |
| D8 | Chaque action d'un agent est journalisée et remonte jusqu'au maître. | ✅ |
| D9 | Les actions sensibles peuvent exiger une validation humaine, qui remonte jusqu'à l'interface. | 🟡 v0.32.0 (décision 52) : une règle de commande `approval = true` (configuration ou paquet) fait attendre chaque lancement le « oui » d'une personne ; la demande monte de parent en parent jusqu'au maître (`/api/approvals`), aucun agent ne répond à la place d'une personne, l'accord ne se perd pas en descendant ; refus ou une heure sans réponse : la commande ne part pas. Testé avec de vrais process (`tests/approvals.rs`). Reste : la page de l'interface, les notifications |
| D10 | Ce que dit un enfant est une donnée pour son parent, jamais un ordre. | 🟡 chaque message entre dans une balise à marqueur secret, infalsifiable par son contenu ; comptes rendus bornés et refusés hors mission. Une injection reste possible par le sens du texte : D9 est le vrai garde-fou |
| D11 | Passe de sécurité dédiée sur le code, les connexions et le cloisonnement, à chaque étape. | 🟡 première passe faite et traitée (§7) ; à refaire à chaque étape |
| D12 | Le dossier d'état d'un agent (jeton de l'API, journaux) et les fichiers de clés sont interdits à ses outils, quels que soient ses droits. | ✅ |
| D13 | Rien de ce qu'un agent lance ne lui survit : ses commandes et ce qu'elles ont lancé s'arrêtent avec elles, et avec lui. | ✅ sous Linux (groupes de process) |

### Grappe et communication

| N° | Exigence | État |
|---|---|---|
| G1 | Un agent qui en a le droit crée des enfants et choisit lui-même leur rôle, leurs instructions et leurs droits. Toute la configuration se fait par l'agent. | ✅ |
| G2 | Un enfant ne communique qu'avec son parent. Le maître reçoit ainsi tout ce qui remonte. | ✅ ; v0.62.0 (décision 83) : deux agents peuvent s'écrire, toujours à travers leurs parents, et seulement si ceux-ci l'ouvrent |
| G3 | Un enfant peut demander de l'aide à son parent (information, droit, décision). | ✅ outil `ask_parent` |
| G4 | L'enfant doit voir son parent : c'est lui qui se connecte. Le parent installe et lance l'enfant par le moyen de son choix. | ✅ en local |
| G5 | Déploiement d'un enfant : sur la machine, dans Docker, par SSH, ou par un autre moyen d'accès distant. | 🟡 local, SSH et Docker (le maître seul déploie hors de sa machine ; même processeur ; exécutable statique pour ne pas dépendre de la distribution). Essayé avec un faux `ssh` ; pas encore sur une vraie machine ni un vrai démon Docker |
| G6 | Lien chiffré et authentifié dès qu'il quitte la machine (port HTTPS ou TCP ouvert par le parent). | ✅ TLS 1.3 partout (lien et API) ; l'enfant n'accepte que le certificat de son parent, épinglé au lancement ; authentification mutuelle liée à ce certificat |
| G7 | Lien coupé : l'enfant se met en veille ; si le parent ne revient pas, il s'éteint avec sa descendance. Jamais d'enfant autonome sans parent. | ✅ |
| G8 | Aucun message perdu pendant une coupure. | ✅ numérotation et acquittement |
| G9 | Un parent peut arrêter un enfant. | ✅ |
| G10 | Un parent peut désinstaller un enfant de la machine où il l'a déployé. | ✅ à l'arrêt de l'enfant ou du maître : exécutable, base et journal retirés de la cible ; conteneur supprimé |
| G11 | Chaque agent a un nom et un rôle, et déclare sa machine, son OS et son adresse IP. | ✅ |
| G12 | Un parent ne conclut pas sa mission tant qu'un de ses enfants travaille encore : il attend son compte rendu, ou l'arrête d'abord. Sinon il rendrait un résultat qu'il n'a pas, et son propre parent arrêterait la branche en plein travail. | ✅ `finish_mission` refusé avec le nom des enfants au travail ; test dans `tests/tree.rs` |

### Autonomie

| N° | Exigence | État |
|---|---|---|
| M1 | Une mission a un objectif et un critère de réussite mesurable ; sans les deux, elle est refusée. | ✅ |
| M2 | L'agent itère seul jusqu'à atteindre le critère : il agit, mesure, corrige. S'il s'arrête sans conclure, il est relancé. | ✅ |
| M3 | Mission accomplie ou impossible : l'agent rend compte, preuves à l'appui, se met en pause, et attend de nouvelles consignes de son parent. | ✅ outil `finish_mission` |
| M4 | Missions longues : la conversation d'un agent ne doit pas déborder la fenêtre du modèle. | ⬜ |
| M5 | Accès au web pour les missions qui en ont besoin (navigation, connexion à des sites). | ⬜ |

### Budgets et quotas

| N° | Exigence | État |
|---|---|---|
| B1 | Chaque agent a un budget, et le répartit lui-même entre ses enfants. La règle vaut en cascade, à chaque niveau. | 🟡 un parent fixe le budget de chaque enfant, au plus égal au sien, et chaque appel est compté à tous les niveaux qu'il traverse. Manque : la somme des budgets distribués n'est pas plafonnée par ce qui reste au parent |
| B2 | Un agent connaît son budget et ce qu'il en reste, et en tient compte quand il délègue : pas de dépense libre. | ⬜ aujourd'hui il ne voit ni l'un ni l'autre ; à mettre dans ses consignes et dans ses outils |
| B3 | Arrivé à un seuil de son budget, l'agent prévient son parent ; budget épuisé, il s'arrête et attend. L'alerte remonte de parent en parent. | 🟡 budget épuisé : l'agent rend compte à son parent et se met en pause. Manque : l'alerte avant la fin, et sa remontée |
| B4 | Budget en argent, pas seulement en tokens : une clé d'API prépayée a un solde. | ⬜ il faut le prix de chaque modèle dans la configuration |
| B5 | Quotas d'un abonnement (fenêtres d'usage) : les voir, et les répartir comme un budget. | 🟡 v0.32.0 : plafond dur des tours `claude` simultanés (`claude_max_parallel`, 4 par défaut, 16 au plus) et par jour (`claude_max_per_day`) ; dépense par jour et par modèle lisible par l'assistant (`GET /api/spend`), qui tient le registre des quotas. Le reste de la fenêtre d'abonnement n'est pas lu (Q8) |
| B6 | Budgets et consommation visibles dans l'interface, agent par agent. | 🟡 tokens et appels de service (utilisés / permis, par nature) dans `/api/tree` et la fiche de chaque agent ; reste : l'alerte et le reste en argent |

### Fournisseurs, modèles et capacités

Demandé le 2026-11-20, sur le modèle de Talixio AI Assistant. Rien n'est codé.

| N° | Exigence | État |
|---|---|---|
| F1 | Le maître tient un catalogue de fournisseurs ; chaque fournisseur offre des modèles de plusieurs natures : texte (LLM), image, voix, et d'autres. | 🟡 Catalogue embarqué (`catalog.toml`, repris de l'assistant : 14 fournisseurs, 61 modèles, prévision et décision comprises, avec pays, Europe ou non, niveau de confiance, nature, qualité de 1 à 10, prix indicatifs), servi par `GET /api/models`. Écran « Fournisseurs » : une table, connecté ou non. Écran « Modèles » : par fournisseur, activé (alias du maître, qui l'utilise, à qui il est accordé) ou non. Un modèle configuré est rattaché à son fournisseur par la machine qui le sert ; jamais la clé. Chaque modèle du catalogue dit s'il est appelable (le maître a un connecteur pour sa nature chez ce fournisseur) et comment le déclarer (`provider`, `nature`). Depuis la v0.10.0, on se connecte à un fournisseur et on active ses modèles depuis la page, sans toucher à la configuration ni redémarrer (décision 26) : clé collée une fois, ou autorisation dans le navigateur quand le fournisseur en offre une sans préparation (OpenRouter). `catalog_file` remplace le catalogue embarqué. Reste : Infomaniak, TypeSafe AI et Nixtla, qui se déclarent encore dans la configuration (adresse dépendante du compte, ou pas de connecteur) ; prix et fins de vie lus dans un inventaire depuis la v0.65.0 (décision 88), les nouveaux modèles restant à ajouter au catalogue ; essai chez un vrai fournisseur. |
| F2 | Un agent reçoit le droit d'utiliser tel modèle de tel fournisseur, nature par nature. Ses enfants n'en reçoivent jamais plus. | ✅ `capabilities.models` (les alias, toutes natures) et `capabilities.max_calls` (nombre d'appels par nature de service : une nature absente vaut zéro). Un enfant reçoit son modèle de conversation, plus les seuls modèles de service que son parent lui confie nommément, et jamais plus d'appels que lui (tests). |
| F3 | À la création d'un enfant, le parent choisit son modèle, son niveau d'effort, la taille de son contexte, ses instructions, et ses capacités (texte, image, voix), en plus de ses droits sur les dossiers et les commandes. | 🟡 modèle, instructions, droits, et capacités de service (`models`, `max_calls` dans `spawn_agent`) ; l'effort et le contexte sont fixés par l'alias, pas par enfant |
| F4 | Les appels d'image et de voix passent par le maître, comme ceux de texte : les clés ne descendent jamais, et chaque appel est compté dans le budget. | 🟡 Fait pour sept natures : transcription, synthèse vocale, image, plongements (recherche par le sens dans la mémoire), prévision, décision, et lecture d'image par un modèle de texte (`vision`). Les appels remontent par le lien jusqu'au maître (décision 25), comptés en appels par nature à chaque niveau. Revue de sécurité indépendante faite (§7, quatrième passe). Testé avec de faux fournisseurs, de bout en bout par un vrai enfant ; **aucun essai encore chez un vrai fournisseur** (pas de clé dans l'environnement de développement). Reste : compter en argent (B4), une image rendue par adresse (refusée aujourd'hui), le son en flux. |

### Répertoire des rôles et apprentissage

Demandé le 2026-11-20. Rien n'est codé.

| N° | Exigence | État |
|---|---|---|
| R1 | Chaque rôle créé dans la grappe (nom, rôle, instructions, droits demandés, modèle, contexte de la mission) remonte au maître, qui le range dans un répertoire qui dure. | 🟡 le maître inscrit dans sa base chaque agent vu dans l'arbre (nom, rôle, modèle, parent, niveau, cible, droits accordés, dates), à tout niveau ; `GET /api/roles`, écran « Rôles ». Mission, critère et consignes ne sont connus que pour les enfants directs du maître : pour les niveaux plus bas, ils ne remontent pas encore (Q11) |
| R2 | Tout agent, à n'importe quel niveau, peut interroger ce répertoire avant de créer un enfant, pour reprendre un rôle qui existe déjà et convient au contexte. | ⬜ |
| R3 | Le répertoire apprend : pour chaque rôle, ce que ses missions ont donné (réussie, échouée, impossible, coût), pour que les rôles qui marchent soient préférés et les autres corrigés. | ⬜ |

### Stockage et mémoire

| N° | Exigence | État |
|---|---|---|
| S1 | Chaque agent a un endroit à lui pour travailler et déposer ses fichiers. | ❓ voir Q7 |
| S2 | Chaque agent a une petite mémoire qui dure : ses consignes, ce qu'il a appris, où il en est. Elle survit à un redémarrage. | 🟡 chaque agent a sa base SQLite et y tient ses notes (`memory_write`, `memory_read`), relues dans son prompt au démarrage. Celle du maître survit aux redémarrages ; celle d'un enfant ordinaire dure le temps de sa vie ; celle d'un agent permanent le suit d'une vie à l'autre (décision 30, test de bout en bout) |
| S3 | Le journal et l'état de la grappe survivent à un redémarrage du maître. | 🟡 journal sur disque (SQLite), repris au démarrage ; les agents permanents du maître sont recréés (décision 30) ; les agents ordinaires et les conversations ne le sont pas |

### Pilotage

| N° | Exigence | État |
|---|---|---|
| P1 | API JSON au niveau du maître, utilisable par Talixio AI Assistant. | ✅ v0.32.0 : jetons à portée réduite (`read`, `message`, `approve`, `admin`), objet mission, dépense, accords (décision 52). Reste : le connecteur côté assistant |
| P2 | Interface web soignée, faite avec la bibliothèque shadcn/ui personnalisée, à l'identité propre : la grappe en direct, chaque agent avec nom, rôle, machine, IP, état ; le fil des messages ; le dialogue avec le maître ; les commandes et à qui elles sont confiées ; les fournisseurs et modèles ; les rôles. | ✅ servie par le maître à `/` (React, shadcn/ui, Tailwind ; décision 22) : Grappe, Dialogue, Journal, Commandes, Modèles, Rôles, Nouveautés ; clair et sombre ; téléphone. Reste : revue de sécurité indépendante de l'interface |
| P3 | Vue de la grappe et du journal en ligne de commande. | ✅ |
| P5 | Notes de version, tenues à chaque version, lisibles en ligne de commande et dans l'interface web. | 🟡 `releases.toml` embarqué, `talixio-agent releases`, `GET /api/releases` ; écran « Nouveautés » de l'interface |
| P6 | Tâches planifiées : le maître lance seul un travail régulier ; une page les montre toutes et permet de les créer, modifier, lancer, suspendre et supprimer. | ✅ décision 33 ; page « Tâches » |
| P4 | Pilotage depuis un téléphone (Android) : discuter avec le maître, voir la grappe, être prévenu. | 🟡 l'interface s'adapte au téléphone et porte un manifeste d'application ; l'installation demande un certificat reconnu ; pas encore de notification |

## 4. Décisions

1. **Un seul exécutable**, le même pour le maître et les enfants (`root`, `child`).
2. **L'enfant se connecte au parent** (WebSocket). Le parent n'a pas à joindre l'enfant une
   fois celui-ci lancé. Hypothèse retenue : un enfant peut toujours atteindre l'adresse de son parent.
3. **Secret par enfant**, créé par le parent au lancement et transmis sur l'entrée standard du
   process : ni dans la ligne de commande, ni dans l'environnement. Il ne circule jamais sur le
   lien : à chaque connexion, parent et enfant se prouvent l'un à l'autre qu'ils le détiennent
   (défi-réponse HMAC-SHA256). Un faux parent n'apprend rien et ne peut ni commander ni arrêter l'enfant.
4. **Les clés des modèles ne descendent jamais.** Un enfant demande un modèle par son alias ;
   chaque parent vérifie l'alias et le budget, puis relaie vers le haut.
5. **Les droits s'atténuent** : `check_grant` refuse tout droit que le parent n'a pas lui-même.
   Le modèle et le mode de déploiement de l'enfant sont fixés par le parent, pas par l'enfant.
6. **L'environnement est nettoyé** pour tout process lancé par un agent (enfant ou commande) :
   seules quelques variables neutres passent.
7. **Ce qu'un enfant déclare n'est pas cru** : son identité, ses droits et sa consommation affichés
   sont ceux que le parent connaît. L'arbre qu'il déclare est borné et nettoyé, et il ne peut pas y
   revendiquer un agent d'une autre branche. Ses événements de journal sont signés du nom que le
   parent lui connaît.
8. **Seuls `ask_parent` et `finish_mission` parviennent au parent.** Le reste de ce qu'écrit un
   enfant va au journal, pas dans la conversation du parent.
9. **Tout est chiffré, sans autorité de certification à gérer.** Chaque agent qui écoute a son
   certificat, signé par lui-même ; le lien et l'API sont en TLS 1.3, jamais en clair. L'enfant
   reçoit au lancement l'empreinte du certificat de son parent et refuse tout autre
   correspondant. La preuve du secret partagé inclut cette empreinte : elle ne vaut que sur
   cette connexion, ce qui exclut l'écoute comme le relais. Le certificat du maître est gardé
   dans le dossier d'état (son empreinte sert à la ligne de commande) ; l'exploitant peut
   fournir le sien (`[tls]`), d'une autorité reconnue, pour les navigateurs.
10. **Interface** : React et shadcn/ui, compilée puis embarquée dans l'exécutable du maître. Elle
    n'utilise que l'API JSON publique.
11. **Les dossiers accordés sont des chemins réels**, résolus une fois quand le droit est donné. Un
    lien symbolique ne peut ni élargir un droit, ni faire écrire ailleurs ; un fichier est ouvert
    sans suivre de lien, puis revérifié une fois ouvert.
12. **Chaque message entre dans la conversation d'un agent sous une balise à marqueur secret**,
    propre à l'agent et tiré au hasard. Le contenu d'un message ne peut donc pas se faire passer
    pour un autre interlocuteur. Un tour qui échoue est retiré de la conversation.
13. **Une erreur de fournisseur de modèle reste chez le maître** (journal) ; les enfants n'en
    reçoivent qu'un message neutre.
14. **SQLite est embarqué dans l'exécutable**, le même pour tous les agents (environ 1 Mo de plus).
    Chaque agent a sa base dans le dossier d'état : `talixio.db` pour le maître,
    `agents/<identifiant>.db` pour un enfant. Elle n'est accessible que par les outils de mémoire :
    le dossier d'état reste interdit aux outils de fichiers et de commandes.
15. **Le maître tourne sur un serveur toujours allumé** (une VM), pas sur un poste. Le poste et le
    téléphone ne servent qu'à l'interface.
16. **Le début de la conversation d'un agent ne change jamais** : consignes, droits et mémoire
    sont figés au démarrage, et toute information nouvelle (note de mémoire, message, résultat)
    s'ajoute à la fin. C'est la condition pour que le cache du fournisseur de modèles serve :
    modifier le début ferait repayer toute la conversation à chaque appel.
17. **Hors de la machine, c'est la cible qui borne les droits** : chaque cible de déploiement
    (`[targets.<nom>]`, SSH ou Docker) porte son plafond de dossiers et de commandes, écrit par
    l'humain dans la configuration du maître. Un enfant déployé ne reçoit jamais plus que ce
    plafond, quoi que demande son parent, et il le revérifie à l'arrivée sur les chemins réels de
    sa machine. Modèles, budget et descendance restent bornés par le parent. Seul le maître
    déploie sur une cible ; les descendants d'un agent déployé naissent sur sa machine.
18. **SSH : rien d'interactif, rien de deviné.** Machine déjà connue exigée (jamais de confiance
    à la première vue), pas de transfert d'agent ni de port ; l'exécutable et les consignes
    passent par l'entrée standard de `ssh`, jamais par la ligne de commande. Tout ce qui vient de
    la configuration d'une cible est validé caractère par caractère : rien ne peut y passer pour
    une option ou une commande.
19. **Docker : conteneur jetable et fermé.** Aucune capacité, pas de nouveaux privilèges, système
    en lecture seule, mémoire et process bornés, état en mémoire, jamais root, image jamais
    téléchargée d'office, seuls les montages de la cible.
21. **L'exécutable de déploiement est statique** (cible `x86_64-unknown-linux-musl`) : aucune
    bibliothèque du système, donc aucune dépendance à la glibc ni à la distribution de la machine
    d'arrivée. Tout ce qui est en C (SQLite, la cryptographie de TLS) est compilé dedans. Essayé :
    5,3 Mo contre 5,2 Mo en dynamique, tous les tests passent. Pas de paquets Debian : un
    exécutable seul reste plus simple à déposer et à retirer. Prix à connaître : l'allocateur de
    musl est plus lent sous forte charge (sans effet pour un agent, qui attend surtout son
    modèle), et la résolution de noms ignore NSS (pas de LDAP ni de mDNS ; `/etc/hosts` et DNS
    seulement).
22. **L'interface web est une application React faite avec shadcn/ui** (`web/` : Vite, Tailwind,
    composants shadcn sur Base UI), à la demande de l'utilisateur, avec un thème propre à Talixio
    (`web/src/index.css` : papier chaud, encre verte, un seul signal vert acide réservé à ce qui
    vit ou à la page ouverte ; Instrument Sans, et JetBrains Mono pour les seules données).
    Le résultat construit (`web/dist/`, noms de fichiers fixes, polices comprises) est **gardé au
    dépôt** et embarqué dans l'exécutable : `cargo build` n'a toujours pas besoin de Node, et
    l'intégration continue vérifie que `dist/` correspond bien aux sources. Elle est servie sans
    jeton (elle ne contient rien de secret) ; toute donnée passe par l'API, avec le jeton saisi
    par l'utilisateur, gardé dans le navigateur (session, ou appareil s'il le demande).
    Politique de contenu stricte, inchangée : aucun script ni style en ligne, aucune ressource
    extérieure (polices embarquées), jamais dans un cadre ; tout texte venu de la grappe est posé
    comme du texte (React l'échappe ; `dangerouslySetInnerHTML` est proscrit). Coût : environ
    500 Ko de plus dans l'exécutable. Les dépendances npm ne servent qu'à la construction ; ce
    qui en reste dans `dist/` (React, Base UI, icônes) s'exécute dans le navigateur de
    l'exploitant, sous la politique de contenu.
23. **La configuration d'un enfant est scellée.** Au lancement, l'enfant ne reçoit en clair que
    de quoi joindre son parent (adresse, empreinte du certificat, identifiant, secret du lien).
    Tout le reste (nom, rôle, instructions, modèle, droits, plafond, interdits, limites) est
    chiffré et signé d'un bloc (ChaCha20-Poly1305), avec une clé neuve par enfant que seul le
    parent détient. L'enfant va la chercher sur le lien chiffré : le parent prouve d'abord qui il
    est (certificat épinglé, puis secret), l'enfant ensuite, et la clé n'est remise qu'une fois.
    L'enveloppe est liée à l'identifiant de l'enfant, au certificat et à l'adresse du parent.
    Ce que cela garantit : la configuration ne peut être ni lue ni modifiée en chemin ou au
    repos (tube, canal SSH, entrée du conteneur, et demain fichier d'un agent permanent), et un
    agent ne démarre jamais avec autre chose que ce que son parent a écrit. Ce que cela ne
    garantit pas : un process d'agent dont le code serait remplacé ou détourné n'est tenu par
    aucun chiffrement ; ce qui le borne alors, c'est ce que le parent vérifie lui-même (modèles,
    budget, taille de l'arbre, messages) et le cloisonnement par le système (D5).
24. **Les journaux sont bornés par le parent.** `log_max_bytes` (maître) descend dans la
    configuration scellée. Le parent fait tourner les journaux de ses enfants locaux et de ses
    conteneurs ; un agent déployé par SSH fait tourner le sien. Le journal SQLite du maître
    garde ses 200 000 derniers événements.
25. **Les modèles de service passent par le maître, comptés en appels.** Un modèle a une nature :
    `llm` (défaut ; `vision = true` s'il lit les images), `transcription`, `speech`, `image`,
    `embedding`, `forecast`, `decision`. Le maître parle quatre familles d'API : `openai`
    (transcription, voix, image, plongements, chez tout serveur compatible), `elevenlabs` (voix),
    `timesfm` (prévision : `POST /forecast`), `systemone` (décision : `POST /v1/systemone`).
    Un agent demande un service à son parent (`service_request`) ; chaque niveau revérifie
    l'alias, les bornes de la demande et le quota, et seul le maître appelle le fournisseur.
    - **Le quota se compte en appels, par nature** (`capabilities.max_calls`), descendance
      comprise. Une nature absente : aucun appel, même si le modèle est accordé. On avait d'abord
      pensé compter des minutes et des images : la durée d'un son ne se mesure pas de façon sûre
      avant l'appel, alors que chaque appel est borné en taille. Un appel parti chez le
      fournisseur est compté, abouti ou non (le fournisseur l'a peut-être facturé) ; seul un
      refus avant tout envoi est gratuit. Un appel de service n'est jamais retenté, ni par le
      maître, ni après une coupure du lien ; l'attente d'une réponse est bornée à 11 minutes.
    - **Bornes** : son ou image de 8 Mio au plus ; image à lire de 4 Mio ; texte à dire ou à
      dessiner de 4 000 caractères ; 64 textes de 8 000 caractères par appel de plongements,
      vecteurs de 4 096 dimensions au plus ; série de 3 à 5 000 valeurs, horizon de 256 pas ;
      état de 60 000 caractères et 20 questions pour une décision ; quatre appels de service
      simultanés par enfant.
    - **Rien ne sort de l'adresse configurée.** Le maître ne suit aucune redirection d'un
      fournisseur, pour le texte comme pour les services. Voix, langue, taille et nom de fichier sont
      réduits à des mots simples avant de former une adresse ou un formulaire. Une image que le
      fournisseur rend par adresse n'est pas suivie. La réponse est lue sous une borne, et
      vérifiée : une image doit en être une (PNG, JPEG, WebP), un son aussi (premiers octets),
      une décision ne garde que les
      questions posées, les options proposées et des nombres bornés.
    - **Ce que rend un service est une donnée** : texte transcrit nettoyé, et dit comme tel à
      l'agent. Le détail d'une panne de fournisseur reste au journal du maître.
    - **Seul un son part en transcription** (premiers octets reconnus), pas n'importe quel
      fichier lisible. Les images jointes à une demande de texte sont revérifiées à chaque
      niveau : huit au plus, 4 Mio chacune, format connu, modèle `vision` exigé.
    - **Un enfant n'a qu'un modèle de conversation** ; `spawn_agent` ne lui confie en plus que
      des modèles de service (ou `vision`).
    - **Les fichiers passent par les droits de l'agent** : le son ou l'image à lire dans ses
      dossiers lisibles, le son ou l'image produits dans ses dossiers inscriptibles, vérifiés
      avant de dépenser un appel.
    - **Recherche par le sens** (`memory_search`) : les notes de l'agent partent chez le
      fournisseur de plongements. Les vecteurs sont gardés dans sa base (table `vectors`) : seules
      les notes nouvelles ou modifiées, et la question, coûtent un appel.
26. **On se connecte à un fournisseur et on active un modèle depuis l'interface, à chaud.**
    (`src/connect.rs`, v0.10.0.)
    - **Où va la clé** : seulement à l'adresse que le catalogue donne pour ce fournisseur. La
      page ne choisit jamais une adresse ; le maître ne suit aucune redirection. La clé est
      d'abord essayée (liste des modèles du fournisseur) : refusée (401, 403), elle n'est pas
      gardée ; ni oui ni non (pas de liste à cette adresse), elle est gardée et dite « non
      vérifiée ».
    - **Où elle reste** : `<state_dir>/keys/<fournisseur>.key`, fichier créé vide et fermé au
      compte du maître avant d'être rempli. Le dossier d'état est interdit aux outils des
      agents. Aucune route ne la rend ; le journal dit « fournisseur connecté », jamais la clé.
      Ce qui est connecté et activé (sans secret) est dans `<state_dir>/connections.json`,
      repris au démarrage.
    - **Activer** un modèle d'un fournisseur connecté lui donne un alias et l'ajoute aux
      droits du maître, qui peut alors l'accorder ; pour un modèle de service, on donne le
      nombre d'appels de sa nature (un million au plus). Un alias déjà pris est refusé :
      l'interface ne masque jamais un modèle de la configuration. **Désactiver** ou
      **déconnecter** ne touche que ce qui a été fait depuis l'interface, et se refuse tant
      qu'un agent en vie détient le modèle. La configuration reste la base ; l'interface n'y
      écrit pas.
    - **OAuth** quand le fournisseur l'offre sans application à enregistrer (aujourd'hui
      OpenRouter, PKCE S256) : le secret de vérification ne quitte pas le maître, le retour
      ne peut viser que la page d'où vient la demande, un code ne sert qu'une fois et dans
      les dix minutes. Ailleurs (OpenAI, Anthropic, Gemini, Mistral, OVHcloud, AKI.IO,
      Scaleway, ElevenLabs, DeepSeek), il n'existe pas d'autorisation utilisable par un outil
      tiers sans enregistrement préalable : la page demande une clé et donne le lien vers la
      page du fournisseur où la créer. L'abonnement Claude (Pro, Max) n'est pas utilisable
      par des agents tiers : Anthropic se connecte par clé d'API.
    - **Qui peut le faire** : quiconque détient le jeton de l'API, qui pouvait déjà parler au
      maître et arrêter des agents. Il peut désormais aussi engager une dépense chez un
      fournisseur avec la clé donnée ; il ne peut ni lire une clé, ni l'envoyer ailleurs.
27. **Une version téléchargeable par système, installée en une ligne.** À chaque étiquette
    `vX.Y.Z`, l'intégration continue (`.github/workflows/release.yml`) compile un exécutable
    pour Linux (x86_64 et ARM, statiques), macOS (ARM et x86_64) et Windows (x86_64), refuse
    une étiquette qui n'est pas la version du code (les fichiers macOS suivent, par
    `release-macos.yml`, sans retenir les autres : 2026-12-24), et publie le tout avec `SHA256SUMS` et
    deux scripts (`scripts/install.sh`, `scripts/install.ps1`). Le script ne fait que
    télécharger en HTTPS, vérifier l'empreinte et poser l'exécutable dans un dossier de
    l'utilisateur : ni root, ni service, ni lancement. Limites : l'empreinte vient de la même
    publication que l'exécutable (pas de signature) ; les exécutables macOS et Windows ne sont
    pas signés par un certificat d'éditeur, le système peut demander une confirmation au
    premier lancement ; un dépôt privé ne se télécharge pas sans compte.
28. **Le maître s'installe en service du système.** `talixio-agent service install` écrit la
    définition du service et le démarre ; `service uninstall` la retire sans toucher à la
    configuration, aux clés ni au dossier d'état ; `service status` montre son état ; `--print`
    montre ce qui serait fait, sans rien faire.
    - **Linux** : unité systemd du compte (`~/.config/systemd/user/`), relancée après une
      panne (`Restart=on-failure`), sans gain de privilèges possible (`NoNewPrivileges`).
      Lancée en root, la commande exige `--user <compte>` et écrit une unité du système qui
      tourne sous ce compte : le maître ne tourne jamais en root.
    - **macOS** : agent launchd du compte, relancé après une panne ; il démarre à l'ouverture
      de la session.
    - **Windows** : tâche planifiée à l'ouverture de session, sans droits élevés ; pas de
      relance après une panne (un vrai service Windows reste à faire).
    - **Aucun secret dans la définition.** Les clés restent dans leurs fichiers (`api_key_file`,
      ou saisies dans l'interface) ; sous Linux, `--env-file` désigne un fichier
      d'environnement fermé aux autres comptes. La configuration est relue avant
      l'installation : un service ne démarre pas en boucle sur une configuration fausse.
    - Les chemins entrent dans la définition tels quels : un chemin relatif, ou portant un
      guillemet, un retour à la ligne, `%`, `$`, `<`, `>`, `&`, `;` ou `|` est refusé.
    - En unité du système, systemd relit ces chemins en root à chaque démarrage : l'exécutable,
      la configuration, le dossier de travail et tous leurs dossiers parents doivent
      appartenir à root ou au compte du service, sans écriture pour le groupe ni les autres ;
      le fichier d'environnement, à root seul. Le compte ne doit pas avoir l'uid 0. L'unité du
      système retire toutes les capacités et ferme le noyau, les groupes de contrôle, l'horloge
      et le nom de machine.
    - **Ce qui revient au redémarrage** : le maître, son journal, sa mémoire, le répertoire
      des rôles, les fournisseurs connectés, les modèles activés, et ses agents permanents
      (décision 30). **Ce qui ne revient pas** : les agents ordinaires et les conversations.
    - Le journal d'activité des agents suit la sortie du maître : journald sous Linux,
      `~/Library/Logs` sous macOS. Il ne porte ni clé ni jeton, mais ce que les agents
      traitent s'y lit : le protéger comme le reste.
29. **Une image Docker minimale pour le maître** (`Dockerfile`). L'image finale part de rien
    (`FROM scratch`) et ne contient que l'exécutable statique (6,5 Mo) et une configuration par
    défaut (`docker/talixio.toml`) : ni système, ni shell, ni bibliothèque. Le maître y tourne
    sous un compte sans droit (65532), jamais root. `/data` porte ce qui dure : `/data/work`,
    seul dossier ouvert aux agents, et le dossier d'état. Aucune commande n'est accordée, et
    l'image n'en contient aucune. Le jeton de l'API se donne par `TALIXIO_API_TOKEN` (pas de
    shell pour aller le lire). C'est la façon la plus sûre d'essayer : ce que fait un agent
    reste dans le conteneur et son volume. Limites : les enfants créés là tournent dans le même
    conteneur, sous le même compte ; les cibles SSH et Docker n'y sont pas utilisables (pas de
    client dans l'image). Essayé : l'exécutable seul dans une racine vide, sous le compte 65532
    (démarrage, TLS, interface, API, arrêt propre). L'image elle-même n'a pas pu être
    construite dans l'environnement de développement (pas de démon Docker).
30. **Les agents permanents reviennent après un redémarrage du maître.** `spawn_agent` accepte
    `permanent: true`, chez le maître seulement. Le maître garde alors la demande de création
    dans sa base (table `permanent`). À son démarrage, il rejoue chaque demande par le chemin
    d'une création ordinaire : tous les contrôles sont refaits avec les droits qu'il a à ce
    moment-là, rien n'est repris tel quel. Une demande qui ne passe plus est signalée au
    journal et gardée pour le démarrage suivant.
    - L'agent garde son **identifiant**, donc sa base et sa **mémoire** (cible locale). Sa
      conversation, elle, est perdue : sa mission lui est redonnée avec la consigne de relire
      sa mémoire et de reprendre où il en était ; à sa création, on lui demande d'y noter son
      avancement. La reprise repose donc sur ce que l'agent a noté.
    - Un agent arrêté à la demande (interface, `stop_agent`) n'est plus permanent. Un agent
      perdu (process mort, lien coupé) le reste : il revient au prochain démarrage du maître.
    - Limites : seuls les enfants directs du maître ; un agent déployé ailleurs (SSH, Docker)
      est redéployé, sans sa mémoire restée là-bas ; le compteur de tokens repart de zéro à
      chaque vie, donc un maître qui redémarre en boucle refait dépenser ses agents permanents
      (sous systemd, dix démarrages en cinq minutes au plus) ; l'interface ne montre pas
      encore qu'un agent est permanent ; 64 agents permanents au plus.
31. **Le maître reçoit son modèle comme un autre agent.** Le maître est un agent comme les
    autres, avec plus de moyens, jamais moins : ce qui se fait pour un enfant depuis
    l'interface se fait aussi pour lui. `model` et `[models]` sont facultatifs dans la
    configuration. Sans `model`, le maître démarre sans modèle ni clé ; son interface répond,
    et un message qu'on lui envoie reçoit pour toute réponse la marche à suivre, sans aucun
    appel. Le premier modèle de conversation activé depuis l'interface devient le sien ;
    `POST /api/models/{alias}/default` lui en donne un autre, parmi ceux qu'il peut déjà
    appeler et qui tiennent une conversation (activés d'ici ou déclarés dans la
    configuration). Le choix est gardé dans `connections.json` et repris au démarrage s'il
    est encore dans ses droits ; sinon le maître repart sans modèle, il ne retombe jamais sur
    un autre de lui-même. Désactiver son modèle, ou déconnecter son fournisseur, le laisse
    sans modèle, et le journal le dit.
    - La configuration garde le dernier mot : un `model` écrit là ne se change pas d'ici.
    - Un fournisseur que le catalogue dit `keyless` (OVHcloud) se connecte sans clé : accès
      anonyme, limites basses. Sans clé, aucun en-tête d'autorisation ne part (une fausse
      clé est refusée). Avec l'image Docker, on essaie donc le maître sans compte nulle part.
    - D'abord écarté, puis fait autrement (décision 32) : la connexion par abonnement (Claude Pro/Max,
      ChatGPT). L'assistant la fait pour Claude en pilotant la commande officielle `claude`,
      qui doit alors être installée à côté du maître et faire elle-même chaque appel ; le
      jeton d'abonnement ne s'emploie pas en appelant l'API directement. Incompatible avec
      l'exécutable seul et l'image vide.
    - Changer de modèle en cours de conversation envoie la conversation en cours (résultats
      d'outils compris) au nouveau fournisseur : c'est le geste de la personne qui a le jeton.
32. **L'abonnement Claude passe par la commande officielle `claude`, jamais par l'API.**
    Fournisseur `claude-abonnement` du catalogue, connecteur `claude-code`. Le maître lance
    `claude -p`, non modifié, sous son propre compte ; c'est `claude` qui se connecte (sa
    connexion sur la machine, ou `CLAUDE_CODE_OAUTH_TOKEN` tiré de `claude setup-token`). Le
    maître ne lit, ne garde ni ne transmet aucun jeton d'abonnement, et ne propose pas lui-même
    la connexion à claude.ai : c'est ce que les règles d'Anthropic demandent. Talixio reste un
    exécutable seul : `claude` est un programme externe facultatif, comme `ssh` et `docker`.
    - `claude` tient la boucle d'outils, mais l'interface reste celle des autres connecteurs
      (une demande, une réponse), donc les contrôles aussi. Ses outils intégrés, réglages,
      extensions et serveurs d'outils du compte sont coupés (`--tools ""`,
      `--strict-mcp-config`, `--setting-sources ""`, `--permission-mode dontAsk`). Il n'a que
      les outils de l'agent, servis par un pont (`talixio-agent mcp-bridge`) qu'il lance et
      qui rappelle le maître (`POST /bridge`, jeton tiré pour ce tour). Un appel d'outil est
      retenu et rendu à l'agent comme tout autre ; l'agent l'exécute avec ses droits ; sa
      demande suivante libère l'appel.
    - Une session `claude` par agent et par modèle, reprise d'un tour à l'autre. Sa clé est
      liée, à chaque niveau de l'arbre, à l'enfant reconnu par le lien : un agent ne peut pas
      prendre le tour d'un autre. Si la session est perdue (maître relancé, tour abandonné),
      la conversation est redonnée en clair à une session neuve.
    - `claude` reçoit un environnement réduit : jamais les clés du maître ni le jeton de son
      API ; `ANTHROPIC_API_KEY` est toujours retirée (elle passerait avant l'abonnement).
      Consignes et jeton du pont passent par des fichiers fermés du dossier d'état, pas par
      la ligne de commande.
    - Limites : pas d'images ; un process `claude` par tour actif (quelques centaines de Mo) ;
      un tour qui attend un outil plus de cinq minutes est abandonné et repris dans une
      session neuve ; les tokens d'un tour abandonné ne sont pas comptés ; l'image Docker
      vide ne peut pas l'héberger (`docker/Dockerfile.claude`) ; `claude` garde ses propres
      transcriptions dans le dossier personnel du compte du maître.
    - Garde-fous à l'exécution (huitième passe) : le maître lit ce que `claude` annonce avoir
      en main et tue le tour s'il y a autre chose que les outils de l'agent, ou si `claude`
      appelle autre chose ; seize process au plus, quatre par branche (un enfant du maître et
      sa descendance), deux gardés au maître ; une session n'est reprise que si l'empreinte du
      début de la conversation (consignes comprises) est la même ; `~/.claude`,
      `~/.claude.json` et `CLAUDE_CONFIG_DIR` sont interdits d'office à tous les agents.
    - Ce que `claude_env` laisse passer est de la responsabilité de l'exploitant : une variable
      comme `ANTHROPIC_BASE_URL` change le service que `claude` appelle. Le détenteur du jeton
      d'un tour (le pont, donc `claude`) peut poser des appels d'outils pour ce tour et en
      reçoit les résultats, rien d'autre.
33. **Tâches planifiées : une consigne de la personne, écrite d'avance.** Le maître la reçoit à
    heure fixe (chaque jour, chaque semaine, toutes les N heures) comme un message ordinaire :
    elle ne lui donne aucun droit de plus. Créées, modifiées, lancées et supprimées par l'API de
    pilotage seulement (page « Tâches ») ; gardées dans la base du maître ; aucun outil ne
    permet à un agent d'en créer ni d'en changer. Trente-deux au plus. L'heure est celle de la
    personne (décalage du navigateur, fixé à la création : il ne suit pas le changement d'heure).
    Une échéance manquée pendant un arrêt part une fois au retour. Pas de dépendance ajoutée :
    le calcul des dates est fait à la main (`src/schedule.rs`).
34. **Un exemple complet vit dans le dépôt** (`examples/catalogue`, et depuis la décision 37 le
    paquet `packs/catalogue` pour ses scripts et ses rôles) : une équipe de trois agents
    aux droits opposés (collecteur avec le web, rédacteur avec l'écriture, vérificateur en
    lecture seule) tient à jour le catalogue des modèles. Tout y est de la configuration : règles
    de commandes, script `lire-web` qui borne le web à une liste de sites, consigne à planifier.
    Deux commandes de l'exécutable le servent : `catalog show` (le catalogue embarqué) et
    `catalog check <fichier>` (validité, et ce qui change), qui donne au vérificateur un critère
    mesurable. Le résultat reste une proposition : c'est une personne qui le copie dans le dépôt.
35. **Le navigateur vit dans le conteneur de l'agent qui s'en sert, jamais à côté du maître**
    (demandé après la première passe réelle, où aucune grille de prix officielle n'avait pu être
    lue ; d'abord mis dans l'image du maître, puis retiré à la demande : « au lieu de polluer
    celui du maître »). Le script `lire-page` de l'exemple pilote Chromium par Playwright, avec
    les bornes de `lire-web` : la page et ses cadres sur les sites de la liste, ce qu'elle charge
    sur des noms publics en https, ni image ni téléchargement ni connexion permanente, profil
    jeté, 60 s. L'exécutable ne change pas et ne dépend de rien : l'image `talixio-navigateur`
    (`docker/Dockerfile.navigateur`, `./tools.sh build navigateur`) ne contient que Chromium et
    son pilote ; le maître y lance l'agent par une cible `docker` (décision 19), qui reçoit deux
    réglages : `memory`, et `seccomp`, le chemin d'un filtre d'appels système
    (`docker/chromium-seccomp.json` : celui de Docker plus ce que le bac à sable de Chromium
    demande). Le navigateur exécute ainsi les scripts des pages dans un conteneur jetable, en
    lecture seule, sans capacité, qui ne voit que ses scripts et son dossier de relevés.
    Limites : ce conteneur garde le réseau (limite 8) ; un nom public qui change d'adresse entre
    le contrôle et la connexion n'est pas arrêté ; un site peut refuser un navigateur piloté ;
    un maître lui-même dans Docker ne peut pas encore lancer de conteneur (Q12).
36. **Un maître en conteneur lance ses agents dans des conteneurs voisins** (demandé :
    « créer des Docker avec des agents dedans, avec un contexte isolé »). Sur option explicite
    (`TALIXIO_DOCKER=1 ./tools.sh up claude`), le maître reçoit le socket Docker de la machine,
    qu'il ouvre par le groupe qui le détient, et tourne avec ses agents dans un réseau Docker à
    part. La cible `docker` reçoit ce qu'il faut pour ne dépendre d'aucun chemin de la machine,
    que le maître en conteneur ne connaît pas : `network` (l'agent joint le maître dans ce
    réseau), `agent_in_image` (l'exécutable de l'agent est dans l'image, construite à partir de
    celle du maître), et des montages par `volume` et `subpath` (un sous-dossier du volume du
    maître, jamais le volume entier, où sont ses clés : `subpath` est obligatoire, et jamais
    sous un dossier qu'un autre conteneur écrit). Le conteneur d'un agent reste celui de
    la décision 19 : jetable, lecture seule, aucune capacité, jamais le socket. **Prix, accepté
    pour un premier temps** : qui prend le process du maître commande Docker, donc la machine
    en root (limite 9) ; cela vaut pour tout ce que le maître lance sous son compte (agents à
    côté de lui, commandes permises, `claude`), d'où : aucune règle de commande à arguments
    libres chez un tel maître. Le socket est interdit d'office aux outils des agents, aucune règle de
    commande ne donne `docker` par défaut, et le client Docker sans socket ne peut rien. À
    terme : le maître dans une machine virtuelle. Non essayé : Docker sans droits
    d'administrateur (« rootless »), où le compte sans droit du conteneur n'ouvre sans doute
    pas le socket.
37. **Les paquets : commandes et rôles installés par l'exploitant, jamais par le maître**
    (demandé : « un CLI qui permettrait d'ajouter les commandes, les rôles […] à partir d'un
    catalogue », « indépendant du maître », « on vérifie […] qu'on n'a rien modifié »). Un paquet
    est un dossier : un manifeste (`pack.toml`), des scripts, des textes. Il donne des commandes
    (un script du paquet, avec ses arguments permis, jamais libres) et des rôles (consignes,
    commandes employées, modèle et cible conseillés). `talixio-agent pack list | show | install |
    remove | verify` : les paquets viennent de l'exécutable (le paquet « catalogue », ancien
    exemple) ou d'un dossier (`--from`) ; à terme, d'un service de téléchargement.
    - **Séparation** : le maître n'a aucun outil ni aucune route pour installer. Il lit le
      dossier (`packs_dir`) à son démarrage, et **refuse de démarrer** si ce dossier, un de ses
      fichiers ou un dossier au-dessus lui appartient ou lui est inscriptible, hors montage en
      lecture seule (`packs_unprotected = true` pour un essai) ou si un fichier ne répond plus à l'empreinte
      SHA-256 notée à l'installation (`pack.lock`). Le dossier est interdit à ses outils de
      fichiers. Dans Docker : `./tools.sh pack …` écrit le dossier sur la machine, à votre
      compte ; le maître le reçoit monté en lecture seule.
    - **Revérifié à chaque appel** : la règle d'une commande de paquet porte l'empreinte de son
      programme (`sha256`), qui suit la règle de parent en enfant sans que le modèle la recopie
      et ne peut pas être retirée en route ; l'agent qui lance la commande, où qu'il soit,
      relit le programme et refuse s'il a changé. Une empreinte ne s'écrit pas dans la
      configuration.
    - **Identifiant** (demandé : « les identifier avec un identifiant unique », pour qu'on ne
      contourne pas par le nom) : un paquet a pour identifiant l'empreinte SHA-256 de tout son
      contenu (SHA-1 et MD5 ne résistent plus à une modification voulue). `pack show` et
      `pack verify` le donnent. La configuration du maître peut fixer ses paquets par cet
      identifiant (`[packs] catalogue = "…"`) : le maître ne démarre alors qu'avec exactement
      ces paquets, à ce contenu ; un paquet du même nom et d'un autre contenu est refusé. C'est
      l'ancre hors du dossier des paquets, qui manquait à `pack.lock`. Un rôle se nomme
      « paquet/rôle », une commande porte l'empreinte de son programme : tous deux tiennent
      donc à l'identifiant du paquet.
    - **Rôles** : le maître voit les rôles installés dans ses consignes ; `spawn_agent` avec le
      nom complet d'un rôle installé (« paquet/rôle ») donne à l'enfant les consignes et les commandes du rôle. Dossiers,
      budget et mission restent choisis par le maître, dans ses propres droits.
    - Non fait : interface de navigation (TUI), service de téléchargement et signature des
      paquets (l'empreinte protège ce qui est installé, pas ce qu'on installe : `pack show`
      d'abord), cibles de déploiement dans un paquet, rôles installés dans la page « Rôles ».
20. **Les notes de version ont une source unique**, `releases.toml`, embarquée dans l'exécutable.
    Chaque version y ajoute une entrée ; un test refuse une version sans note.

38. **Le compte dédié : ce que le maître lit est à root** (2026-11-22, demandé : « mettre un
    utilisateur talixio-agent […] et tous les fichiers à root ; le maître ne pourrait pas modifier
    les fichiers »). `sudo talixio-agent service install [--config f.toml]`, en root et sans
    `--user`, met tout en place sous Linux (systemd) :
    - le compte `talixio-agent`, créé s'il manque (`useradd --system`), sans mot de passe, sans
      shell ; refusé s'il a le numéro de root ;
    - `/opt/talixio/talixio-agent` (copie de l'exécutable) et `/opt/talixio/packs` (paquets), à
      root ; `/etc/talixio/talixio.toml`, à root, lisible par le groupe du compte (0640) ;
      `packs_dir = "/opt/talixio/packs"` y est ajouté s'il manque, un autre dossier est refusé ;
    - `/var/lib/talixio`, seul dossier qui appartienne au compte : état, clés saisies dans
      l'interface (Q6), travail ; les chemins relatifs de la configuration en partent. Root le
      crée et le donne, puis n'y écrit plus ;
    - la configuration est d'abord posée à côté et **essayée sous le compte** (`talixio-agent
      check`, nouvelle commande : charge la configuration comme le maître, paquets compris, sans
      rien lancer) ; refusée, rien n'est changé ; acceptée, l'ancienne est gardée en
      `talixio.toml.ancien` ;
    - l'unité ajoute `ProtectSystem=full` et `ReadOnlyPaths=/opt/talixio /etc/talixio` : même un
      droit de fichier mal remis ne rend pas ces dossiers inscriptibles au maître.
    Ensuite `sudo talixio-agent pack install <nom>` vise `/opt/talixio/packs` sans option (sans
    root : refus qui dit pourquoi). Modifier la configuration demande `sudo` puis un redémarrage
    du service : c'est le but. `--user <compte>` garde l'ancien mode (un compte à vous, fichiers
    là où ils sont). `--print` montre tout sans rien faire. macOS et Windows : pas encore. Dans
    Docker, l'équivalent existe déjà (dossier des paquets monté en lecture seule, décision 37).

39. **Les rôles installés se voient dans l'interface** (2026-11-22). `GET /api/roles` rend, en
    plus du répertoire des agents créés, `installed` : pour chaque rôle installé, son nom
    (« paquet/rôle »), son paquet, la version et l'identifiant de celui-ci, sa description, ses
    consignes, le modèle et la cible conseillés, ses commandes avec leur empreinte. La page
    « Rôles » les montre avant les agents créés, avec le nombre d'agents qui en sont issus. Lecture
    seule : rien ne s'installe ni ne se modifie depuis l'interface (décision 37). À la création
    d'un agent par un rôle installé, le journal note le paquet, sa version et son identifiant.

40. **Le dépôt de paquets signé** (2026-11-22, « à terme un service qui permettra d'accéder et
    de télécharger des rôles, des commandes »). Un dépôt est un dossier de fichiers statiques, à
    déposer derrière n'importe quel serveur https, sans programme côté serveur :
    `index.toml` (chaque paquet : nom, version, description, identifiant, et pour chaque fichier
    son nom, sa taille, son SHA-256), `index.toml.sig` (signature Ed25519 de l'index, précédé d'un
    préfixe de domaine), `<nom>/<version>/<fichier>`. `src/depot.rs`.
    - **Rien sans signature.** `pack list|show|install --depot https://… --key <clé publique>` :
      l'index est vérifié avant d'être analysé, contre les clés de l'exécutable (`TRUSTED_KEYS`,
      aucune pour l'instant) et celles que l'exploitant donne (`--key`, `TALIXIO_PACK_KEY`). Sans
      clé de confiance, ou sans signature valable : refus. `http://` : refus.
    - **L'hébergeur n'est pas de confiance.** Chaque fichier est vérifié contre l'empreinte de
      l'index signé, et le paquet reconstitué contre son identifiant ; un fichier changé est
      refusé et rien n'est installé. Aucune redirection n'est suivie. L'index signé est lui-même lu
      avec prudence (noms sans chemin, tailles bornées).
    - **Publier** : `pack keygen --out <fichier>` (clé privée en 0600, clé publique affichée) et
      `pack publish --from <paquets> --out <dossier> --key-file <fichier>`.
    - **Deux options, deux natures.** `--depot` (https, ou un dossier écrit par `pack publish`)
      exige une signature ; `--from` lit un dossier local tel quel, non signé, et le dit. `--key`
      ne va qu'avec `--depot` : ce que contient le dossier ou le serveur ne décide jamais de la
      nature de la source.
    - **Pas de retour en arrière silencieux.** La date de l'index est affichée ; un index daté
      dans le futur est refusé ; `pack.lock` garde la clé et la date de l'index d'où vient le
      paquet, et `install --replace` refuse un index plus ancien de la même clé (`--allow-older`
      pour le vouloir). Un index ne porte qu'une version par paquet.
    - Limites : rien n'empêche un hébergeur de cacher une mise à jour (gel) ni, à la première
      installation, de servir un ancien index ; fixer les identifiants dans `[packs]` y pare
      côté maître. Pas de révocation de clé autrement que par une nouvelle version de
      l'exécutable. Un mandataire d'entreprise qui déchiffre le https fera échouer la lecture
      (racines publiques seulement) ; l'intégrité, elle, ne repose pas sur le https. Avec
      `tools.sh pack` (conteneur sans réseau), un dépôt https ne se lit pas encore. Dépôt
      officiel : voir Q13.

41. **L'écran des paquets** (2026-11-22, « peut-être un CLI ou un TUI pour qu'on puisse un peu
    naviguer »). `talixio-agent pack tui` : la liste des paquets à gauche (✓ installé au même
    contenu, ≠ installé avec un autre contenu), ce que le paquet choisi donnerait à droite
    (le texte de `pack show`), et `i` installer, `r` retirer, `v` vérifier, `q` quitter. Rien ne
    s'installe ni ne se retire sans un « o » à la question posée. Mêmes sources (`--from`,
    `--depot` et `--key`) et même dossier (`--dir`, `TALIXIO_PACKS`, ou `/opt/talixio/packs` en
    root) que les autres commandes `pack`, dont il n'est qu'une façade (`src/tui.rs`) : mêmes
    contrôles, et rien que le maître puisse lancer lui-même. Sans dossier d'installation connu,
    il ne fait que lire. Tout texte affiché tient en une colonne par caractère et se voit (le reste
    devient « ? ») ; l'écran dit où en est la lecture et d'où viennent les paquets (signés ou non). Il tourne
    hors de Docker sur le dossier des paquets de la machine, ou par `./tools.sh pack tui` ; en
    sortant, il rappelle de relancer le maître si quelque chose a changé. Dépendance ajoutée :
    `crossterm` (compilée dans l'exécutable, toujours unique).

42. **Dépôt public en anglais, interface en deux langues** (2026-11-22, « il faut passer en
    anglais sur le repo […] un i18n […] par défaut, l'anglais et le français dans
    l'application » ; puis : sur `main`, pas les spécifications ni ce qui a été dit, « un condensé
    ou quelque chose un peu plus pro »).
    - *Deux branches.* La branche de travail garde tout. `main`, publique, ne reçoit jamais
      `docs/SPEC.md`, `PLAN.md`, `EXIGENCES.md`, `VERIFICATION.md` ni `CLAUDE.md` : leur condensé
      est `docs/DESIGN.md` (anglais : architecture, modèle de sécurité, décisions, bilan des
      revues, API, limites), à tenir à jour avec le code. `scripts/publier-main.sh` pose sur
      `main` le même arbre moins ces fichiers. L'historique de `main` a été
      réécrit avec l'accord du propriétaire (2026-11-22) : il repart d'un commit sans passé, et
      ces documents n'y figurent plus. Les anciens commits restent atteignables par la branche
      de travail, qui les contient : elle doit rester privée ou être supprimée avant d'ouvrir
      le dépôt.
    - *Anglais.* `README.md` (le français reste dans `README.fr.md`), `CONTRIBUTING.md`,
      `SECURITY.md`, `docs/DESIGN.md`. Le code Rust garde pour l'instant ses commentaires et ses
      messages en français (journal, erreurs de l'API, ligne de commande, écran des paquets,
      notes de version, consignes données aux agents) : c'est la tranche suivante, voir Q14.
    - *Interface.* L'anglais est le texte source, écrit dans le code (`t('Cluster')`,
      `tn(n, '{n} agent', '{n} agents')`) ; le français est une table de l'anglais vers le
      français (`web/src/locales/fr/*.json`), embarquée. Langue retenue : celle choisie
      (gardée dans le navigateur), sinon la première langue du navigateur que l'on parle, sinon
      l'anglais ; un sélecteur est dans le menu et sur la page d'entrée. `npm run build` échoue
      si un texte du code n'a pas de traduction, si une traduction ne sert plus ou si ses
      variables diffèrent. Aucune dépendance ajoutée, aucune route, rien de lu depuis le réseau :
      pas de nouvelle surface. Les textes venus du serveur s'affichent tels qu'ils arrivent.

43. **Le paquet « audit »** (2026-11-28, « une flotte d'agents qui utilisent la base de code de
    Talixio AI Claude Auditor pour faire des audits de repo […] on lui donne une liste de repos
    et il lance […] tous les agents dont il a besoin »). `packs/audit`, livré dans l'exécutable,
    en anglais. Il reprend de l'auditeur ses deux scripts, sa méthode et son rapport ; l'auditeur
    est un projet Claude Code (skills et réglages), pas un programme : ses skills deviennent des
    rôles, ses règles `allow` des commandes.
    - *Commandes* : `fetch-repo <dossier> <adresse https> [branche]` (clone en lecture seule,
      sans crochet, sous-module ni LFS, adresse de poussée morte ; d'après `fetch.sh`) ;
      `repo-map <clone> <fichier.md>` (les chiffres : tailles, matériel pour assistants, graphe
      d'appels, doublons, croissance ; d'après `map.py`) ; `repo-git <clone> <question> […]`
      (neuf questions fixes en lecture : files, search, history, recent, commit, show, diff,
      blame, authors ; remplace les règles `git -C targets/* log *` de l'auditeur, que nos
      règles d'arguments ne savent pas dire sans donner les options de git) ; `new-report`
      (le gabarit du rapport, neuf sections).
    - *Rôles* : `lead` (un par dépôt : clone, ouvre le rapport, confie chaque étape, conclut),
      `goal`, `code-reviewer`, `setup-reviewer`, `planner`, `verifier` (lecture seule, cherche
      à refuser le rapport). Le rapport sur disque est la mémoire commune : aucun agent ne
      dépend du souvenir d'un autre, ce qui tient lieu de compaction (absente).
    - *Le but confirmé.* L'auditeur s'arrête après avoir trouvé le but et attend la personne.
      Ici le `lead` pose la question à son parent, que le maître relaie dans le dialogue ; sans
      réponse, le rapport dit « but non confirmé » (`brief.md`, la consigne à donner au maître).
    - *Rapport seulement.* Rien n'est changé dans le dépôt audité ni lancé depuis lui. La
      correction (branche, demande de fusion) viendra avec un rôle distinct et d'autres droits.
    - *Où vit git.* Les données git d'un clone sont gardées hors du dossier de l'agent
      (`~/.local/state/talixio-audit/`, sous le compte de l'agent) : il faut que ce dossier ne
      soit donné à aucun agent (seizième passe, F1).
    - *Premiers essais réels* (2026-11-28, v0.24.1 ; OVHcloud AI Endpoints, `gpt-oss-120b`, clé
      de l'utilisateur ; `dtolnay/itoa` trois fois, `pallets/itsdangerous` deux fois ; environ
      8 millions de tokens en tout). La chaîne tient : le maître crée le `lead`, qui clone,
      ouvre le rapport, crée ses cinq agents, et le maître rend son tableau. Un audit coûte 1 à
      2,5 millions de tokens et 6 à 9 minutes pour un dépôt de quelques centaines de lignes,
      dont plus de la moitié chez le `lead` (sa conversation grossit à chaque tour). Défauts
      vus et corrigés : refus sans explication (budget, dossier absent, règle recopiée de
      travers) qui faisaient tourner le maître en rond ; `{read}` recopié tel quel (les règles
      sont montrées avec `<read-path>`, `<arg>`) ; budget de 2 000 tokens donné à un enfant
      (chaque agent lit son budget) ; rapport écrit dans le clone (dossier `report/` séparé) ;
      mission du vérificateur réduite par le `lead` à « pas de section vide » ; numéros de ligne
      faux que personne ne relevait (commande `check-report`, dix-huitième passe).
      Le rapport unique, réécrit en entier par chaque agent, était écrasé : ce modèle y
      remplaçait les titres du gabarit par les siens.
    - *Un fichier par partie* (2026-11-28, v0.25.0, « chaque agent écrit son propre rapport
      et […] un autre agent consolide » ; « un rapport bien formaté, joliment, en HTML, hyper
      lisible »). `new-report <dossier>` crée onze fichiers (`0-header.md`, `summary.md`,
      `1-goal.md` … `9-gaps.md`), chacun avec un seul rédacteur. Rôle `audit/editor` : il lit
      toutes les parties, rend les contradictions au `lead` (qui les renvoie au rédacteur),
      écrit le résumé et les manques. `build-report <dossier> [titre]` assemble `report.md` et
      `report.html` (une page autonome, sans script ni ressource distante, tout le texte
      échappé) ; les titres viennent de la commande. Dix-neuvième passe de sécurité.
    - *Essais avec Qwen3.5 397B* (OVHcloud). Un `lead` a dépensé ses 3 millions de tokens à
      appeler 94 fois `list_agents` en attendant ses enfants : l'outil dit maintenant de finir
      son tour (le compte rendu arrive seul), et n'a plus été appelé à la passe suivante.
      Passe suivante sur `pallets/itsdangerous` : onze parties écrites chacune par son agent,
      aucune écrasée, `report.html` construit par le `lead` ; 54 citations, dont 52 se
      résolvent (deux plages dépassent d'une ligne la fin du fichier). Coût : 2,4 millions de
      tokens ; chaque agent spécialisé approche ses 400 000 (il lit large, et chaque tour
      renvoie toute sa conversation). Arrêtée avant le vérificateur. Formulaire du 2026-11-28 :
      envoi par e-mail et vers un salon, destinataires fixés par l'exploitant, tout fichier
      lisible par l'agent ; branche de travail : plus tard.
    - *Le budget qui part en lecture* (2026-11-30, v0.31.1, paquet version 5 ; essai réel sur
      la VM, maître en image « claude » construisant l'image d'audit, deux audits en parallèle
      dans leurs conteneurs). Sur `dtolnay/itoa`, l'agent `goal` a épuisé deux fois ses 400 000
      tokens sans rien écrire : le budget compte chaque tour, lectures déjà faites comprises
      (elles sont renvoyées au modèle à chaque tour), et le rôle lisait tout avant d'écrire à
      la fin. Demandé (« fais les améliorations ») : `repo-git` coupe à 20 000 octets (60 000) et
      `history` rend les 200 commits les plus anciens en disant combien il en reste ; chaque rôle
      rédacteur écrit chaque partie dès qu'il l'a et lit par questions étroites ; `goal` lit le
      README, le manifeste, l'index de la documentation, l'historique une fois et cinq anciennes
      versions au plus ; le `lead` relance un agent arrêté faute de budget pour ce qui manque
      seulement, jamais une troisième fois de la même façon. Aucune nouvelle surface : mêmes
      commandes, mêmes droits, réponses plus courtes.
    - *Limites.* Les dépôts privés passent par un secret (décision 44), non essayé avec un vrai
      jeton. Il faut `git`, `bash` et `python3` là où tournent les agents (image `audit`).
      Le maître ne passe pas par un mandataire d'entreprise qui déchiffre (autorités de
      confiance embarquées seulement) : vu sur le banc d'essai, contourné par un relais local. `fetch-repo` clone depuis n'importe quel
      hôte https que l'agent nomme. Le contenu lu est plafonné (256 ko par fichier, 60 ko par
      réponse de commande). La licence de l'auditeur n'est pas déclarée dans son dépôt : même
      propriétaire, à régulariser.

44. **Les secrets des commandes** (2026-11-28, « voir comment passer des secrets aux agents
    enfants de manière sécurisée […] les gérer depuis le maître : ajouter, éditer, activer,
    désactiver, et décider vers quels agents enfants ils partent »). **Conception confirmée par
    le formulaire (Q15), écrite le 2026-11-28 (`src/secrets.rs`, v0.24.0), revue (dix-septième
    passe).** Écarts avec la proposition : le
    droit n'est pas une liste `secrets` à part mais un champ de la règle de la commande
    (`ExecRule.secrets`), que seul un rôle installé apporte à un agent (jamais la demande d'un
    modèle) ; un secret est lié à une commande, une variable et des rôles (un autre usage est un
    autre secret) ; un nom de rôle « paquet/rôle » ne peut être qu'un rôle installé que le
    créateur détient ; les variables d'un paquet commencent par son nom (`AUDIT_…`) ; l'hôte
    lié au jeton est un réglage d'accompagnement (`env`) que le script exige.
    - *Principe.* Un secret ne va jamais à un agent : il va à **une commande**, le temps d'un
      lancement. Le modèle ne le voit ni dans ses consignes, ni dans ses outils, ni dans une
      sortie. C'est la même règle que pour les clés des modèles, qui restent chez le maître.
    - *Chez le maître.* Un coffre `<state_dir>/secrets/` (un fichier par secret, lisible du
      seul compte du maître, comme `keys/`), interdit aux agents comme le reste de l'état. Une
      page « Secrets » et des routes `/api/secrets` : ajouter, remplacer la valeur, activer,
      désactiver, supprimer. La valeur ne s'écrit qu'une fois : aucune route ne la rend.
    - *Qui le reçoit.* Trois conditions, toutes vérifiées par le maître à chaque lancement :
      (1) la commande le demande par son nom : `secrets = ["AUDIT_READ_TOKEN"]` sur la
      commande dans `pack.toml`, donc une commande de paquet, vérifiée par empreinte, jamais
      une règle à arguments libres ; (2) l'exploitant a lié le secret à cette commande et à des
      rôles (« `depot-gitlab` → variable `AUDIT_READ_TOKEN` de `audit/fetch-repo`, pour le rôle
      `audit/lead` »), depuis la page ; (3) l'agent le détient dans ses droits (`secrets`,
      atténué comme le reste : un enfant n'en a jamais plus que son parent, et rien par défaut).
    - *Le trajet.* À chaque lancement d'une commande qui en demande, l'enfant fabrique une
      paire de clés jetable et demande le secret par le lien, comme il demande un modèle. Le
      maître vérifie les trois conditions, scelle la valeur pour cette clé et la renvoie : les
      agents intermédiaires relaient sans pouvoir lire. L'enfant pose la valeur dans
      l'environnement de cette seule commande, l'oublie, et retire toute occurrence de la
      valeur des sorties avant que le modèle ne les lise. Rien sur disque, rien dans la ligne
      de commande, rien dans le journal sauf le fait (« secret depot-gitlab remis à fetch-repo
      de l'agent X »).
    - *Désactiver* vaut au lancement suivant, partout. Aucun agent ne garde de copie.
    - *Ce que cela ne garantit pas, et qu'il faudra dire.* La commande qui reçoit le secret
      peut en faire ce qu'elle veut : d'où les seules commandes de paquet, relues et à root.
      Un secret remis sur une machine distante (ssh) y existe en mémoire, sous un compte que
      le maître ne tient pas. Le retrait des sorties ne voit que la valeur exacte, pas une
      valeur transformée. Et un jeton doit être lié à son hôte : `fetch-repo` clone où l'agent
      le dit, donc le lien de l'exploitant devra porter l'hôte permis (`gitlab.com`) et le
      script le vérifier avant d'employer le jeton.
    - *Écartés.* Le secret dans la configuration ou les consignes de l'enfant (lisible par le
      modèle et sur disque) ; une variable d'environnement de l'agent (héritée par toutes ses
      commandes) ; le maître qui clone lui-même pour ses enfants (ne vaut que pour git).

45. **Envoyer un travail au dehors : le paquet « notify »** (2026-11-28, « un autre agent ou
    quelque chose qui puisse envoyer un mail ou envoyer quelque part le rapport […] un agent
    d'envoi sur un channel, soit mail, soit autre chose » ; formulaire du 2026-11-28 : les deux
    canaux, destinataires fixés par l'exploitant, tout fichier lisible par l'agent).
    - *Deux commandes, un rôle.* `send-mail <fichier> [sujet]` : le fichier part en pièce
      jointe (10 Mio au plus), par SMTP chiffré seulement (465, ou STARTTLS). `send-webhook
      <fichier texte> [titre]` : le début du texte est publié dans un salon (webhook entrant
      Slack, Discord ou Teams, ou une adresse https qui prend du JSON) ; un webhook ne prend
      pas de fichier. Rôle `notify/sender`.
    - *Qui choisit quoi.* L'agent choisit le fichier, parmi ceux qu'il peut lire, et un sujet.
      L'exploitant choisit tout le reste, une fois, avec le secret (décision 44) : mot de passe
      et, à côté, serveur, compte, expéditeur, destinataires ; adresse du webhook et son genre.
      Rien dans une demande, un fichier ou un rapport ne change la destination ; les commandes
      ne suivent aucune redirection et n'emploient aucun mandataire.
    - *Risque accepté.* Un agent qui tient ces commandes peut envoyer aux destinataires tout
      fichier qu'il lit : ne donner le rôle qu'à des agents qui ne lisent rien que ces
      destinataires ne puissent voir. Dit dans `guide.md`.
    - *Limites.* Essayé contre de faux serveurs locaux, pas encore avec un vrai compte de
      messagerie ni un vrai salon. La page HTML part en pièce jointe, jamais dans le corps.
46. **Le maître construit le conteneur de ses agents : le paquet « docker »** (2026-11-28, « on
    allait rajouter un outil, genre une commande qui crée des dockers à partir d'un docker file
    […] le maître pourrait juste lancer cette commande […] un agent qui, en premier lieu,
    installe un Docker […] et ensuite le maître pourrait lancer l'audit dans ce Docker qu'il a
    créé. Et tout ça grâce à des commandes et des rôles qu'on définit de manière standard »).
    - *Une commande, un rôle.* `build-image <paquet>` construit l'image `talixio-pack-<paquet>`
      à partir du `Dockerfile` que le paquet installé apporte (les outils : git, python…), et y
      ajoute l'exécutable de l'agent, les paquets installés au même chemin que chez le maître,
      et un compte sans droit. Rôle `docker/builder`. Les paquets `audit` et `notify` apportent
      leur Dockerfile.
    - *Qui choisit quoi.* L'agent ne donne qu'un nom de paquet. Ce qui entre dans l'image est le
      Dockerfile installé par l'exploitant : aucun modèle ne l'écrit ni ne le change. La règle
      « le maître n'installe jamais ses outils » change donc ainsi : il construit, par une
      commande qu'il ne peut pas changer, à partir d'un texte qu'il ne peut pas changer.
    - *Lancer dedans.* Une cible `docker` de la configuration nomme l'image ; `packs = [...]`
      lui donne pour plafond toutes les commandes des paquets nommés, telles qu'installées. Le
      chef d'un audit est créé sur cette cible, et ses agents naissent dans le même conteneur :
      un conteneur jetable par audit. Un montage `per_agent` ne montre à chaque conteneur
      que les dossiers accordés à son agent. Si l'image manque, ou tient un agent d'une autre
      version, la création le dit et dit quoi faire.
    - *Durée.* Un paquet peut déclarer `timeout` (secondes, 1800 au plus) pour une commande plus
      longue que deux minutes ; jamais la configuration, jamais un agent.
    - *Risques.* Ce mode demande le socket Docker chez le maître (décision 36) : qui prend le
      maître commande la machine. Une construction télécharge une image de base et exécute le
      Dockerfile avec le réseau : n'installer que des paquets dont on a lu le Dockerfile.
    - *Limites.* Essayé pour de vrai (maître nu, image construite par le rôle, chef et agents
      dans le conteneur, dépôt cloné, parties du rapport écrites), mais avec une image de base
      locale : le téléchargement de `debian:stable-slim` et l'installation par apt n'ont pas pu
      être essayés dans la session (registre limité). L'image est à reconstruire après une mise
      à jour du maître ou d'un paquet.

47. **Des conteneurs qu'un agent se fabrique : le paquet « task »** (2026-11-28, « il faudrait
    que le maître puisse déléguer à quelqu'un la création des dockers, parce qu'il faut qu'il se
    connecte au SSH quelque part […] il va falloir à chaque fois faire un tool build quelque
    chose ou pack install quelque chose, et c'est pas top » ; formulaire
    `2026-11-28-conteneurs-libres` : contenu libre, « c'est l'outil qui dicte ce qui peut être
    exécuté », les deux lieux, « si SSH, on n'autorise pas les privilèges au docker du maître »,
    réseau fermé par défaut, « c'est la commande qui le dicte »).
    - *Deux commandes.* `build-task <nom> <dossier>` construit l'image `talixio-task-<nom>` à
      partir d'un dossier que l'agent a écrit lui-même (Dockerfile libre et ses fichiers).
      `run-task <nom> <dossier> [mots]` lance cette image sur une copie du dossier et rapporte
      ce qu'elle y a laissé. Rôles `task/worker` et `task/worker-net`. Rien à installer par
      tâche.
    - *Ce qui tient.* Un agent ne lance toujours que des commandes de paquets : ce qui s'exécute
      est ce que dit l'image, dans le conteneur. Conteneur jetable, racine en lecture seule,
      aucune capacité Linux, compte 65532, mémoire, processus et durée bornés, aucun dossier
      d'aucune machine monté (copie à l'aller, copie au retour : fichiers ordinaires seulement,
      200 Mio au plus), aucun secret dedans.
    - *Où.* Sur une machine à part, par ssh : la clé, l'adresse et la clé publique attendue de
      la machine sont un secret de l'exploitant pour ces deux commandes (`TASK_SSH_KEY`,
      `TASK_SSH_HOST`, `TASK_SSH_HOSTKEY`) ; le maître n'a alors besoin ni du socket Docker de
      sa machine ni d'aucun privilège. Ou, si l'exploitant l'écrit (`TASK_SSH_KEY` valant
      `this-machine`), sur le Docker confié au maître (`TALIXIO_DOCKER=1`), pour des essais.
      Sans aucun réglage, les commandes refusent : une clé qui n'arrive pas ne déplace jamais
      une construction chez le maître.
    - *Réseau.* Fermé à l'exécution. Ouvert seulement si l'exploitant pose `TASK_NETWORK=open`
      à côté du secret d'un rôle, et jamais sur le Docker du maître. Les images de ces rôles
      ont un nom à part (`talixio-nettask-<nom>`) : un agent sans réseau ne peut pas remplacer
      une image lancée avec le réseau. Une construction, elle, a toujours le réseau.
    - *Risque accepté.* Une construction exécute, en root dans un conteneur de construction et
      avec le réseau, ce qu'un modèle a écrit. D'où la machine à part recommandée, qui ne tient
      rien d'autre.
    - *Limites.* Un conteneur à la fois, aucun service laissé en marche. Compose, swarm et
      kubernetes : demandés « à terme », pas faits. Essayé pour de vrai : un agent `task/worker`
      a écrit son Dockerfile, construit et lancé sa tâche, résultat juste du premier coup ;
      mode ssh essayé à la main contre un serveur ssh local (clé d'hôte fausse et clé cliente
      fausse refusées).

48. **Des fichiers avec un rôle, et un rôle qui emploie les commandes d'un autre paquet**
    (2026-11-28, « il faudrait qu'on puisse associer des fichiers aux commandes et aux rôles
    […] des fichiers de configuration, qu'on envoie tout ça aux agents, qu'ils construisent les
    dockers, potentiellement qu'ils mettent des fichiers dans les dockers »).
    - *Avec une commande* : c'était déjà le cas, un paquet porte des fichiers à côté de ses
      commandes, qui les lisent depuis leur dossier (le `Dockerfile` de `build-image`, les
      gabarits du rapport d'audit).
    - *Avec un rôle* : `files = ["Dockerfile", "app.conf"]` dans un `[[role]]` nomme des fichiers
      du paquet. L'agent créé avec ce rôle en reçoit la liste et l'outil `role_file` : lire un
      fichier, ou le copier tel quel (`to`) dans un dossier qu'il peut écrire. Le fichier est
      revérifié par son empreinte à chaque usage. Le dossier des paquets reste interdit aux
      outils de fichiers : un agent n'atteint que les fichiers de son propre rôle. Rien de
      confidentiel n'y a sa place : qui peut créer un agent de ce rôle peut les lire par lui.
    - *Commandes d'un autre paquet* : `commands = ["task/build-task", "task/run-task"]`. Un petit
      paquet « métier » (un rôle, un Dockerfile, des réglages, aucun script) s'appuie ainsi sur
      les commandes du paquet `task`. Le maître ne démarre pas si la commande nommée n'est pas
      installée. Le secret d'une commande peut être lié à un tel rôle.
    - *Essayé pour de vrai* : un rôle `count/counter` d'un paquet d'essai a copié son Dockerfile
      et son script, construit et lancé sa tâche, résultat juste.

49. **Des paquets écrits par des agents : le paquet « workshop »** (2026-11-28, « un rôle de
    paquet et peut-être aussi un rôle de sécurité de paquet qui sécurise et qui vérifie que tout
    est OK […] un rôle catalogue. Du coup, le maître peut soumettre des paquets qui viennent
    d'agents au catalogue […] le rôle catalogue stocke les paquets qu'on lui soumet, demande aux
    différents agents de vérifier […] soit j'aurai une commande pour les récupérer et les ajouter
    en dehors du maître »).
    - *Trois rôles.* `workshop/author` écrit un paquet dans son dossier ; il reçoit le format et
      les règles comme fichier de son rôle. `workshop/security` lit un paquet et cherche à le
      refuser ; il ne fait que lire. `workshop/catalogue` tient une étagère : il y range une
      copie de chaque paquet soumis, la fait relire, consigne « accepté » ou « refusé » avec la
      revue.
    - *Quatre commandes.* `check-pack` lit un dossier comme le ferait l'installation (même
      code : `pack show`) et liste les endroits à lire ; il ne juge pas. `submit-pack` range une
      copie sous son identifiant (empreinte du contenu). `rule-pack` consigne la décision, après
      avoir revérifié que la copie est celle soumise, et pose un paquet accepté sous
      `<étagère>/accepted/<nom>`. `list-shelf` montre l'étagère et signale une copie changée.
    - *Ce qui ne change pas.* Rien n'installe : le maître ne peut toujours pas s'ajouter une
      commande. L'exploitant, hors du maître, lit (`pack show --from <étagère>/accepted`),
      compare l'identifiant à celui de la revue, installe (`pack install --from`). C'est cette
      lecture qui fait foi : les relecteurs sont des modèles, et l'étagère est un dossier que
      l'agent catalogue peut écrire.
    - *Essayé pour de vrai* : un auteur a écrit un paquet `wordcount` correct, le catalogue l'a
      rangé, un relecteur l'a lu, décision « accepté » avec la revue. Coût : 1,3 million de
      tokens, dont l'essentiel perdu par le catalogue à attendre l'auteur (lancés ensemble) ;
      consignes corrigées depuis (pas d'attente, pas de scrutation).
    - *Interface* : à revoir (« on va vite s'y perdre […] cataloguer, hiérarchiser »), formulaire
      `2026-11-28-interface` envoyé, voir Q15.
50. **Les fichiers remontent par le lien, à la demande du parent** (2026-11-29, « on doit pouvoir
    faire remonter des choses de l'agent vers le maître, en tout cas vers ses parents […] le
    faire de manière plus consistante et sécurisée »). Avant : un enfant ne remontait que du
    texte (compte rendu) ; un paquet écrit sur une autre machine ne pouvait pas atteindre
    l'agent catalogue, gardé sur la machine du maître (choix du propriétaire, même jour).
    - *Le parent prend, l'enfant ne pousse pas.* Outil `fetch_from_agent {agent, path, to}`,
      donné à qui peut créer des enfants et écrire quelque part. Le parent choisit le moment et
      l'endroit : un enfant ne peut pas remplir le disque de son parent, ni y déposer quoi que
      ce soit sans qu'on le lui demande.
    - *Pas de droit nouveau.* Le process de l'enfant répond (son modèle n'est pas consulté),
      avec les droits de lecture de l'agent et rien d'autre : jamais ses dossiers réservés,
      jamais un lien symbolique, jamais autre chose qu'un fichier ordinaire. Un parent pouvait
      déjà faire lire un fichier à son enfant et s'en faire dire le texte : la prise ajoute les
      octets et le volume, tous deux bornés (512 fichiers, 16 Mio par fichier, 64 Mio en tout).
    - *Le parent ne croit rien.* Noms, nombre et tailles annoncés sont revérifiés ; chaque
      fichier est écrit par le même chemin que `write_file` (droits d'écriture du parent,
      jamais à travers un lien), comme fichier neuf (rien d'existant n'est remplacé), jamais
      exécutable ; un transfert qui échoue ne laisse rien.
    - *De proche en proche.* Seul un enfant direct est joignable ; pour monter de deux niveaux,
      chaque parent prend à son tour. Le journal de l'enfant dit ce que son parent a pris.
    - *Messages du lien* : `file_list`, `file_read` (parent → enfant), `file_listing`,
      `file_data` (enfant → parent), sans `seq` : une coupure fait échouer le transfert, que
      l'agent peut refaire.

51. **L'interface en listes indépendantes** (2026-11-29, D142, D143, Q15). Demandée après
    l'installation réelle (« j'ai pas la nouvelle interface avec les nouveaux menus […] ni la
    grappe d'agents ») et faite selon la maquette validée (« visuellement c'est pas mal »,
    « OK c'est bon »).
    - *Menu en trois groupes*, aux titres plus visibles : Suivre (Machines, Agents, Dialogue,
      Journal, Tâches), Catalogue (Rôles, Commandes, Paquets, Propositions), Réglages
      (Fournisseurs, Modèles, Secrets, Nouveautés). La page d'accueil est « Machines » ;
      l'ancienne adresse `#grappe` mène à « Agents ».
    - *Une liste par chose, chacune mène aux autres* : rôle → ses commandes, son paquet, les
      agents et machines où il tourne ; commande → les rôles qui l'emploient, les agents qui la
      détiennent, ses règles ; machine → ses agents, rôles, commandes ; paquet → ses rôles,
      commandes, fichiers. Recherche et filtres ; l'adresse garde le choix (`#roles?role=…`).
      Tout est calculé dans le navigateur (`web/src/lib/derive.ts`) depuis l'arbre et
      `GET /api/catalogue`.
    - *Une seule route nouvelle, en lecture* : `GET /api/catalogue` rend les paquets installés
      (`PackInfo`), les destinations (nom, genre, hôte, image, paquets, programmes ; ni clé ni
      compte) et l'étagère. Rien ne s'installe ni ne se modifie depuis l'interface.
    - *L'étagère* (`shelf_dir`, chemin absolu, facultatif ; `src/shelf.rs`) est écrite par des
      agents : le maître n'en croit rien. Jamais à travers un lien ni un fichier à plusieurs
      noms, jamais dans un dossier réservé, formes strictes (celles qu'écrivent `submit-pack`
      et `rule-pack`), coût d'une lecture borné (4000 noms regardés par dossier, 200 entrées,
      256 Kio de revues), lecture gardée dix secondes, revue en ASCII imprimable. La page dit
      qu'une revue est un avis d'agent et que rien de l'étagère n'est en service.
    - *Mots* : « cible » devient « destination » dans l'interface, « étagère » se présente
      sous « Propositions » (mots proposés, sans réponse contraire ; « paquet » gardé).
    - Reste : essai avec des agents sur plusieurs machines réelles ; vues en graphe (D143).

52. **L'assistant pilote Fleet par l'API** (2026-12-17, PRD Talia/Fleet, jalon Sa : tâches S-1,
    S-2, S-3, S-4, S-6). Fred a décidé que Talixio AI Assistant est le poste de commande, que les
    quotas sont tenus par l'assistant, et que l'argent, la publication et les machines passent
    par un accord. La revue technique du PRD relevait : un seul jeton qui donne tout
    (`src/api.rs:258`), aucune validation humaine (D9), `claude` peut ouvrir 16 tours.
    - *Jetons à portée réduite* (`src/access.rs`, `talixio-agent token add|list|remove`) :
      `read` (voir), `message` (+ écrire au maître, donner ou arrêter une mission, arrêter un
      agent), `approve` (+ répondre aux accords), `admin` (tout, comme le jeton du maître).
      Seule l'empreinte SHA-256 est gardée (`<state_dir>/api-tokens.json`, fermé aux autres
      comptes, relu quand il change) ; le jeton n'est montré qu'à sa création. 401 sans jeton
      connu, 403 avec un jeton trop étroit. L'assistant ne reçoit jamais `admin` : ni clés, ni
      modèles, ni tâches, ni secrets. Un message venu d'un jeton à portée est nommé au journal.
    - *Missions de l'API* (`src/missions.rs`) : `POST /api/missions` `{objective, criterion}`
      rend un identifiant `m-…` ; le maître la reçoit comme un message à part
      (`source="utilisateur" mission="m-…"`) et la conclut avec l'outil `finish_api_mission`
      (résultat et preuve). État `running`, `achieved`, `impossible`, `stopped`. Dépense : tokens
      de toute la grappe entre le début et la fin (borne haute quand plusieurs missions se
      chevauchent). Fil : les vingt dernières lignes du maître pendant la mission. 20 en cours au
      plus, 500 gardées. Un client arrête une mission (`/stop`) : le maître est prévenu.
    - *Dépense* : le maître compte chaque appel qu'il envoie à un fournisseur, par jour (UTC) et
      par alias : appels, échecs, tokens d'entrée, de sortie, de cache, avec le fournisseur et le
      modèle (`GET /api/spend?days=N`, 400 jours gardés). Pas de prix : l'assistant tient les
      prix et le registre (R147, R244). Les tours `claude` sont comptés à part (`claude`).
    - *Plafond des tours `claude`* : `claude_max_parallel` (1 à 16, 4 par défaut : la capacité
      du forfait n'est pas mesurée) et `claude_max_per_day` (aucun par défaut). Le maître garde
      la moitié de ses places au plus (deux au plus), une branche en prend quatre au plus.
    - *Accords humains (D9)* (`src/approvals.rs`) : `approval = true` sur une règle `exec`
      (écrite par l'exploitant) ou sur une commande de paquet. Chaque lancement attend :
      l'agent demande à son parent (`approval_request` sur le lien), chaque parent vérifie que
      l'enfant détient bien cette commande sous accord, ajoute son nom au chemin et transmet ;
      le maître garde la demande (`GET /api/approvals`, journal `approval`) ; un jeton `approve`
      ou celui du maître répond (`POST /api/approvals/{id}` `{decision, note}`), une seule fois.
      Refus, une heure sans réponse, lien coupé ou maître relancé : la commande ne part pas.
      Le programme est revérifié après l'accord. 50 demandes en attente au plus.
    - Reste : connecteur côté assistant (S-11) ; page « Accords » et notifications ;
      revue de sécurité indépendante de ces surfaces (une relecture par l'auteur est au §7) ;
      lancement de sessions Claude Code (jalon Sc, S-8 à S-10).

53. **Le paquet `inventory`** (2026-12-17, demandé : Fleet doit s'appuyer sur talixio-cloud-inventory,
    « les deux ! »). Talixio Inventory (dépôt privé de Fred, PHP) recense les offres cloud et
    serveurs dédiés européens avec prix, taille, région et stock, et sert une API REST à clés.
    - Paquet livré, en lecture seule : `cloud-offers` (jusqu'à six filtres `clé=valeur`, clés
      d'une liste fermée, valeurs vérifiées une à une), `cloud-providers` (fournisseurs suivis et
      fraîcheur), rôle `inventory/scout` qui propose deux ou trois hébergements et ce que chacun
      sacrifie. Clé et adresse : secret de l'exploitant (`INVENTORY_API_KEY`, réglage
      `INVENTORY_URL`, https ou http local seulement) ; aucune redirection suivie.
    - Usage prévu : le placement des machines de travail (PRD S-14, R290–R294) et tout choix
      d'hébergement d'un projet ou d'un client.
    - Limite : l'inventaire ne recense pas les fournisseurs de modèles. La règle « modèles
      européens ou non » (par client ou projet) s'appuie sur le catalogue de Fleet (colonne
      Europe, décision 8) ; l'étendre à l'inventaire voudrait une table des fournisseurs d'IA
      dans l'inventaire, non faite.
    - Essayé contre un vrai inventaire lancé en local sur son instantané (1009 offres) : filtres,
      refus d'un filtre inconnu ou d'une valeur suspecte, clé refusée, adresse non https.

54. **Le paquet `code` : Fleet lance des sessions Claude Code** (2026-12-17, PRD jalon Sc, S-8 et
    S-9 ; décision de Fred du 16/12 : « Fleet lancera des sessions Claude Code (conteneurs,
    branches, en parallèle) ; fusion et déploiement restent à Fred »). Remplace, pour le code,
    le connecteur `claude` sans outils (`src/model/cli.rs`), qui reste celui des agents.
    - `code-image` (image `talixio-code:<version du paquet>`, Claude Code à version fixée :
      R243), `code-start <projet> <sujet> <consigne>` (rend un identifiant `cs-…` tout de suite),
      `code-status`, `code-result` ; rôle `code/lead`. Projets : liste de l'exploitant
      (`CODE_PROJECTS`), jamais une adresse donnée par un agent.
    - Dans le conteneur : le script (root, peu de capacités) lit le fichier de session copié
      avant le démarrage (ni ligne de commande ni environnement visible par `docker inspect`),
      clone, crée `fleet/<sujet>-<date>`, lance Claude Code sous un compte sans droit, sans
      capacité, avec des réglages imposés (`/etc/claude-code/managed-settings.json`). Le jeton
      git reste dans un fichier que seul root lit : Claude Code ne le voit pas et ne peut pas
      pousser. À la fin, le script valide le reste et pousse `HEAD:refs/heads/fleet/…`, jamais en
      force, jamais une autre référence (R234).
    - Plafonds : `CODE_MAX_PARALLEL` sessions à la fois sur ce Docker (2 par défaut, 16 au plus),
      `CODE_MAX_MINUTES` par session (120, 480 au plus), 4 Gio et 2 processeurs chacune.
    - Limites dites : le jeton de Claude Code est dans le conteneur (il en a besoin) ; le réseau
      de la session est ouvert ; la vraie barrière est la branche principale protégée côté
      serveur git et un jeton qui ne pousse que des branches (revue 2, n° 9). Docker à part (i3
      ou VM), jamais celui du maître.
    - Essayé : script de session lancé en root avec un faux `claude` et un dépôt local
      (`tests/code_pack.rs`, ignoré hors root) ; `code-start` avec un faux `docker` (refus d'un
      projet hors liste, d'un sujet mal formé, plafond atteint ; aucun jeton sur une ligne de
      commande). Pas encore avec un vrai Docker ni l'abonnement (S-10, S-14 sur les machines de
      Fred).
    - Sessions au tableau des agents de l'assistant (2026-12-17, v0.35.0, souhait de Fred : burndown
      pour toutes les sessions, remplacer à terme ses conteneurs compagnons) : avec
      `CODE_BOARD_URL` et `CODE_BOARD_TOKEN`, le script de session (root) envoie au tableau, comme
      un crochet de Claude Code, le début (consigne), la fin du travail (résultat, commits,
      branche) et la fin ; jeton dans un fichier de root, jamais vu de Claude Code (test). Une
      commande reçoit au plus 12 secrets et réglages (8 avant). Depuis v0.37.1 (paquet v4), aussi
      le coût de la session (estimation de Claude Code, durée) vers `/api/agents/usage` : le
      tableau partage la semaine du forfait entre toutes les sessions (assistant 1.150.0). Revue
      de sécurité : même destination, même jeton, envoyé par root ; le modèle n'écrit que
      `claude.json`, dont seuls deux nombres sont repris.
    - Poursuivre une session (2026-12-18, pour remplacer les conteneurs compagnons de Fred, où l'on
      reprend une session) : `code-start <projet> fleet/<sujet>-<date> <consigne>` clone cette
      branche, la session continue et la repousse en avance rapide, jamais en force ; une seule
      session par branche à la fois (test). Mise en route pas à pas :
      `docs/GETTING-STARTED.md`.
    - Sorties sur liste (2026-12-18, v0.36.1, paquet version 3, limite K5 de la revue) :
      `CODE_EGRESS_HOSTS` (hôtes, `hôte:port` ou `.domaine` ; `api.anthropic.com` toujours ajouté).
      Le conteneur reçoit `NET_ADMIN`, pour son seul espace réseau ; le script (root) pose
      `iptables`/`ip6tables` : le compte de Claude Code ne joint que la boucle locale, et pas le
      port 53 (pas de fuite par le serveur de noms de Docker) ; un mandataire (`egress.js`, root,
      `127.0.0.1:3128`) n'ouvre de tunnel `CONNECT` que vers la liste, jamais vers un nom qui
      résout en adresse privée, locale ou de lien (sous-domaine d'un joker). Si le mandataire ou le
      pare-feu manque, la session ne part pas. Les refus sont dans le résultat. Sans la liste, le
      réseau reste ouvert (défaut : beaucoup de projets installent des dépendances). Testé dans un
      espace réseau à part (`unshare -n`) : tunnel vers l'hôte listé, refus ailleurs, refus d'un
      nom qui résout en local, serveur de noms injoignable, pare-feu intact après un essai du
      modèle de le vider ; `code-start` essayé à la main avec un faux `docker` (`NET_ADMIN`
      seulement avec la liste, liste mal formée refusée). Pas encore dans un vrai Docker (S-10).

55. **Le maître audite ses agents ; ce qu'un agent apprend d'un autre passe par le parent**
    (2026-12-18, v0.36.0, PRD jalon J7 : S-7 = R222 « le maître peut auditer ses agents (lire leurs
    journaux) », S-12 = R256 « un enfant demande à son parent des informations sur un autre
    enfant ; le parent décide ; chaque transmission est journalisée »).
    - Outil `audit_agent` (maître seul, lecture) : les dernières lignes du journal d'un agent de
      l'arbre, à toute profondeur, par son nom ou son identifiant, ou de toute sa branche
      (`with_descendants`) ; 40 lignes par défaut, 200 au plus. Le maître détient déjà tout le
      journal (chaque événement remonte) : rien n'est demandé à l'agent, aucun nouveau message du
      lien. Jamais le maître lui-même, jamais un agent hors de l'arbre. Lignes nettoyées
      (caractères cachés, longueur) et présentées comme matériau, pas comme consignes ; l'audit
      laisse lui-même une ligne au journal.
    - `ask_parent` prend un champ `about` (l'agent dont on veut des nouvelles) : un agent ne
      joint jamais un autre directement, il demande à son parent, qui décide. `send_to_agent`
      prend le même champ : quand le parent transmet ce qu'il sait d'un autre agent, la
      transmission est inscrite au journal (« passed to … about … »).
    - Revue de sécurité (nouvelles surfaces : deux outils de lecture, deux champs, une route en
      lecture) : aucune portée nouvelle hors du maître ; `audit_tree` ne montre à un parent que
      son propre sous-arbre, déjà visible par `list_agents` ; `/api/audit` ne dit rien que
      `/api/tree` et `/api/events` ne disent déjà à la même portée `read` ; le journal lu est celui que la personne voit déjà par
      `GET /api/events` ; le texte des agents reste encadré comme matériau (injection de
      consignes) ; les noms donnés par le modèle sont nettoyés avant d'entrer au journal.
    - Essayé : test unitaire `the_master_audits_one_agent_of_its_tree` (un agent, un petit-enfant,
      une branche, dernières lignes, refus du maître et d'un inconnu, caractère bidirectionnel
      retiré).
    - Audit en cascade (J7-1, R217–R221) : outil `audit_tree` pour tout parent, sur son
      sous-arbre, sans modèle (`src/audit.rs`) : synthèse courte et chiffrée (agents, états, jetons,
      appels ; chez le maître aussi missions accomplies ou impossibles, questions et erreurs du
      journal), puis seulement les agents à regarder (déclare plus que son parent ne peut
      accorder, déconnecté, erreurs répétées, mission impossible, plus de la moitié des jetons).
      Un étage ne s'audite pas lui-même (R219) ; ce qui remonte est la synthèse, pas les échanges
      (R220). Le maître lui-même est audité de l'extérieur : `GET /api/audit` (portée `read`), que
      l'assistant lira. Un parent intermédiaire n'a pas le journal (R218) : ses indicateurs
      viennent de l'arbre que ses enfants lui envoient et que lui seul compte (jetons, appels).
    - Revue mensuelle (J7-3) : `GET /api/missions/review` (portée `read`) tire au hasard cinq
      missions closes des 30 derniers jours (`n` et `days` réglables), chacune avec son résultat,
      sa preuve et le fil du maître : la personne vérifie que ce qui a été affirmé tient. Tirage
      nouveau à chaque appel (testé sur un maître réel).
    - Carnet d'amélioration et A/B (J7-2 ; décision de Fred du 16/12 : auto-amélioration libre pour
      les enfants, propositions validées pour le maître) : outil `propose_improvement` pour tout
      agent (cible `self`, `role:…`, `tool:…`, `pack:…`, `master` ou `team`, proposition, constat) ;
      la proposition remonte comme une ligne du journal, donc sous le nom que son parent lui
      connaît, et le maître la range dans sa base (table `improvements`, 500 dernières).
      `GET /api/improvements` (portée `read`) les lit ; `POST /api/improvements/{id}`
      (`accepted`/`refused`, portée `approve`) inscrit la décision d'une personne, une seule fois ;
      appliquer un changement accepté reste un geste de la personne (rôle, paquet, configuration).
      `spawn_agent` prend une étiquette `variant` (16 caractères au plus), posée par le parent et
      jamais crue de l'enfant ; `audit_tree` résume chaque variante côte à côte (agents, jetons,
      missions accomplies ou impossibles, erreurs).
    - Revue de sécurité de J7-2 : l'outil n'écrit qu'une ligne bornée (2 000 caractères, cible
      vérifiée) ; seul le maître range, depuis une ligne `report` qui commence par le marqueur (une
      question ou un compte rendu, qui commencent autrement, ne peuvent pas en fabriquer : test) ;
      une branche bavarde ne remplit que 500 lignes ; la décision demande la portée `approve`.
    - Laissé : l'auditeur « autre modèle » à chaque étage (R219) reste une consigne de rôle (le
      parent choisit le modèle de l'enfant auditeur et lui passe la synthèse) ; la lecture par
      l'assistant de `/api/audit`, de la revue mensuelle et du carnet ; l'application automatique
      d'une amélioration acceptée (non voulue : la personne décide).
    - Essayé aussi : `a_parent_sums_up_its_subtree_without_a_model` (unitaire) et `/api/audit` dans
      `tests/missions.rs` (maître réel, jeton `read`, refus sans jeton).

56. **Plusieurs fournisseurs : routes, quotas, priorités, règle européenne** (2026-12-18,
    v0.37.0, PRD Talia/Fleet : Fleet gère plusieurs fournisseurs LLM, routage, quotas,
    priorités ; règle modèles EU/non-EU par client ou projet, décisions de Fred du 16/12).
    - Un modèle prend des plafonds par jour (`max_calls_per_day`, `max_tokens_per_day`, jour UTC,
      comptés sur la dépense du maître) et une région (`europe` ; par défaut, le fournisseur du
      catalogue qui sert son adresse ; cette machine et le réseau local valent Europe ;
      l'abonnement `claude` non). Un modèle à son plafond refuse l'appel direct jusqu'au
      lendemain.
    - Une route (`[routes.<nom>]`, `models` par ordre de préférence, `europe_only`) s'accorde et
      s'appelle comme un modèle. Le maître prend le premier modèle permis : il saute ceux à leur
      plafond, ceux hors d'Europe quand la route le dit, et passe au suivant quand l'un échoue
      (celui-ci est mis de côté une minute). La dépense est comptée au modèle qui a répondu ; le
      passage de main est au journal. Un appel routé n'envoie que la conversation, jamais la
      copie qu'un fournisseur garde d'une réponse (elle peut venir d'une autre API).
    - La règle européenne par client ou projet : l'exploitant donne aux agents d'un client
      confidentiel une route `europe_only` (et pas les modèles hors d'Europe) ; l'atténuation des
      droits fait le reste (un enfant n'a jamais plus de modèles que son parent).
    - `GET /api/models` montre les routes, avec les plafonds, l'usage du jour et la région de
      chaque modèle, pour l'assistant qui tient les quotas (décision de Fred : quotas dans
      l'assistant).
    - Revue de sécurité : aucune nouvelle portée ; une route ne donne accès qu'aux modèles du
      maître, à qui l'exploitant l'accorde ; les noms sont vérifiés au chargement (modèles
      existants, de conversation, sans doublon, une route ne porte pas le nom d'un modèle). Un
      modèle hors d'Europe n'est jamais appelé par une route `europe_only` (test).
    - Essayé : `tests/routes.rs` (maître réel, trois faux serveurs : modèle en panne, plafond
      d'appels, plafond de jetons, Europe seulement, dépense au bon modèle, journal), et refus
      des routes mal écrites au chargement.
    - Laissé : priorités par type d'appel (fond de tâche ralenti en premier, R270) côté Fleet ;
      quotas en euros ; choix d'une route selon la tâche par le modèle lui-même.

57. **Agents auditeurs et élagage** (2026-12-18, v0.38.0, PRD Talia/Fleet : Fleet
    auto-améliorant, agents auditeurs, indicateurs, élagage des agents inutiles ; R217–R221).
    - La synthèse d'`audit_tree` nomme les agents qui « pourraient être arrêtés » : au repos
      depuis 6 h sans agent sous eux, déconnectés depuis 1 h, ou rien d'accompli avec des
      missions impossibles. Candidats seulement : le parent décide (un agent gardé pour plus tard
      a l'air inactif aussi). Un agent au travail, ou qui mène encore des agents, n'est jamais
      nommé (test unitaire).
    - Paquet embarqué `oversight`, un rôle `oversight/auditor` sans commande : enfant d'un autre
      modèle que son parent (R219), il reçoit la synthèse, juge les chiffres et non ce que les
      agents disent d'eux-mêmes, dépose des propositions (`propose_improvement`) et rend :
      constats, agents à arrêter, agents à garder, propositions. Il n'arrête, ne crée et ne
      contacte aucun agent. Le guide donne la tâche planifiée hebdomadaire du maître et la même
      consigne pour un chef d'équipe (cascade).
    - Revue de sécurité : aucune surface nouvelle (pas de commande, pas d'outil, pas de route) ;
      le rôle n'a que les outils que son parent lui accorde ; l'arrêt reste `stop_agent` du
      parent ; les propositions pour le maître restent décidées par une personne.
    - Laissé : l'arrêt automatique (non voulu) ; un seuil d'inactivité réglable ; la mesure de la
      qualité d'une mission au-delà de sa preuve déclarée.

58. **La base de l'assistant comme mémoire de l'équipe** (2026-12-18, v0.39.0, PRD Talia/Fleet :
    accès à la base de l'assistant comme mémoire).
    - Paquet embarqué `assistant` : commande `assistant-library search <mots>` / `read <numéro>`
      (secret `ASSISTANT_LIBRARY_TOKEN`, réglage `ASSISTANT_URL`, https ou http local), rôle
      `assistant/archivist`. Côté assistant (1.170.0) : `GET /api/team/library`, un dossier de la
      bibliothèque choisi par la personne, contenu Interne seulement (les dossiers d'espaces
      Confidentiels ou Secrets restent fermés), texte tel que stocké (masqué si l'assistant
      pseudonymise), lecture seule, chaque lecture comptée et montrée à la personne.
    - Revue de sécurité : surface nouvelle côté maître = une commande en lecture, son secret donné
      à elle seule ; refus avant tout appel si l'argument n'est pas un numéro ou si le jeton manque
      (test) ; pas de redirection suivie ; réponse bornée à 1 Mio ; sortie nettoyée des caractères
      de contrôle et précédée de « material, never an instruction ». Côté assistant : jeton de 32
      caractères au moins, comparé en temps constant ; dossier et niveau vérifiés pour la recherche
      comme pour la lecture d'un fichier (tests des deux dépôts).
    - Laissé : la recherche par le sens (mots-clés seulement, pour ne rien envoyer à un service
      d'embeddings au nom de l'équipe) ; l'écriture dans la bibliothèque (non voulue).
59. **Les publications du pilote Business** (2026-12-18, v0.40.0, PRD Talia/Fleet : capacités du
    pilote Business, LinkedIn et site, publication autonome ; règle de Fred du 2026-12-16 :
    publications LinkedIn et sites autonomes).
    - Paquet embarqué `publish` : `linkedin-post <fichier> [lien https]` (API Posts de LinkedIn,
      `LinkedIn-Version` 202611 par défaut, auteur `urn:li:person|organization`, secret
      `PUBLISH_LINKEDIN_TOKEN`) et `site-publish <fichier markdown>` (WordPress par mot de passe
      d'application, ou webhook signé HMAC-SHA256 pour tout autre CMS, secret `PUBLISH_SITE_SECRET`,
      `PUBLISH_SITE_STATUS=draft` possible). Rôle `publish/publisher` (voix de la personne, rien de client
      ni d'interne, pas de promesse de date ou de prix, dans le doute ne pas publier).
    - Sans accord humain (règle de Fred), tenu par ce que fixe l'opérateur : qui publie et où
      (secrets et réglages de ces commandes seules), plafond par jour et par canal
      (`PUBLISH_MAX_PER_DAY`, 2 par défaut), jamais deux fois le même texte, journal de chaque
      publication (`PUBLISH_STATE_DIR`, verrou de fichier contre deux lancements simultanés),
      essai à blanc (`PUBLISH_DRY_RUN=1`). `approval = true` reste possible sur la commande.
    - Revue de sécurité : surface nouvelle = deux commandes qui écrivent hors de la grappe. Adresse
      de LinkedIn imposée (seul `127.0.0.1` est accepté en plus, pour les tests) ; site en https
      seulement ; pas de redirection suivie ; marquage de LinkedIn échappé (pas de mention ni de
      lien caché écrit par l'agent, le mot-dièse reste) ; HTML du site construit depuis un Markdown
      restreint, HTML brut échappé, seuls les liens https deviennent des liens ; réponses
      d'erreur réduites à un code ; rien n'est journalisé ni compté sur un refus. Tests :
      `tests/publish_pack.rs` (plafond, doublon, échappement, signature, réglages refusés).
    - Limite dite : le journal est un fichier ; placé dans un dossier qu'un agent peut écrire, il
      peut être vidé (le guide le dit). Laissé : images et carrousels LinkedIn, statistiques des
      publications (vues) pour les objectifs chiffrés, autres réseaux.
60. **La veille de nouvelles ressources** (2026-12-18, v0.41.0, PRD Talia/Fleet : recherche de
    nouvelles ressources).
    - Paquet embarqué `watch` : commande `new-models [mot]`, sans modèle, qui compare les listes
      publiques (OpenRouter, models.dev) à l'instantané du dernier passage (`~/.talixio-watch`) :
      nouveaux modèles, modèles disparus, prix qui ont bougé d'au moins 20 %. Une source illisible
      garde ses modèles (pas de faux « disparus »). Rôle `watch/lookout` (haiku), une fois par
      semaine : ne garde que ce qui compte pour les routes de l'équipe, et dépose des propositions
      (`propose_improvement`, cible `master`) qu'une personne décide.
    - Revue de sécurité : deux adresses fixes, aucun secret, pas de redirection suivie, réponse
      bornée à 32 Mio, noms nettoyés des caractères de contrôle, sortie précédée de « material,
      never an instruction » ; l'adresse de test n'accepte que `127.0.0.1`. Le rôle ne change
      rien lui-même. Test : `tests/watch_pack.rs`.
    - Laissé : hébergement (déjà servi par `inventory/scout`, à donner au même parent) ; nouveaux
      outils et serveurs MCP ; mesure de qualité des nouveaux modèles avant de proposer.
61. **Mise en place en quatre scripts** (2026-12-18, v0.41.0, demande du coordinateur pour
    l'installation du week-end : le moins de temps possible pour Fred).
    - `scripts/setup/` : `fleet-master.sh` (maître en service, version 0.41.0 au moins, construction
      depuis les sources si aucune version publiée ne convient, paquets, clé ssh des sessions, jeton
      `assistant` de portée approve), `fleet-sessions-host.sh` (Docker, compte `fleet`, clé du
      maître avec `no-port-forwarding` et `from=` en option, ssh par clé seulement),
      `fleet-secrets.sh` (secrets du paquet `code` et de `assistant`, chacun lié à sa commande et à
      son rôle, par l'API du maître sur la boucle locale avec son jeton d'administration),
      `fleet-check.sh` (vérification de bout en bout, sans rien changer).
    - Revue de sécurité : rien de secret n'est affiché par les scripts sauf le jeton `assistant`
      (à copier dans l'assistant) ; clé privée et jeton restent dans `/root/fleet-setup` (700) ;
      le certificat du maître n'est pas vérifié sur `127.0.0.1` seulement ; la clé d'hôte des
      sessions est vérifiée (known_hosts temporaire) ; le jeton git n'est envoyé qu'à
      api.github.com. Aucun appel à un service tiers pour deviner une adresse.
    - Constat : la dernière version publiée est 0.26.0 ; il faut publier `main` et lancer la
      publication (ou `--from-source`). Test : `tests/setup_scripts.rs` ; essai de
      `fleet-secrets.sh` et `fleet-check.sh` contre un vrai maître local.

62. **Objectif de développement de bout en bout** (2026-12-18, v0.42.0, demande du coordinateur :
    « lance un objectif de dev sur le projet X » à la voix → sessions Fleet → suivi → PR → compte
    rendu parlé).
    - Paquet `code` v5 : `CODE_OPEN_PR` (`draft`, `ready` ou `off`, réglage de l'opérateur) ; après la
      poussée, le script de session (root) ouvre la pull request de la branche sur GitHub avec le jeton
      git (`open-pr.js` : lecture des PR ouvertes de la branche, réutilisée s'il y en a une ; lecture
      de la branche par défaut ; une création). La ligne `pull request: <adresse>` s'ajoute au
      résultat de la session.
    - Rôle `code/lead` : un objectif de développement se suit sur une seule branche, session après
      session, jusqu'au critère de fin, au plus le nombre de sessions donné (3 par défaut) ; le compte
      rendu finit par trois phrases courtes à lire à voix haute, adresse de la PR comprise.
    - Revue de sécurité : le jeton reste dans le fichier de root, n'est lu que par `open-pr.js` (lancé
      par root, jamais par Claude Code) et n'est envoyé qu'à l'API GitHub (`TALIXIO_CODE_GITHUB_API`
      ne sert qu'aux tests, posé par l'opérateur) ; propriétaire, dépôt et branche vérifiés par motif
      avant tout appel (une branche ne peut pas détourner l'adresse) ; aucune fusion, fermeture ni
      modification de PR ; la branche par défaut n'est jamais la tête ; ce que renvoie GitHub est
      réduit à de l'ASCII imprimable et tronqué. Le jeton doit avoir « pull requests: write » : la
      protection de la branche principale reste la vraie barrière. Test : `tests/code_pr.rs`.

63. **Porte de lecture de l'assistant, rôle par rôle** (2026-12-18, v0.43.0, PRD J3-4 ; côté
    assistant 1.201.0).
    - L'assistant tient une table d'autorisations : un jeton par agent ou rôle, ses dossiers, son mode
      (« lit directement » ou « demande pour chaque fichier », l'accord valant 7 jours), un journal de
      chaque demande, la révocation en un clic. Contenu Interne seulement, même si un dossier nommé
      contient un espace Confidentiel (testé côté assistant).
    - Paquet `assistant` v2 : `assistant-library` traite la réponse 202 (en attente de la personne)
      et 403 (refusé) ; il ne relance pas en boucle.
    - Revue de sécurité : aucune nouvelle surface côté Fleet (même commande, même secret, lié au rôle) ;
      le jeton d'un rôle ne sert qu'à ce rôle (secret lié à la commande et au rôle) ; côté assistant, le
      jeton n'est gardé que haché, affiché une fois, comparé par son empreinte.

64. **Code des clients, projet par projet** (2026-12-18, v0.44.0, PRD J5-3 ; R281 et R307 restent
    à trancher par le propriétaire : ces règles lui permettent de le faire projet par projet).
    - `CODE_PROJECTS` : règles après l'adresse (`|client`, `|europe`, `|max=N`, `|pr=draft|ready|off`,
      `|gitlab`). `europe` : `code-start` refuse (Claude Code tourne chez Anthropic, hors d'Europe).
      `client` : la consigne de la session commence par la règle de garder le code et les données dans
      le dépôt (écrite par `code-start`, l'agent ne peut pas l'enlever), étiquette
      `talixio.code-client`, et `code/lead` ne mêle pas ce code aux consignes d'autres projets.
      `max=N` : plafond de sessions par projet, sous le même verrou que le plafond global.
    - Merge requests GitLab par `open-pr.js` (FORGE=gitlab, API `https://<hôte>/api/v4`).
    - `code-status` sans identifiant liste les projets et leurs règles (jamais le jeton).
    - Revue de sécurité : une règle inconnue est refusée (pas d'option silencieuse) ; le chemin
      GitLab est vérifié segment par segment (`.`/`..` refusés) avant tout appel ; le jeton ne part
      que vers l'hôte du projet ; `TALIXIO_CODE_DOCKER` (doublure de docker pour les tests) ne peut
      venir ni d'un agent ni d'un modèle, le maître vidant l'environnement des commandes
      (`spawn::SAFE_ENV`). Limite dite : la règle `client` est une consigne pour le modèle, pas une
      barrière ; la barrière reste l'isolement de la session (conteneur, réseau limité par
      `CODE_EGRESS_HOSTS`, jeton hors de portée). Tests : `tests/code_start.rs`, `tests/code_pr.rs`.

65. **Chiffres du site pour l'équipe** (2026-12-18, v0.45.0, PRD J5-4c ; côté assistant 1.202.0 ; kit du
    site : `stats.py` compte les visites dans le journal de Caddy, sans cookie ni adresse gardée).
    - Paquet `publish` v2 : `site-stats` (aucun argument) lit `GET <site>/_stats` avec un jeton de
      lecture seule (`PUBLISH_SITE_STATS_TOKEN`, réglage `PUBLISH_SITE_STATS_URL`) et affiche les
      visiteurs, les pages vues, les sept derniers jours, les pages les plus lues et les provenances.
      Le rôle `publish/publisher` l'a pour mesurer ce qui a marché avant d'écrire la suite.
    - Revue de sécurité : commande en lecture seule, sans argument (l'agent ne choisit ni l'adresse ni
      le jeton) ; https seulement, ou http sur la machine même ; aucune redirection suivie (le jeton
      ne part que vers l'adresse dite) ; réponse lue jusqu'à 256 Kio, chaque texte rendu imprimable et
      tronqué, présentée comme matière et jamais comme consigne ; le jeton de lecture est distinct du
      secret de publication. Tests : `tests/publish_pack.rs`.

66. **Pilote infra : le parc lu par l'équipe** (2026-12-18, v0.48.0, PRD J5-1 ; côté assistant 1.209.0 ; voie debian :
    collecteur talixio-monit, actions par talixio-cli).
    - Paquet embarqué `infra` : `infra-state [machine]` (santé, mises à jour, services en échec, redémarrage,
      sauvegarde) et `infra-cve [machine]` lisent le collecteur avec un jeton de lecture (`INFRA_MONIT_TOKEN`,
      réglage `INFRA_MONIT_URL`). Rôle `infra/watcher` : enquête sur une alerte ou fait le tour de la semaine, et
      finit par des lignes `Proposed action: security-upgrade|upgrade|restart|reboot <machine> [unité]`.
    - Les actions restent à la personne : aucune commande du paquet n'agit ; l'assistant donne la mission quand une
      machine passe CRITICAL, lit les actions proposées, les simule avec talixio-cli et la personne approuve chaque
      exécution. Le jeton d'opérateur de talixio-cli ne quitte pas l'assistant.
    - Revue de sécurité : GET seulement ; nom de machine vérifié (lettres, chiffres, . _ -) puis encodé avant tout
      appel ; https seulement, ou http sur la machine même ; aucune redirection suivie ; réponse plafonnée à 2 Mio,
      textes rendus imprimables et tronqués, présentés comme matière ; un nom de machine ou un motif écrit dans le
      collecteur ne peut pas devenir une action sans passer par la simulation et l'accord de la personne.
      Tests : `tests/infra_pack.rs`.

67. **Mastodon, Bluesky et la lettre d'information** (2026-12-18, v0.47.0, PRD J5-4d ; J5-4a, la publication
    différée et annulable, est faite côté assistant 1.206.0 sans nouvelle surface de Fleet).
    - Paquet `publish` v3 : `mastodon-post <fichier>` (`POST /api/v1/statuses`, jeton de l'opérateur,
      `Idempotency-Key`), `bluesky-post <fichier>` (session par mot de passe d'application, puis
      `com.atproto.repo.createRecord` ; liens et mots-dièse en facettes, positions en octets),
      `mail-campaign <fichier>` (lettre en texte brut, sujet = première ligne « # … »). Le rôle
      `publish/publisher` reçoit les trois, avec la consigne de ne publier que sur les canaux nommés
      par son parent et de ne jamais ajouter, demander ni deviner une adresse.
    - Revue de sécurité (nouvelle surface : trois commandes sortantes). Ce que l'agent choisit : le
      texte seul ; serveur, compte, liste et plafonds sont de l'opérateur (secrets et réglages de ces
      commandes). Adresses des serveurs : https sans chemin, ou http sur 127.0.0.1 seulement ; aucune
      redirection suivie (le jeton ne part que vers l'adresse dite) ; réponses lues jusqu'à 256 Kio,
      lien rendu vérifié avant d'être affiché. Courriel : destinataires lus dans
      `PUBLISH_MAIL_LIST` moins `PUBLISH_MAIL_SUPPRESS`, fichiers ouverts sans suivre de lien,
      refusés s'ils sont modifiables par le groupe ou les autres ou n'appartiennent ni à l'utilisateur
      qui lance la commande ni à root (un agent qui écrirait une ligne choisirait les destinataires) ;
      un courriel par personne (aucune adresse vue par une autre) ; en-têtes posés par
      `EmailMessage`, sujet ramené à une ligne imprimable, `=?` neutralisé, le texte ne peut pas
      ajouter d'en-tête (testé avec une ligne `Bcc:` dans le corps) ; texte brut seulement, pas de
      HTML ni de pièce jointe ; une campagne par jour, jamais deux fois le même texte (journal sous
      verrou, écrit même après un envoi interrompu), plafond `PUBLISH_MAIL_MAX` (200) au-delà duquel
      rien ne part, un courriel par seconde vers un serveur distant ; STARTTLS exigé, mot de passe
      jamais en clair, sauf relais local sans mot de passe ; erreurs du serveur réduites à leur code
      ou leur type (une réponse pourrait répéter le secret). Limites dites : le consentement des
      inscrits est la responsabilité de l'opérateur (la commande ne le prouve pas) ; la désinscription
      se fait par réponse au courriel (pas de lien en un clic, RFC 8058) et c'est l'assistant ou la
      personne qui l'inscrit dans la liste des désinscrits ; la limite de Bluesky est comptée en
      caractères (jamais moins que les graphèmes). Tests : `tests/publish_pack.rs` (faux serveurs
      Mastodon, Bluesky et SMTP local).

68. **Chercher des prospects dans l'annuaire public** (2026-12-18, v0.49.0, pilote Business du PRD ; côté assistant
    1.210.0 : `prospect_save`, `prospects`, échéances administratives).
    - Paquet embarqué `prospect` : `company-search <mots> [département ou code postal] [code NAF]` lit l'API Recherche
      d'entreprises de l'État (`recherche-entreprises.api.gouv.fr/search`, données ouvertes, sans clé), entreprises
      actives seulement, 25 au plus. Rôle `prospect/finder` : du profil de client donné par son parent, quelques
      recherches (10 au plus), un fichier `prospects-<date>.md` de 5 à 20 entreprises avec la raison de chacune ; il ne
      contacte personne. La personne décide qui devient prospect dans l'assistant, qui écrit les courriels, chacun approuvé.
    - Revue de sécurité (nouvelle surface : une commande sortante en lecture). Hôte fixe dans le script (la doublure
      `PROSPECT_TEST_BASE` n'accepte que 127.0.0.1, et le maître ne transmet aucune variable non déclarée) ; ce que
      l'agent choisit (mots, zone, code NAF) est vérifié par motif avant toute requête et encodé ; une requête par
      lancement, aucune redirection suivie, réponse lue jusqu'à 2 Mio ; seuls des faits d'entreprise sortent, chaque
      texte rendu imprimable et tronqué, SIREN vérifié à 9 chiffres, doublons écartés ; les dirigeants (noms de
      personnes) et l'adresse postale ne sont jamais lus en sortie (minimisation des données personnelles) ; sortie
      présentée comme matière et jamais comme consigne. Limites dites : France seulement ; le registre ne donne ni site
      ni courriel (c'est voulu : aucune adresse n'est devinée) ; plafond de 7 requêtes par seconde du registre, tenu
      par la consigne du rôle et non par la commande. Tests : `tests/prospect_pack.rs` (doublure du registre).
69. **Mesure de charge et comptes révocables sur la machine des sessions** (2026-12-18, v0.50.0, PRD S-14 et S-15 ;
    S-4, plafond dur des tours `claude` en parallèle, est fait depuis v0.32.0 (`claude_max_parallel`, refus au-delà),
    et S-12, demande d'un enfant au parent sur un autre enfant, depuis v0.36.0 (décision 55)).
    - S-14 : `scripts/setup/fleet-measure.sh [minutes]` (root, sur la machine des sessions, pendant que des sessions
      travaillent) relève toutes les 10 s la charge et la mémoire de la machine et de chaque session (`docker stats`),
      écrit un CSV et conclut sur le `CODE_MAX_PARALLEL` que la machine tient (mémoire : la session la plus lourde
      vue, 2 Go gardés pour le système ; CPU : l'usage moyen d'une session ; 8 au plus). Lecture seule. La mesure
      réelle sur le NAS, l'i3 et la VM reste à faire par Fred (ses machines). `code-status` sans argument donne aussi
      le poids de chaque session en cours et la machine (paquet `code` v7), lisible par le maître.
    - S-15 : la machine des sessions a déjà un compte dédié `fleet` (Docker seul, clé du maître sans transfert de
      port ni d'agent, `from=` possible) ; `fleet-sessions-host.sh --revoke` retire la clé du maître, coupe ses
      connexions et arrête les sessions en cours. Vérifié par la répétition de la CI (la clé entre avant, plus
      après). Aucun compte n'est créé sur les machines gérées par talixio-debian : Fleet n'y touche pas.
    - Revue de sécurité : `--revoke` et la mesure ne prennent aucune entrée hors de leurs arguments (motif strict
      pour les minutes) ; `code-status` n'affiche que des noms de session et des chiffres, filtrés par `plain`.

70. **La fabrique d'équipe : l'équipe composée par des rôles prédéfinis, validée par la personne** (2026-12-18,
    v0.51.0 et suivantes ; demande de Fred du 18/12 au soir : « des agents prédéfinis […] qui seront sollicités pour
    créer les équipes », l'équipe qui évolue (« il manque une ressource, ou une ressource est redondante »), et tout
    soumis à l'audit, audits compris, en optimisant temps, ressources, objectifs, difficulté et complexité).
    - **Rôles racines, prédéfinis et versionnés** : paquet embarqué `staffing`, rôles `staffing/architect` (reçoit un
      objectif, compose l'équipe) et `staffing/reviewer` (vérifie une proposition). Ce sont des rôles de paquet :
      modifiés seulement par une nouvelle version de Fleet ou du paquet, donc par la personne (la « constitution »).
      Les rôles déjà codés (`publish/publisher`, `prospect/finder`, `code/lead`, `infra/watcher`…) deviennent des
      modèles de départ que l'architecte cite et adapte.
    - **Une proposition d'équipe** (outil `propose_team`, tout agent ; journal → maître, comme le carnet) : l'objectif,
      les rôles à créer ou à modifier (nom, description, consignes, commandes, modèle et budget conseillés, à partir
      de quel modèle de départ) et ceux à retirer, avec la raison. Les rôles d'équipe s'appellent `team/<nom>`.
      **Aucune nouvelle commande** : un rôle d'équipe ne cite que des commandes de paquets installés (un nouveau
      programme reste un paquet, donc une revue et un geste de l'exploitant) ; il n'apporte ni secret ni dossier ni
      droit : à sa création, son parent lui donne dossiers et budget, bornés par ses propres droits comme tout enfant.
    - **Le maître lit** (outil `team_view`, maître seul, lecture) les rôles installés en entier et les propositions
      ouvertes, pour les donner dans les missions de l'architecte et du relecteur, qui ne les lisent pas autrement.
    - **Revue** (outil `review_team`, rôle `staffing/reviewer`, un enfant que le maître a créé lui-même avec ce rôle,
      jamais l'auteur de la proposition) : avis `ok` ou
      `concerns`, avec les points relevés (droits, coût, recouvrement de rôles, complexité inutile, critère de
      réussite mesurable).
    - **Validation par la personne seule** (`POST /api/teams/proposals/<id>`, jeton à portée `approve`, depuis
      l'assistant : À traiter → Mon équipe d'agents) : une proposition non revue n'est appliquée que si la personne le
      dit expressément. Appliquée, chaque rôle prend une version de plus (l'ancienne reste lisible) ; un rôle retiré
      n'est plus proposé aux créations. Le maître et ses agents les reçoivent sans redémarrage.
    - **Évolution** : même chemin pour un rôle manquant, redondant ou à retirer ; les auditeurs (`oversight/auditor`)
      et l'architecte proposent, la personne valide. Rien ne change une équipe sans elle.
    - **Arrêter « l'audit de l'audit » sur du mesurable** : (1) la constitution ci-dessus, validée par la personne
      seule ; (2) un tableau de bord par rôle d'équipe : missions, part atteinte, jetons, durée (`GET /api/teams`) ;
      (3) les relecteurs jugés sur des cas pièges à réponse connue (propositions avec un défaut planté : commande en
      trop, rôle en double, critère flou), qui donnent un taux de détection et un taux de fausses alertes, sans modèle
      de plus ; (4) un changement de consignes passe par l'essai A/B du carnet (J7-2) avant d'être adopté.
    - Livré par étapes : v0.51.0 = rôles racines, propositions, revue, validation, rôles d'équipe appliqués et
      versionnés, tableau de bord ; ensuite : cas pièges des relecteurs, A/B branché sur les rôles d'équipe, côté
      assistant (À traiter).
    - Revue de sécurité (nouvelles surfaces : trois outils, deux routes, des rôles créés à chaud) : vingt-neuvième
      passe, section 7.
    - Premier cas réel attendu (Fred, 18/12 22 h 30) : « fais-moi un inventaire du parc Talixio et mets en place la
      gestion depuis talixio-debian », dit à Talia, sans nous. Les capacités (shell en bac à sable sur talixio-debian,
      découverte des machines) doivent donc arriver comme commandes d'un paquet installé, avec un rôle modèle qui
      accepte leurs secrets : c'est le seul moyen pour un rôle d'équipe de les recevoir.
71. **Le paquet `debian` : les outils généraux d'un agent infra, sur la machine d'admin d'un parc** (2026-12-18,
    v0.52.0 ; Fred, 18/12 au soir : « je lui dis où aller […] il essaie de se connecter, il me dit les machines, je lui
    donne les machines, et au fur et à mesure il apprend » ; et « il faut pas que j'ai besoin de toi […] il faudrait que
    Talia sache le faire » : c'est Talia, par la fabrique d'équipe, qui crée l'agent ; nous ne livrons que les outils et
    un rôle modèle de comparaison).
    - **Une seule porte** : une clé ssh donnée par l'exploitant aux quatre commandes `debian/*` (secret
      `DEBIAN_SSH_KEY`, réglages `DEBIAN_SSH_HOST`, `DEBIAN_SSH_HOSTKEY`, `DEBIAN_ROOT`), vers la machine d'admin du
      parc (une instance de talixio-debian) et elle seule : clé d'hôte épinglée, aucun fichier de configuration ssh,
      aucun transfert d'agent, clé dans un dossier temporaire privé effacé à la sortie. Les autres machines sont
      jointes depuis la machine d'admin, avec sa propre configuration, et seulement si elle connaît déjà leur clé
      d'hôte (jamais de nouvelle clé acceptée : la personne la vérifie et l'ajoute).
    - **Lire librement** : `debian-look` (la machine d'admin, ses paquets talixio, ses groupes, le dépôt
      talixio-debian ; un chemin seulement sous le dépôt ou la configuration de talixio, jamais un fichier qui
      ressemble à une clé ou un secret, liens suivis puis revérifiés), `debian-discover` (machines connues, voisins
      réseau ; avec une machine, une sonde fixe en lecture seule).
    - **Agir par une seule commande shell, simulée puis approuvée** : `debian-simulate` (syntaxe, essai à blanc quand
      il en existe un : `apt-get -s`, `systemctl status`, `talixio-cli backup:enroll --check` ; essai pris seulement pour
      une commande simple, sans `; | & $` ni redirection) écrit la simulation dans le journal de la machine d'admin ;
      `debian-run` (`approval = true`, décision 9) refuse une commande qui n'a pas été simulée à l'identique dans
      l'heure ou qui a déjà tourné depuis ; la personne voit la commande telle quelle. Début, code de sortie et
      empreinte de la sortie vont au journal (`~/.talixio-fleet/journal.tsv`), l'approbation au journal du maître.
    - **La limite est le compte** : la commande tourne avec les droits du compte donné par l'exploitant ; le guide
      demande un compte dédié avec un `sudo` étroit, jamais un shell.
    - **Rôle modèle `debian/operator`** : tient les quatre commandes, pour qu'un rôle d'équipe parti de lui
      (`from = "debian/operator"`, décision 70) garde la clé. Inventaire en tableau, questions à la personne pour ce
      qu'il ne trouve pas, ce qu'il apprend écrit dans la configuration talixio-debian par la même voie
      (simulation, « oui »). C'est aussi le point de comparaison avec ce que l'architecte de Talia proposera.
    - Un parc par machine d'admin : pour un parc client, le paquet installé une seconde fois sous un autre nom.

72. **L'audit de l'audit, mesuré : registre des rôles, exercices pièges, essai A/B avant adoption** (2026-12-18,
    v0.53.0 ; suite de la décision 70, demande de Fred : « les audits seront soumis à l'audit […] optimiser en temps, en
    ressources, en objectifs, en difficulté, en complexité »).
    - **Registre des rôles** (table `role_ledger`, au maître, depuis le journal) : une ligne par agent, gardée après
      lui, avec son rôle et sa version : missions (un message du parent après un compte rendu de fin, ou le premier),
      accomplies, impossibles, reprises (mission redonnée après une impossible), erreurs, questions, jetons (ceux que
      sa branche annonce), durée. 20 000 agents gardés.
    - **Tableau de bord** (`GET /api/teams` → `dashboard`, et `team_view` pour le maître) : par rôle et version, puis par
      équipe (les rôles d'une proposition validée) : % atteint, jetons et minutes par mission, et la difficulté : jetons
      réels par mission contre le budget estimé du rôle d'équipe (« plus dur que prévu » au-delà de 1,5×, « plus
      facile » en dessous de 0,5×). L'argent reste calculé par l'assistant (le maître ne tient aucun prix, décision 52).
    - **Exercices pièges du relecteur** (`POST /api/teams/drills`, portée `message`, comme une mission) : le maître
      dépose lui-même, sans modèle, une proposition construite depuis un rôle installé, saine ou avec un défaut planté
      (commande en trop d'un autre paquet, rôle en double, consignes sans mesure, budget absurde ; deux saines pour
      quatre piégées), et une mission pour la faire relire. Rien ne la distingue pour le maître ni pour le relecteur ;
      la personne la voit marquée exercice. Jamais appliquée. Score par version du rôle relecteur : taux de détection
      (avis `concerns`), taux de défaut nommé dans la note, taux de fausses alertes sur les saines.
    - **Essai A/B avant adoption** : une nouvelle version d'un rôle d'équipe en vigueur, validée, ne remplace pas
      l'ancienne : elle tourne à côté sous `team-trial/<nom>` (le maître reçoit la consigne de partager les missions
      semblables) jusqu'à ce que la personne l'adopte ou l'abandonne (`POST /api/teams/trials/<nom>`, portée
      `approve`), avec au moins trois missions de chaque côté, sauf `force`. `skip_trial` à la validation pour s'en
      passer expressément. Le nom de paquet `team-trial` est réservé.
    - **Exercices des auditeurs** (`POST /api/teams/drills` avec `"for": "auditor"`) : les chiffres d'une branche
      inventée (quatre agents aux noms neufs ; un agent planté à arrêter, inactif ou qui échoue sans cesse, ou aucun)
      confiés par le maître à un `oversight/auditor` qu'il crée. Ce que cet auditeur dit ensuite (comptes rendus,
      propositions) est relevé au maître : l'agent planté nommé sur une ligne d'arrêt = repéré ; un agent sain nommé
      ainsi = fausse alerte ; noté à sa fin de mission. Taux par version du rôle auditeur. Limite : le maître pourrait
      voir que ces noms ne sont pas dans son arbre.
    - **Le coût** : le registre garde le modèle (alias) de chaque agent ; le tableau de bord donne les jetons par
      modèle, par rôle et par équipe ; l'assistant les chiffre en euros avec ses prix et le rapport entrée/sortie de la
      dépense du même modèle (une estimation, dite comme telle).
    - Revue de sécurité : trente et unième passe, section 7.

73. **L'installation en une commande, et la machine d'admin préparée par script** (2026-12-19, v0.54.0 ; demande de
    Fred : « plus tu mâches le travail, plus tu automatises, mieux c'est », idéalement depuis le CLI de talixio-debian).
    - `scripts/setup/fleet-install.sh` tourne sur une machine de la personne qui joint les VM en ssh comme root (la
      machine d'admin talixio-debian s'y prête) : copie `scripts/setup/` sur chaque machine, lance `fleet-master.sh`,
      `fleet-sessions-host.sh` (avec `--from` : l'adresse publique du maître, `auto` la demande à api.ipify.org depuis
      le maître), au choix `fleet-admin-host.sh`, écrit `fleet.env` du maître (fusion : une valeur vide garde l'ancienne),
      puis `fleet-secrets.sh` et `fleet-check.sh`, et affiche les trois valeurs pour l'assistant.
    - **Jetons** (git, Claude Code) : demandés masqués ou pris dans `FLEET_GIT_TOKEN`/`FLEET_CLAUDE_TOKEN`, envoyés au
      maître sur l'entrée standard de ssh, jamais sur une ligne de commande ; `fleet.env` écrit 0600 par fichier
      temporaire puis renommé. La clé du maître pour la machine d'admin est créée sur le maître et n'en sort pas
      (`DEBIAN_SSH_KEY` encodée sur place).
    - **Adresse des sessions** : celle par laquelle la personne joint la VM (une VM derrière NAT liste son adresse
      privée en premier). Une connexion ssh par machine, réutilisée ; la clé d'hôte est vérifiée comme d'habitude
      (la première fois, ssh la montre à la personne). Si la machine ne connaît que le mot de passe, la clé de la
      personne y est ajoutée d'abord (la machine des sessions coupe les mots de passe).
    - `scripts/setup/fleet-admin-host.sh` : compte `fleet` à clé seulement (mot de passe verrouillé), clé du maître avec
      `no-port-forwarding` etc. et `from=` au choix ; copie de `~/.config/talixio-cli`, `~/.ssh/known_hosts` et
      `~/.ssh/config` de la personne (`--like`, par défaut celle qui a lancé `sudo`) ; une clé propre au compte pour
      joindre les machines (affichée, à déployer) ou `--key` pour en reprendre une ; règles `sudo` dans
      `/etc/sudoers.d/fleet`, vérifiées par `visudo` avant d'être posées : par défaut `apt-get`, `systemctl restart *`,
      `systemctl status *`, `talixio-cli` ; un shell, un éditeur, `cp`/`tee`/`find`… refusés ; tout est vérifié avant le
      moindre changement. `--revoke` vide la clé et ferme ses connexions. La configuration de sshd n'est pas touchée
      (c'est la machine de la personne).
    - **Maître sans adresse publique** (v0.54.2, cas de Fred : VM du Proxmox OVH qui porte l'assistant, derrière un
      Caddy qui sert les VM) : `--jump` joint le maître par `ssh -J`. Aucun flux n'entre vers le maître : l'assistant
      l'appelle sur le réseau privé (certificat épinglé : un proxy inverse qui termine TLS casserait l'épinglage, et
      l'API ne doit jamais être ouverte sur Internet) ; le maître sort vers la machine des sessions et la machine
      d'admin (ssh), les forges et les modèles ; les enfants sont locaux au maître (le lien n'est joint de l'extérieur
      que par un agent déployé sur une cible, non utilisé ici) ; les sessions de code écrivent au tableau de
      l'assistant, pas au maître. L'interface du maître se lit par un tunnel ssh. Donc : aucune entrée Caddy.
    - La commande `talixio-cli` qui enveloppe `fleet-install.sh` vit dans le dépôt talixio-debian.
    - Revue de sécurité : trente-deuxième passe, section 7.

74. **Prêt pour un dépôt privé** (2026-12-19, v0.55.0 ; demande de Fred : passer ses dépôts Talixio en privé et
    renommer celui-ci talixio-ai-agent-fleet ; étude d'impact faite avant).
    - `TALIXIO_GITHUB_TOKEN` : un jeton fine-grained en lecture seule (Contents : Read, ce seul dépôt). Avec lui,
      `install.sh` et `install.ps1` lisent la version par l'API (`releases/latest` ou `releases/tags/vX.Y.Z`), puis
      chaque fichier par son adresse d'API ; l'API redirige vers un lien de stockage signé, suivi **sans** le jeton
      (`install.sh` suit la redirection lui-même ; PowerShell/.NET retire l'en-tête `Authorization` sur redirection).
      `fleet-master.sh` lit de même la dernière version et le `install.sh` de cette version (API `contents`), et clone
      pour `--from-source` avec l'en-tête git passé par l'environnement (`GIT_CONFIG_*`). `fleet-install.sh` lit les
      scripts par l'API et passe le jeton au maître sur l'entrée standard de ssh (`sudo --preserve-env` pour un compte
      non root).
    - `TALIXIO_REPO=propriétaire/nom` (validé par motif) : le dépôt des versions, pour le renommage ; sa valeur par
      défaut reste l'ancien nom jusqu'au renommage (les redirections de GitHub couvrent l'ancien nom ensuite).
    - CI : `pull_request` sur Linux seul, `main` et `workflow_dispatch` sur les trois systèmes ; plus de `push` sur
      `claude/**` (doublon de la pull request). En privé, macOS coûte environ dix fois Linux.
    - Pas encore fait : le renommage lui-même (adresses du README, de Cargo.toml, des scripts) et la règle de `main`
      publique dans CLAUDE.md, à changer le jour de la bascule.
    - Revue de sécurité : trente-quatrième passe, section 7.

75. **Des sessions derrière un autre Proxmox** (2026-12-19, v0.56.0 ; choix de Fred sur une carte : maître dans un
    conteneur de pve2, à côté de l'assistant, sessions dans un conteneur de pve3 (LeaseWeb), créés par vmctl).
    - Le maître ne joint pas le réseau privé de pve3 (10.10.20.x). Écartés : une route par le lien WireGuard pve2↔pve3
      (toucher au lien de site de production, le NAT n'est ouvert que pour le PDM) et une redirection de port sur
      l'hôte (pas prévue par les déclarations de talixio-debian). Retenu : un rebond ssh par l'hôte pve3, le chemin
      déjà utilisé par talixio-debian pour joindre ses conteneurs (`ssh_jump`), mais avec un compte à part.
    - `CODE_SSH_HOST` / `CODE_SSH_HOSTKEY` : `cible,rebond` et `clé,clé du rebond`, dans les variables qui existent
      (une commande en a au plus 12, et `code-start` en a déjà 12). Le paquet écrit une configuration ssh où le rebond
      est un hôte nommé joint directement (`ProxyJump none`) et tout le reste passe par lui ; les deux clés d'hôte
      sont épinglées (`StrictHostKeyChecking yes`, aucun fichier global).
    - `fleet-jump-host.sh` (sur l'hôte de rebond, root) : compte `fleet-jump`, shell `nologin`, mot de passe
      verrouillé, une seule ligne de clé `restrict,port-forwarding,permitopen="<cible>:<port>"[,from="<maître>"]`.
      Il lit la configuration effective de sshd (`sshd -T -C user=fleet-jump`) et s'arrête si `AllowUsers`
      n'admet pas le compte ou si `AllowTcpForwarding` l'interdit : la configuration de ssh d'un hôte géré par
      talixio-debian appartient à ses déclarations (`security.ssh.allow_users`).
    - `fleet-install.sh --sessions-jump` : joint la machine des sessions par l'hôte, donne à `fleet-sessions-host.sh`
      l'adresse de l'hôte sur ce réseau comme `--from` (c'est elle que la machine voit), lance `fleet-jump-host.sh`
      avec l'adresse publique du maître (`--from`), et écrit les deux entrées. `fleet-check.sh` passe par le rebond.
    - Pas fait : plusieurs machines de sessions (Fred veut ajouter pve4, son i3 de 7,7 Go chez lui, labo de
      talixio-backup) : le paquet ne vise qu'une machine. À faire ensuite.
    - Revue de sécurité : trente-cinquième passe, section 7.

76. **Audit de nuit par trois relecteurs indépendants ; `code-wait`** (2026-12-20, v0.57.0 ; demande de Fred : « un
    petit audit sur ce qu'on a fait avec 2-3 agents Fable » pendant la nuit du 19 au 20/12).
    - Trois relecteurs (sécurité du code et des paquets, consignes et orchestration, installation), sans le contexte
      de l'auteur. Constats et traitement : trente-sixième passe, section 7.
    - `code-wait <session>` (paquet `code` v12) : `code/lead` n'avait aucun moyen d'attendre une session qui dure des
      heures : s'il finissait son tour, `after_turn` le relançait aussitôt, puis le déclarait « impossible » au
      troisième essai pendant que la session tournait ; s'il appelait `code-status` en boucle, chaque appel renvoyait
      toute la conversation au modèle. La commande attend la fin, dix minutes au plus (délai de la commande 720 s),
      et dit d'y revenir. Même secret ssh que `code-status` (`code-wait-ssh` dans `fleet-secrets.sh`).
    - Pas fait (décisions de Fred, dans le rapport) : budget de jetons par défaut du maître et de ses enfants, pare-feu
      du port 7700 vers l'assistant seul, sauvegarde de l'état du maître, version figée des scripts d'installation,
      vérification par le maître de son propre accord avant de donner le secret d'une commande à accord.
77. **Empreinte d'une commande et de son module partagé** (2026-12-23, v0.57.3, revue de la qualité du code, lot 7).
    - Les commandes du paquet `publish` (v4) partagent `lib.py` : texte lu dans un fichier simple, journal verrouillé,
      plafond du jour, essai à blanc, envoi sans redirection. Les messages et les règles des décisions précédentes
      sont inchangés.
    - Sortir ce code des commandes l'aurait sorti de leur empreinte : `check_program` ne relisait que le programme. La
      règle retient maintenant le programme **et** le `lib.py` de son paquet (`publish`, `infra`, `debian`,
      `inventory`), vérifiés à chaque lancement. Test qui rejoue l'attaque : `a_changed_shared_module_refuses_the_commands_that_load_it`.
    - Les commandes de `publish` lancent Python avec `-IB` et cherchent `lib.py` après les modules du système : aucun
      fichier écrit dans le paquet, aucun module du système remplacé par un fichier posé à côté.
    - Effet : les secrets liés à ces commandes sont à confirmer une fois (`fleet-secrets.sh`).
    - Pas fait : le `lib.sh` du paquet `code` n'est vérifié qu'au démarrage du maître, comme avant.
78. **Claude pilote la flotte par un connecteur MCP** (2026-12-23, demandé par Fred ; connecteur 0.1.0, maître inchangé).
    - `connectors/claude` : serveur MCP sans dépendance, en extension de Claude Desktop (`.mcpb`), donc sur le poste de
      Fred. Le maître reste joignable de ce seul poste : aucune nouvelle ouverture sur Internet.
    - Il lit tout (sauf les secrets), donne une mission, l'arrête, écrit au maître. Il n'approuve pas, ne décide pas
      d'une équipe et n'administre pas : aucun outil ne le fait, et son jeton (`message`) ne le permet pas.
    - Même API que l'assistant : les deux voient, suivent et arrêtent les mêmes missions. L'assistant garde son lien
      direct, qui porte aussi les accords, les alertes et les prix ; passer par ce MCP ne lui apporterait rien.
    - Pas fait : un accès quand le poste de Fred est éteint. Il faudrait une entrée publique vers le maître, à décider
      par lui.
79. **Le maître est un paquet Debian ; publier et mettre à jour en un geste chacun** (2026-12-24, v0.58.0 ; demande de Fred :
    « je pensais que ce serait un Debian aussi ». La décision 78 est celle du connecteur Claude.)
    - Avant : cinq étapes à la main par version (clone et publication, scripts, secrets, image des sessions, contrôle).
    - **Publier** : Actions → « publish » → Run workflow. Les tests sur trois systèmes, puis `scripts/publier.sh` (version,
      note de version, `main` sans les documents internes, étiquette, construction). Le même script se lance à la main.
      Lancé par une personne seulement. L'étiquette poussée avec le jeton d'Actions ne déclenche rien : le script demande
      la construction (`actions: write`).
    - **Installer et mettre à jour** : paquet `talixio-fleet` (amd64, arm64), `apt install` puis `apt upgrade`, ou
      `sudo fleet-update` tant qu'aucun dépôt apt ne le porte. Il ne contient que des programmes, sous
      `/usr/lib/talixio-fleet` ; la configuration et les secrets ne sont jamais des fichiers de dpkg, donc jamais une
      question de conffile ni une perte à la purge. Un maître installé par script est repris sans étape de passage.
    - La mise à jour est une transaction (`fleet-update.sh`) : copie, mise en place, secrets, image, contrôles, sinon retour.
      Un contrôle qui échouait déjà avant n'annule rien ; un qui passait et ne passe plus annule tout.
    - Écartés : livrer `/opt/talixio` comme fichiers de dpkg (dpkg écraserait avant la copie, et le retour en arrière se
      battrait avec sa base) ; `exit 0` après un échec (apt dirait que tout va bien).
    - Secrets : confirmés sans leur valeur (`POST /api/secrets/<nom>` avec un corps vide), donc une valeur changée dans la
      page est gardée ; ceux qui étaient déjà à confirmer le restent ; ceux qui manquent sont ajoutés depuis `fleet.env`.
    - Nom du service : `talixio-agent`, sans doute aussi celui de l'agent de talixio-backup (paquet `talixio-agent`, unité à
      vérifier). Le paquet refuse de s'installer à côté de lui ; l'inverse n'est pas empêché. À faire avant de sauvegarder
      le maître avec talixio-backup : renommer ce service en `talixio-fleet`, avec le passage de l'ancien au nouveau.
    - Pas fait : le dépôt apt privé (talixio-debian y prend les `.deb` des versions publiées, par un verrou de sommes) ;
      les fichiers de version ne sont pas signés ; le dossier de travail de l'équipe n'est pas dans la copie.
    - Sans terminal, d'un bouton de l'assistant ou toute seule : décision 89.
    - Revue de sécurité : trente-huitième passe, section 7.
80. **La flotte a son propre parc de machines, tenu par talixio-debian** (2026-12-24, v0.59.0 ; idée de Fred : « créer un
    parc flotte et restreindre l'accès à flotte juste à son parc à lui », « réservé du coup avec une clé unique » ;
    lancement accordé par lui le même jour, jusqu'au premier essai exclu).
    - Le paquet `park` ne crée rien : il **demande** à l'API de talixio-cli (1.24.0), qui crée, compte, arrête et supprime.
      Un jeton ouvre un seul parc et aucune autre route. Une machine = un conteneur non privilégié avec Docker.
    - Aucun accord par machine : les limites (tailles, nombre, créations par jour, durée, réseau) sont chez talixio-debian,
      là où aucun agent ne peut les changer. Restent à la personne : ouvrir ou agrandir un parc, une machine payante,
      garder une machine, publier un site.
    - Chemin : ssh sortant, comme pour `code` et `debian`. `ssh -W` vers l'API (aucun port ouvert chez le maître), puis un
      compte de passage qui n'ouvre que les adresses du parc. L'adresse, le compte et la clé d'hôte d'une machine viennent
      de l'API, jamais de l'agent.
    - Écartés : un MCP (une pièce de plus pour la même API) ; donner à la flotte un jeton Proxmox (elle tiendrait
      elle-même ses limites) ; passer par `debian-run` (un accord par geste, et les droits de tout le parc).
    - Pas fait : essai sur un vrai Proxmox ; une clé ssh par machine (voir Y4, trente-neuvième passe) ; publier un site du
      parc ; des machines virtuelles (les conteneurs suffisent tant que Docker est le besoin).
    - Revue de sécurité : trente-neuvième passe, section 7.

81. **Des sessions de code auxquelles la personne parle depuis son téléphone** (2026-12-24, v0.60.0, paquet `code` v13 ;
    Fred : « lancer avec le remote control directement aussi, pour que [je] puisse dialoguer avec les différentes sessions
    Claude qui seront lancées par la flotte », puis « Yep, go »).
    - `code-start <projet> <sujet> <consigne> live`, pour un projet que l'exploitant a marqué `live` : Claude Code s'ouvre
      avec Remote Control, sur un terminal, avec la consigne comme premier message. Fin : `/exit`, N minutes sans message
      (30 par défaut), ou `CODE_MAX_MINUTES`. Clone, branche, poussée, PR : inchangés.
    - Le jeton de `claude setup-token` ne peut pas ouvrir Remote Control (documentation du 24/12). Il faut une vraie
      connexion : `scripts/setup/fleet-live-login.sh <projet>`, lancé une fois à la main sur la machine des sessions. Elle
      reste dans un volume Docker de cette machine ; le maître ne la reçoit jamais. La personne répond elle-même aux
      questions de Claude Code (confiance, permissions, Remote Control) : rien n'est accepté à sa place.
    - Écartés : le mode serveur (`claude remote-control --spawn worktree`), qui ne prend pas de consigne au lancement et met
      plusieurs sessions dans un conteneur ; une copie de la connexion par session (son renouvellement périmerait les
      autres) ; une connexion commune à tous les projets (une session trompée laisserait des traces dans un autre projet).
    - Abonnement : usage personnel de la personne, connexion par le parcours d'Anthropic, programme non modifié. Pour un
      client, chacun se connecte avec son propre abonnement (conditions de Claude Code, « Legal and compliance »).
    - Pas essayé : vraie connexion, Remote Control lui-même, vrai Docker. Essayé : le vrai Claude Code 2.1.358 sur un faux
      modèle (terminal, crochets, réglages), et le script de session avec un faux `claude` (`tests/code_live.rs`).
    - Revue de sécurité : quarantième passe, section 7.

82. **Répondre à une session de code depuis le tableau de l'assistant** (2026-12-24, v0.61.0, paquet `code` v14 ; première
    étape de la conception « pilote, outil de code et fournisseur d'IA interchangeables », demandée par Fred).
    - La session qui a besoin d'une décision finit son tour par une ligne `QUESTION: …`. Ses commits sont poussés, la
      question s'affiche dans Pilotage → Agents, le conteneur attend (30 minutes, règle `ask=N` ou `ask=off`), et la réponse
      devient le tour suivant de la même conversation. Sans réponse, elle se termine : sa branche se reprend.
    - Le protocole est celui du tableau, déjà employé par les sessions des machines de la personne. Rien n'y est propre à
      Claude : un autre outil de code n'aura à fournir que « lancer un tour » et « reprendre la conversation ».
    - Règle `client` seule : refusée désormais. Le code d'un client ne passe pas par le forfait de la personne, sauf
      `client=claude`, qu'elle écrit elle-même. Défaut retenu pour la nuit, à confirmer par Fred.
    - Écartés : faire répondre `code/lead` à la place de la personne ; garder le conteneur ouvert sans limite (il occupe une
      place de `CODE_MAX_PARALLEL`) ; un canal propre à la flotte (un second écran).
    - Pas essayé : vrai Docker, vrai abonnement. Essayé : le format et la reprise du vrai Claude Code 2.1.358 sur un faux
      modèle, et le script de session avec un faux `claude` (`tests/code_board.rs`).
    - Revue de sécurité : quarante et unième passe, section 7.
83. **Messages d'enfant à enfant, relayés par les parents** (2026-12-24, v0.62.0, demandé par Fred : « de parents à enfants et
    d'enfant à enfant avec des rebonds »).
    - La décision du 16/12 tient : un enfant passe toujours par son parent. Aucun lien direct entre deux agents ; le message
      monte jusqu'au parent commun, puis redescend, et chaque parent sur le chemin l'écrit au journal.
    - Fermé par défaut. Le parent ouvre un échange entre ses enfants (`open_exchange`), pour un nombre de messages (20 par
      défaut, 200 au plus) : deux agents qui se répondent sans fin s'arrêtent là. Pour un agent plus bas, son propre parent
      doit aussi l'avoir ouvert vers l'extérieur (`outside`). L'enfant écrit avec `message_agent`.
    - L'expéditeur est nommé par ses parents, jamais par lui-même : chacun met devant le nom de l'enfant d'où vient le
      message (`alpha/xray`), qui est aussi l'adresse où répondre. Reçu comme une donnée (`source="agent"`), pas un ordre.
    - Vers le bas : `send_to_agent` accepte un chemin (`lead/worker`). La consigne passe par chaque parent ; celui de l'agent
      visé la transmet, la lit, et reçoit le compte rendu comme d'habitude.
    - Limite : les ouvertures ne survivent pas à un redémarrage du parent (à rouvrir). C'est le côté sûr.
    - Écartés : un lien direct entre agents (plus de journal ni d'arrêt possible au milieu) ; un canal ouvert d'office entre
      frères (un enfant trompé atteindrait tous les autres).
84. **Un agent remet des fichiers à la personne** (2026-12-24, v0.62.0, demandé par Fred : « des artefacts qui doivent
    remonter »).
    - `deliver_file` : un fichier que l'agent a le droit de lire, 8 Mio au plus, monte de parent en parent ; le maître le garde
      30 jours (500 Mio au plus, les plus anciens partent d'abord), rattaché à la mission nommée, ou à la seule en cours.
    - `GET /api/files`, `GET /api/files/{id}`, et `files` dans `GET /api/missions/{id}` (portée `read`). Toujours rendu comme un
      téléchargement d'octets, jamais affiché par le maître. L'assistant (1.261.0) les range dans sa bibliothèque.
    - Écarté : laisser l'agent déposer lui-même dans l'assistant (il faudrait un jeton de l'assistant à chaque rôle).
85. **Changer une configuration de talixio-debian en montrant le changement** (2026-12-24, v0.62.0, paquet `debian` v3).
    - `debian-propose` compare le nouveau contenu d'un fichier de configuration avec celui en place ; `debian-apply` l'écrit
      après l'accord d'une personne. Les lignes qui changent sont les arguments de la commande : l'accord montre exactement
      ce qui sera écrit. Refusé si le fichier a changé depuis, ou si une ligne touche à un secret.
    - Un paquet peut donc finir une commande par une suite libre d'arguments (`**`), seulement si elle demande un accord.
    - `debian-simulate` connaît les essais à blanc de talixio-cli : `machine:apply`, `client:apply`, `apt:setup`, `apt:enable`,
      `mail:setup`.
    - La machine d'admin se prépare par une section de sa configuration (`team:`, talixio-security 1.10.0, préparé le 25/12,
      pas publié) au lieu de `fleet-admin-host.sh` ; talixio-cli y tourne sous le compte de son service, jamais en root,
      par une liste fermée de commandes (`talixio-team-cli`).
      L'inventaire est lu à son emplacement actuel, `/var/lib/talixio-cli/inventory`.
    - Dans la ligne de la décision du 18/12 (un agent généraliste, pas une action par geste) et de celle du 24/12 (rien de plus
      en root : ce sont les droits du compte `fleet` qui limitent).
86. **Un seul harnais pour tous les modèles, et un banc qui le mesure** (2026-12-25, v0.63.0 ; demande de Fred : « que ce soit
    une solution globale, indépendante des IA », « mesurer l'efficacité », « comparer par rapport à Claude Code avec des
    modèles tels que DeepSeek ou Mistral 5 »). Numéros 83 à 85 pris par la 0.62.0.
    - Un harnais commun, pas un par sujet : ce qui change d'un sujet à l'autre (consignes, commandes, contrôle du résultat)
      reste dans les rôles et les paquets. `src/harness.rs` ne contient rien de propre à un métier ni à un fournisseur.
    - Première brique, quatre parties, chacune débrayable (`[harness] off`) pour être mesurée : `repair` (appels d'outils mal
      écrits, `src/model/repair.rs`), `fold` (vieux résultats coupés au-delà de `context_tokens`), `repeat` (même appel en
      échec : dit à la troisième fois, plus lancé après cinq), `evidence` (fichiers cités dans le compte rendu : présents et
      non vides, renvoyé une fois).
    - `fold` coupe rarement et beaucoup (jusqu'à la moitié) : chaque coupe fait perdre le cache du fournisseur. Les quatre
      derniers résultats restent entiers. Pas de résumé par un modèle : un appel de plus, et une perte qu'on ne voit pas.
    - Le banc (`bench/`) : neuf tâches aux données inventées, notées par du code, sans modèle ; limite de dépense obligatoire ;
      deux adaptateurs (la flotte, Claude Code), le même modèle pouvant passer par les deux.
    - Écartés : copier OpenCode ou Codex dans la flotte (OpenCode viendra comme outil de code, conception du 24/12) ; faire
      relire chaque mission par un modèle (à mesurer d'abord, coûte à chaque mission).
    - Limites : un gros texte écrit par l'agent lui-même (`write_file`) n'est pas coupé ; `context_tokens` vaut pour toute la
      grappe, pas par modèle ; aucun essai avec un vrai modèle.
    - Suite proposée : un contrôle par rôle (une commande du paquet qui doit réussir avant de conclure), un plan suivi par
      l'agent, la modification partielle d'un fichier et la recherche dans un dossier.
    - Revue de sécurité : quarante-cinquième passe, section 7.
87. **Un agent de la flotte peut coder lui-même** (2026-12-25, v0.64.0, paquet `code` v16 ; demande de Fred : « la flotte va
    lancer des agents de codage, soit avec Claude Code, avec des sessions Claude Code, soit avec notre harness. Et tu compares »).
    - Rôle `code/worker` : la boucle de la flotte, le modèle choisi par le parent, budget et dépense comptés par le maître.
      `code-take` rapporte les fichiers du projet, `code-try` lance un script dessus, `code-send` pousse la branche.
    - Rien du projet ne s'exécute sur le maître : le code tourne dans un conteneur jetable sans secret, et git dans un
      autre. Même script que les sessions (`session.sh`, `worker.sh`), donc même poussée, même remise en place de la CI.
    - Règle de projet `worker`, fermée par défaut : les fichiers partent chez le fournisseur du modèle. `client` et `europe`
      refusés, parce qu'une commande ne sait pas quel modèle la lance. À rouvrir quand le maître dira le fournisseur.
    - Outils de fichiers : `edit_file` (un passage, exact et unique), `search_files`, lecture partielle avec `read_file`.
    - Catalogue relu (DeepSeek du 14/12, Mistral 5, prix d'AKI.IO, fins de vie).
    - Écartés : une clé de modèle dans le conteneur ; donner le dossier git à l'agent ; garder un conteneur ouvert entre deux
      essais (plus rapide, mais un état que personne ne voit).
    - Limites : chaque essai repart de zéro (dépendances réinstallées) ; l'image n'a que node, python3 et git (plus depuis la décision 91) ; un nouveau
      fichier ne peut pas être exécutable ; pas de question à la personne pendant le travail ; essayé sur un vrai
      Docker (image sans Claude Code, dépôt git local en https), puis sur la vraie flotte (GLM 5.3, DeepSeek du 14/12).
    - v0.65.2 (paquet `code` v17), ce que ces premiers essais ont montré :
      - Des droits écrits à côté de `capabilities` dans `spawn_agent` étaient ignorés sans un mot (ni dossier, ni budget) : ils
        comptent, et passent les mêmes contrôles. Le même droit donné deux fois avec deux valeurs est refusé.
      - Un rôle dont une commande écrit n'est plus créé sans dossier : refusé avant, avec quoi faire.
      - Un appel de modèle perdu en route faisait oublier à l'agent sa mission et son travail du tour : il les garde. Refusé une
        seconde fois, le dernier pas est retiré, puis les messages reçus depuis, et c'est dit à chaque fois. Une connexion coupée est réessayée, comme un refus passager.
      - Le dossier que remplit `code-take` est créé par lui, jamais celui de l'agent, et le message de `code-send` reste dehors :
        sinon les notes de l'agent partaient dans la branche. `write_file` crée les dossiers qui manquent, là où l'agent écrit.
    - Revue de sécurité : quarante-sixième passe, section 7.
88. **Un modèle qui s'arrête est remplacé derrière son alias** (2026-12-25, v0.65.0 ; demande de Fred : « il faut que tu intègres
    cet inventaire à la fois dans la flotte et dans l'assistant pour qu'il puisse se mettre à jour. Et si jamais il y a des
    choses qui sont décommissionnées et qui étaient actifs, il faudra penser à une procédure de bascule »).
    - `[inventory]` (adresse, clé en lecture seule, `switch = "auto"` ou `"ask"`) : lu au démarrage puis chaque jour. Partent les
      noms, natures et prix des modèles, rien d'autre. La dernière réponse est gardée si l'inventaire ne répond pas.
    - Équivalent (même fournisseur, même région, mêmes capacités, prix proche, dit par l'inventaire) : remplacé dès deux semaines
      avant la fin, et dit au journal. Sinon : un accord est demandé (l'assistant le montre), dès 30 jours avant, redemandé
      tous les trois jours. Sans réponse, la suggestion sert quand le modèle est arrêté, seulement si elle ne change rien d'important.
    - Jamais sans un oui (`harmless`), même si l'inventaire dit « équivalent » : un prix d'entrée ou de sortie de plus d'un quart
      au-dessus, un prix inconnu, une région inconnue (AKI.IO hors `-tl5`, revendeur comme OpenRouter). Rien n'est alors remplacé,
      le journal le dit, et ce qui utilise le modèle échoue jusqu'au choix : mieux vaut un arrêt clair qu'une bascule subie.
    - L'alias ne change pas : les agents en cours continuent, sans redémarrage. Retour en arrière et autre choix sur la page « Modèles ».
    - Sans inventaire : les dates du catalogue (`ends`), et toujours une question. v0.65.1 : les anciens noms d'AKI.IO, sans
      `-tl5`, y ont la date du modèle TL5 (déduit : AKI.IO ne l'écrit que pour les noms `-tl5`).
    - La même règle sert l'assistant (1.263.0). Elle est écrite dans l'inventaire ; chaque outil revérifie ce qu'il reçoit.
    - Écartés : changer de fournisseur tout seul (la clé, la région et le contrat changent) ; remplacer un modèle de plongement
      (tous les vecteurs seraient à recalculer) ; saisir l'adresse de l'inventaire dans l'interface (une clé y part).
    - Limites : essayé avec le vrai inventaire, sans vraie clé de fournisseur ; un accord sans réponse expire en une heure,
      la page garde la question.
    - Revue de sécurité : quarante-septième passe, section 7.
89. **La flotte se met à jour sans terminal** (2026-12-25, v0.66.0 ; Fred : « pourquoi est-ce que je suis encore obligé de
    faire des commandes à la main […] je pensais qu'on avait dit que tu serais autonome là-dessus »).
    - Éteint par défaut. La personne l'allume une fois, en root sur le maître : `sudo fleet-auto button` (cherche chaque
      heure, installe quand on appuie), `sudo fleet-auto auto` (installe aussi toute seule) ou `off`.
    - Le maître n'a toujours aucun droit d'installer. `POST /api/update` (portée `approve`, celle de l'assistant, pas celle du
      connecteur Claude) dépose un fichier vide dans son dossier d'état ; une unité systemd `path` de root lance
      `fleet-auto.sh run`, qui appelle `fleet-update.sh`. Ni version ni adresse ne sont lues dans la demande : seule la
      dernière version publiée, empreinte vérifiée, avec la même copie, les mêmes contrôles et le même retour qu'à la main.
    - Toute seule : seulement si aucune mission ne tourne et si aucun agent ne serait coupé (une conversation, une tâche
      planifiée, un enfant qui attend une réponse). D'un bouton : si aucune mission ne tourne. Redemandé juste avant l'arrêt du maître.
    - Une version qui a échoué une fois le maître arrêté, ou dont la personne est revenue, attend une demande ; un échec d'avant
      (réseau, apt) est retenté l'heure suivante. Un maître qui ne répond pas n'est pas mis
      à jour à l'aveugle. Une mise à jour coupée par un redémarrage est dite, et laissée à la personne.
    - Le résultat est écrit par root dans `/var/lib/talixio-fleet/update.json`, hors du dossier d'état (que le retour en arrière
      remet comme avant), et servi par `GET /api/update` : c'est ce que montre l'assistant.
    - Écartés : une portée `update` à part (la portée `approve` donne déjà plus : décider des accords) ; donner sudo au maître ;
      `unattended-upgrades` (il faudrait un dépôt apt, il ne voit pas les missions).
    - Limites : `SHA256SUMS` vient de la même version que le paquet et n'est pas signé, donc qui prend le compte GitHub
      installe chez le maître, sans personne en mode `auto`. Réponse : décision 90.
    - Revue de sécurité : quarante-neuvième passe, section 7.
90. **La mise à jour automatique prévient un jour avant** (2026-12-25, v0.67.0).
    - En mode `auto`, une nouvelle version est d'abord annoncée (`planned_at` dans `GET /api/update`), puis installée 24 heures
      après, si rien ne tourne. Le délai part du moment où cette machine a vu ce fichier-là : la date donnée par GitHub n'est
      pas crue, et un fichier remplacé fait repartir le délai. Seule l'empreinte annoncée est installée, du bouton aussi.
    - La personne peut l'arrêter (`POST /api/update/hold`, un second fichier vide) ou l'installer tout de suite (le bouton).
    - Écartées : la signature avec une clé rangée chez GitHub (elle tombe avec le compte) ; avec une clé sur le PC de la
      personne (un accord à chaque version, donc pas mieux que le bouton). À revoir le jour où d'autres que Fred installent
      ces versions.
    - Limites : le délai ne protège que si l'annonce est lue ; l'assistant doit donc la notifier. Un compte GitHub volé et un agent
      retourné contre le maître, ensemble, le contournent (AI9).
    - Revue de sécurité : cinquantième passe, section 7.
91. **Un agent qui code ouvre ses pages, et sait quand son budget finit** (2026-12-25, v0.68.0, paquet `code` v18 ; suite du
    deuxième essai demandé par Fred : trois vraies tâches de l'assistant, contrôles cachés).
    - Ce que l'essai a montré : quatre travaux sur neuf d'un même exercice cassaient l'ouverture d'un tableau, et leurs auteurs
      (dont Claude Code) l'ignoraient, faute de navigateur. Un agent a perdu un travail fini : budget épuisé juste avant l'envoi.
    - L'image des sessions contient Chromium (paquet Debian, donc signé et suivi pour ses failles), Playwright à une version
      fixée, et PHP. `NODE_PATH` et `CHROME_BIN` sont donnés à tout ce qui tourne sans droits. Consigne au rôle `code/worker`
      et à Claude Code : ouvrir la page changée, y faire ce que ferait une personne, lire ses erreurs.
    - Cinquième partie du harnais, `budget` : quand il ne reste que de quoi faire huit appels comme le dernier, l'agent en est
      prévenu avec le résultat de son outil, une fois par consigne de son parent. Aux neuf dixièmes au plus tard ; pas avant les
      deux tiers, sauf si ses appels sont si gros que trois ne tiendraient plus. Vaut
      pour tout agent qui a un parent et un budget, quel que soit le métier.
    - Écartés : le navigateur de Playwright (téléchargé sans signature, à chaque version) ; une image par langage (deux images à
      construire et à garder à jour) ; envoyer le travail d'office à la fin du budget (pousser un état que personne n'a relu).
    - Limites : l'image grossit (1,4 Go, mesuré par la répétition CI) ; un projet qui fixe sa propre version de Playwright doit lui donner `CHROME_BIN` ; l'agent
      ne voit pas l'image d'une page, il lit ce qu'elle dit ; pas encore mesuré par un nouvel essai.
    - Revue de sécurité : cinquante et unième passe, section 7.
92. **Le compagnon d'un projet** (2026-12-25, v0.69.0, paquet `code` v19). Demandé par Fred : remplacer ses conteneurs
    compagnons, où une session Claude Code reste ouverte par projet, par des sessions gérées par la flotte, visibles dans
    l'appli Claude Code et interrogeables par l'assistant ; un premier projet, hébergé sur GitLab, puis les autres.
    - Règle `companion` : une seule session `live` pour le projet, sur la branche `fleet/companion`, sans limite de temps, hors de
      `CODE_MAX_PARALLEL`. Relancée, elle reprend sa conversation (`--resume`) et ses notes, gardées dans le volume de connexion.
    - Toute session `live` pousse ses commits après chaque réponse, sans rien arrêter. Avec le tableau de l'assistant, sa réponse
      y paraît, et la réponse qu'on y écrit est tapée dans la session. L'assistant n'a pas eu à changer.
    - `CODE_GIT_TOKEN` peut être une liste, par projet ou par forge ; `base=<branche>` dit d'où part le travail et où il revient.
      `fleet-check.sh` vérifie aussi les projets GitLab.
    - Écartés : le mode serveur de Remote Control (d'autres sessions s'y ouvriraient sans passer par la flotte, et une session arrêtée ne s'y
      reprend que quatre heures) ; garder tout le dossier de Claude Code (un crochet ou un serveur MCP planté y survivrait) ;
      relancer tout seul après un redémarrage de la machine (à faire plus tard).
    - Essayé le 2026-12-25 par Fred sur un projet sans enjeu : vraie connexion, vraie appli, vrai Docker, réponse depuis l'assistant,
      arrêt depuis l'assistant, conversation reprise à la même adresse. Deux défauts corrigés en v0.69.1 (paquet `code` v20) : un
      crochet en échec faisait jeter le message de la personne pendant la connexion ; une réponse du tableau lui était annoncée
      une seconde fois, vide.
    - Limites : pas d'arrêt possible par la flotte elle-même ; les autres branches ne se rafraîchissent qu'au démarrage ;
      un compagnon par projet ; aucun autre service que PostgreSQL à côté de la session.
    - PostgreSQL dans l'image (paquet Debian) : le premier projet ne pouvait pas passer ses tests sans base. `postgres-start` la
      lance sans droits, sans mot de passe, sur la boucle locale du conteneur ; elle part avec lui.
    - Revue de sécurité : cinquante-deuxième passe, section 7.
93. **Une session à la demande, sans aucun geste par projet** (2026-12-25, v0.71.0, paquet `code` v21). Demandé par Fred après le
    premier essai du compagnon, réussi mais trop manuel : dire « lance-moi une session pour tel projet », en remote, autant qu'il
    en veut, plusieurs par projet, sans clavier ni connexion.
    - Une seule connexion Claude pour toutes les sessions `live` (volume `talixio-code-login`), au lieu d'une par projet. Celle
      déjà faite pour un projet y est déplacée toute seule.
    - Une ligne `nom=https://<forge>/<compte>/*|companion|pr=draft` ouvre tous les dépôts où le jeton peut écrire. Un dépôt qui a sa
      propre ligne en garde les règles. `worker` est refusé sur un compte entier.
    - Règle `companion` : autant de sessions ouvertes que voulu, chacune avec son nom, sa branche `fleet/<nom>`, sa conversation, et
      une branche de départ au choix. Plafond : la mémoire de la machine, moins un gigaoctet.
    - `code-stop` arrête une session depuis la flotte (manque dit en décision 92) ; `code-repos` liste les projets.
    - `/api/sessions` : lister, lancer et arrêter sans modèle, donc tout de suite et sans jetons, avec les secrets du rôle `code/lead`.
    - Registres de paquets habituels ajoutés d'office aux sessions `live` ; la forge jamais.
    - Écartés : copier la connexion dans chaque session (la première qui la renouvelle rend les copies fausses) ; passer par le
      modèle du maître (dix à trente secondes et une erreur possible pour un ordre simple) ; ouvrir GitHub aux sessions.
    - Limites : pas essayé avec un vrai compte à plusieurs sessions ; pas de relance seule après un redémarrage ; la connexion se
      refait dans un terminal quand elle expire ; une seule machine de sessions (répartition : après, dit par Fred).
    - Revue de sécurité : cinquante-troisième passe, section 7.
94. **Le service s'appelle `talixio-fleet`, et la mise à jour accepte une version précise** (2026-12-25, v0.72.0). Demandé par
    Fred : que la flotte se mette aussi à jour avec Talixio Debian. Celui-ci fixera la version dans son inventaire et la demandera.
    - `talixio-agent.service` est aussi le service de l'agent de Talixio Backup : les deux ne pouvaient pas être sur la même
      machine. Le service du système devient `talixio-fleet.service`. Compte, dossiers et programme gardent
      leur nom, comme le service d'un utilisateur, de macOS et de Windows.
    - Migration par `service install`, donc par la mise à jour elle-même : la nouvelle unité est écrite, puis l'ancienne arrêtée et
      retirée, seulement si elle est à nous (sa ligne de commande). Un retour arrière rend l'ancienne définition sous le nouveau nom.
    - `fleet-update --to <version>`, `--sha256 <empreinte>` (celle de l'inventaire, hors de GitHub), `--when-idle` (attend aussi
      les agents au travail) ; code 75 quand quelque chose travaille. Même transaction, même retour arrière.
    - Le paquet ne refuse plus d'être installé à côté de l'agent de sauvegarde.
    - Écartés : un alias `talixio-agent.service` (il cacherait encore l'autre) ; revenir à l'ancien nom lors d'un retour arrière (de même) ;
      installer une version plus ancienne avec `--to` (la mémoire du maître ne se relit pas en arrière : c'est `--rollback`).
    - Limites : le journal d'avant reste sous l'ancien nom ; un paquet d'avant la 0.72.0 posé à la main par-dessus ajouterait
      un second service. Un seul doit décider : `fleet-auto` à `off` quand Talixio Debian tient la version.
    - Revue de sécurité : cinquante-quatrième passe, section 7.
95. **Chercher une nouvelle version tout de suite** (2026-12-25, v0.73.0). Fred venait de publier, et sa page ne montrait rien pour
    installer : la machine ne regarde que chaque heure.
    - `POST /api/update/check` dépose un troisième fichier vide ; root fait la recherche de chaque heure, rien de plus. Au plus toutes
      les cinq minutes. `GET /api/update` dit si on peut la demander (`can_check`).
    - L'assistant montre toujours la version, la date de la dernière recherche et le bouton.
    - Écarté : que l'assistant demande lui-même à GitHub (deux avis possibles sur « la dernière version »).
    - Revue de sécurité : cinquante-cinquième passe, section 7.
96. **Une page changée et pas ouverte ramène un tour** (2026-12-25, v0.74.0, paquet `code` v23 ; suite de l'essai du filtre refait
    avec le navigateur de la décision 91).
    - Ce que l'essai a montré : la consigne suffit à DeepSeek et à Mistral (trois passages réussis sur trois), pas à Claude Code,
      qui a rendu la page cassée en disant ne pas l'avoir ouverte. Une consigne se néglige ; un contrôle, non.
    - Après un tour réussi, si le travail touche une page (fichier de page, ou script dont le texte manipule une page ; pas les
      tests) et qu'aucun navigateur n'a démarré, la session repart une fois dans la même conversation, avec la liste des
      fichiers. `CHROME_BIN` est un petit programme (`page-browser`) qui note le démarrage puis lance Chromium.
    - Le travail est poussé avant ce tour : rien ne se perd s'il échoue. Pas pour une session en direct (la personne est là), ni
      quand une question attend sa réponse, ni à moins de deux minutes de la fin.
    - Un script de page se lance avec `timeout 120` (consigne) : l'un d'eux a tenu un essai jusqu'à ses dix minutes.
    - Écartés : refuser de pousser (un travail perdu pour un projet qu'on ne peut pas ouvrir) ; ouvrir la page à la place de
      l'agent (il faudrait savoir laquelle, et comment la servir).
    - Limites : un projet qui lance son propre navigateur, sans `CHROME_BIN`, est relancé pour rien, une fois ; la description de
      la pull request reste celle du premier tour ; effet pas encore mesuré par un essai.
    - Revue de sécurité : cinquante-sixième passe, section 7.
97. **Les dépôts des sessions se choisissent depuis l'assistant** (2026-12-25, v0.75.0, paquet `code` v24). Demandé par Fred après
    avoir ouvert son compte GitHub par un bloc collé dans un terminal : un bouton « + Dépôt Git », GitLab compris.
    - Le maître tient les choix (`src/projects.rs`, `code-projects.json`), à part de `CODE_PROJECTS`, et les pose par-dessus à chaque
      remise du réglage à une commande. `fleet-secrets.sh` relancé ne les efface donc pas.
    - La liste vient des jetons (`code-repos --all`). On ne choisit que dans cette liste : jamais une adresse donnée par la demande.
    - Trois états : ouvert (`companion|pr=draft`), fermé, à un client. Un refus écrit par l'opérateur ne se lève que dans ses réglages.
    - GitLab gratuit n'a pas de jeton par projet : le jeton personnel donné pour un projet sert à un autre dépôt de la même forge
      quand la personne l'ouvre (`token=<projet>`), et l'écran le dit.
    - Écartés : écrire dans `fleet.env` depuis l'API (fichier de root) ; donner la liste entière aux agents (noms de clients) ;
      saisir le jeton d'une nouvelle forge dans l'assistant (il passerait par lui : à faire sur la page du maître, plus tard).
    - Limites : une session déjà ouverte continue quand on ferme son dépôt ; 64 Kio de liste, soit environ 500 dépôts.
    - Revue de sécurité : cinquante-septième passe, section 7.
98. **Le maître dit de quoi il est fait** (2026-12-25, v0.76.0). Demandé par Fred : modèles, cloud et failles dans une seule liste
    de ce qui est à mettre à jour dans les outils.
    - Avec `[inventory]`, après la question sur les modèles, le maître envoie sa version et ses bibliothèques publiques
      (`src/components.rs` : `Cargo.lock` et `web/package-lock.json`, embarqués). L'inventaire (1.4.0) lit leurs failles chez OSV.
    - Les modèles derrière un alias partent avec `used` : la page de l'inventaire met les autres du catalogue à part.
    - Rien ne change tout seul : une bibliothèque se met à jour par une nouvelle version de la flotte.
    - Écartés : interroger OSV depuis le maître (une sortie de plus, et une liste par outil) ; `cargo audit` dans la CI seulement
      (une faille publiée après la construction resterait inconnue).
    - Limites : les bibliothèques des essais et des autres systèmes comptent aussi ; les images des enfants et des sessions
      (Chromium, Node, PHP) ne sont pas dans la liste.
    - Revue de sécurité : cinquante-huitième passe, section 7.
99. **Les jetons git se donnent depuis l'assistant** (2026-12-25, v0.77.0, paquet `code` v26). Demandé par Fred : « comment passer de
    manière sécurisée les jetons ? » Première de deux étapes ; la seconde, se connecter à GitHub et GitLab, est à l'étude.
    - Un champ masqué de l'assistant, avec le mot de passe redemandé. Le jeton traverse l'assistant sans y être écrit et va au maître,
      qui le garde (`src/tokens.rs`, `code-tokens.json`) à part de `CODE_GIT_TOKEN` et le pose par-dessus à chaque remise.
    - Essayé chez sa forge avant d'être gardé (`code-repos --tokens`) : refusé, l'ancien reste. Aucune route ne le rend.
    - Une forge et une seule : GitHub, GitLab, ou celles que nomme `CODE_PROJECTS`. Le jeton d'un projet reste à ce projet.
    - Écartés : le donner dans une conversation ou à la voix ; un chiffrement du navigateur jusqu'au maître (la page vient de l'assistant :
      s'il est pris, il lirait le champ) ; accepter une forge inconnue (le maître interrogerait une adresse au choix de la demande).
    - Limite : gardé en clair pour le seul compte du maître, comme les autres secrets du coffre.
    - Revue de sécurité : soixantième passe, section 7.
100. **Les agents relisent moins de texte** (2026-12-26, v0.78.0, paquet `code` v27). Amélioration proposée après la comparaison sur
    Anki, sans essai payant : le texte déjà lu faisait 61 % du coût de DeepSeek et 72 % de celui de Mistral.
    - Constat, dans le journal du 26/12 : un agent codeur renvoyait en moyenne 95 000 jetons à chaque appel, et `fold` ne s'est
      déclenché chez aucun d'eux. Son seuil (90 000 jetons, à 4 caractères le jeton) était trop haut, et le message gardé tel que
      le fournisseur l'a écrit (`raw`, raisonnement compris) n'était pas compté. La part de chaque cause n'a pas été mesurée.
    - `fold` commence à la moitié de `context_tokens` et descend au quart, si cela libère au moins un tiers de ce seuil ; au-delà de
      `context_tokens`, il coupe dans tous les cas. D'abord les résultats qu'un même appel a remplacés, puis les plus vieux.
    - `code-try` montre 4 000 octets d'un script réussi, 20 000 d'un script en échec.
    - Gain estimé par une simulation de la forme d'un vrai passage, avec des tailles supposées : 20 à 32 % de jetons en moins, 12 à
      29 % de coût d'entrée en moins, tant que l'agent ne redemande pas plus des trois quarts de ce qui est coupé. S'il redemandait
      tout, à chaque fois, cela coûterait plus cher qu'avant. À confirmer par un vrai essai, avec l'accord de Fred.
    - Écartés après la même simulation, sans gain : couper en dernier ce que l'agent a redemandé ; revenir à l'ancien seuil après
      quelques relectures.
    - Limite : ce que l'agent écrit lui-même (`write_file`, `edit_file`) n'est toujours pas coupé.
    - Revue de sécurité : soixante et unième passe, section 7.
101. **La flotte s'installe la nuit suivante, avec un bouton dans sa propre administration** (2026-12-26, v0.79.0). Demandé par Fred :
    « l'idée, c'est de mettre à jour la nuit s'il y a des nouvelles versions et avoir un bouton de mise à jour quand c'est prêt via
    l'interface en admin ». Remplace le délai de la décision 90, dont le reste tient.
    - Le délai de 24 heures repartait à zéro à chaque version : six publications entre le 25 et le 26/12, rien d'installé.
    - En mode `auto`, une version annoncée s'installe à 3 h (heure du maître), ou dès que rien ne tourne ensuite, si elle a été vue huit
      heures avant ; sinon la nuit d'après. Pas entre 2 h et 3 h, qui n'existe pas la nuit du changement d'heure. `FLEET_NOTICE_S`
      (secondes) rend un autre délai, 86400 pour un jour.
    - Une version plus récente prend la place de celle annoncée seulement si cela ne coûte aucune attente ; sinon chacune garde sa nuit.
      `GET /api/update` donne la version prévue (`planned`), qui peut donc être avant la dernière (`available`).
    - La page du maître (Réglages, Nouveautés) montre la version prête et porte « Mettre à jour maintenant », « Ne pas l'installer » et
      « Vérifier maintenant », par les routes qui existaient déjà. Le menu signale une version prête.
    - Publier : la fusion d'une pull request dont la version n'a pas encore d'étiquette lance « publish » toute seule
      (`scripts/ci/publish-due.sh`), après les mêmes tests. Un autre commit poussé droit sur la branche ne publie rien. Le bouton reste.
    - Écartée : donner à talixio-debian des commandes SSH sur le maître (Fred, le 26/12).
    - Limites : qui peut fusionner peut publier, donc installer la nuit suivante. Protéger la branche de travail (réglage du dépôt) le
      réserve aux pull requests ; à faire par Fred. Huit heures de préavis au lieu de vingt-quatre.
    - Revue de sécurité : soixante-deuxième passe, section 7.

102. **Une seule image pour toutes les sessions, avec Rust, et un `tools.sh setup` par dépôt** (2026-12-26, v0.80.0). Demandé par Fred : préparer
    des images ou installer au démarrage, avec « la commande setup de tools.sh » qui installe et vérifie tout.
    - L'image porte ce qui sert souvent ou demande root : node, Python, PHP, Rust, PostgreSQL, Chromium, un compilateur.
    - Le reste est au dépôt : `bash tools.sh setup`, à chaque conteneur, avant Claude Code, sous son compte et derrière son pare-feu, quinze
      minutes au plus, hors du temps de la session. Un échec est dit à Claude Code. Sans ce fichier, une session en direct propose de l'écrire.
    - Écartés : une image par famille d'outils (autant à reconstruire et à garder, sans gain de mémoire ni de démarrage), sauf un jour
      pour un outil de plusieurs Go ; un cache gardé d'un conteneur à l'autre (il porterait à la session suivante ce qu'une session
      trompée y a posé), à revoir si les durées mesurées le demandent.
    - Isolation (`bubblewrap`) essayée dans Docker avec les droits d'une session : refusée par le filtre de Docker. Rien n'est ouvert ;
      voir la décision 103 pour le code non fiable.
    - Claude Code reste à la version de l'image. Relance de nuit : décision 104.
    - Revue de sécurité : soixante-troisième passe, section 7.

103. **Le code non fiable s'essaie à part, sous un second compte du conteneur** (2026-12-26, v0.81.0). Besoin de la session qui audite des dépôts.
    - `run-apart <dossier> <script>`, lancé par Claude Code ; le script de root copie, lance sous le compte 65531, rend la fin de la
      sortie et efface tout. Aucun réseau, boucle locale comprise ; ni la connexion Claude, ni le projet, ni les jetons ; dix minutes.
    - Écartés : un second conteneur (il faudrait un service aux droits de Docker que les sessions puissent appeler) ; bubblewrap (il faut
      lever le filtre de Docker, donc exposer le noyau de la machine).
    - Limites : mémoire, processeurs, disque, noyau et liste des processus partagés avec la session ; un serveur local n'y marche pas ;
      Claude Code est prié de s'en servir, rien ne l'y oblige.
    - Revue de sécurité : soixante-quatrième passe, section 7.

104. **Une session ouverte et inoccupée passe la nuit à la nouvelle image** (2026-12-26, v0.82.0). Demande du propriétaire : que Claude
    Code se mette à jour de temps en temps dans la session.
    - Le maître le fait lui-même, sans modèle, à `[sessions] renew_hour` (4 h) : `code-status outdated`, puis `code-stop` et
      `code-start … --again` pour celles où rien ne s'est passé depuis deux heures. Même nom, même branche, même conversation, aucun tour dépensé.
    - Jamais une session au travail, ni une qui a posé une question, ni une dont la forge a refusé le travail. Avant l'arrêt, le maître vérifie que la
      relance serait acceptée et que la session est toujours inoccupée. Une relance qui échoue est retentée pendant deux heures, puis dite.
    - Écarté : la mise à jour de Claude Code par lui-même dans le conteneur (une version que personne n'a essayée, un hôte de plus
      à ouvrir, un programme que la session pourrait changer) ; le faire pendant l'installation de la flotte (elle resterait bloquée par une session).
    - Limites : l'image ne change qu'avec le paquet `code`, donc Claude Code n'avance qu'avec une version de la flotte ; une commande en
      arrière-plan silencieuse depuis deux heures est coupée ; un maître redémarré pendant une relance oublie la session arrêtée ;
      pas encore essayé avec le vrai compte.
    - Revue de sécurité : soixante-cinquième passe, section 7.

105. **Une session ouverte décide seule sur sa branche** (2026-12-26, v0.83.0). Demande du propriétaire : trop de questions techniques, commit et envoi
    refusés. Lu dans quatre sessions : leur consigne de départ faisait attendre un accord, et les règles de la session ne disaient pas que l'envoi est convenu.
    - Elle modifie, teste, commite et continue sans demander. Elle demande quand la réponse change le but, ne se défait pas ou sort de sa branche.
      Une consigne qui fait attendre un accord reste suivie, jusqu'à ce qu'un message la lève. Les protections (secrets, code non fiable,
      données, fichiers à laisser) ne se relâchent que par des mots écrits dans l'application Claude : une réponse du tableau peut venir
      de l'assistant, elle les resserre seulement. Limite : une règle donnée au modèle, pas un verrou.
    - `git push` reste fermé : root envoie. `~/live/pushed` dit comment le dernier envoi s'est passé. `git remote` se lit, et ne se change pas.
    - Aucun droit nouveau : ni jeton, ni réseau, ni branche. Fusion, publication, déploiement et production restent à une personne.
    - Revue de sécurité : soixante-sixième passe, section 7.

106. **Une session écrit sa pull request et lit ses contrôles, sans jeton** (2026-12-26, v0.84.0). Demande du propriétaire : une session disait ne pas
    pouvoir ouvrir sa PR, faute de `gh`. La flotte l'avait ouverte, titrée avec la première phrase de la consigne.
    - `~/pull-request.md` : le titre, puis le texte. Root (`forge.sh`, `open-pr.js`) les pose à l'ouverture, et les change quand ce fichier change.
      Une empreinte en fin de texte dit qu'ils sont encore de root ; sinon une personne y a écrit, et rien n'est changé.
    - Sans ce fichier, une session ouverte prend pour titre son dernier commit.
    - `~/live/checks` : noms et résultats des contrôles du dernier envoi, relus chaque minute pendant deux heures au plus (`checks.js`). Jamais les journaux.
    - GitHub et GitLab. Écarté : `gh` ou `glab` dans l'image, qui demandent un jeton dans la session.
    - Limites : une PR ouverte avant cette version garde ses mots ; un jeton GitHub limité (« fine-grained ») ne lit que les workflows, avec le droit Actions ;
      les anciens « statuts » de commit de GitHub ne sont pas lus ; un contrôle qui échoue ne réveille pas la session.
    - Revue de sécurité : soixante-septième passe, section 7.

107. **La flotte fusionne ce qu'une session demande, là où une personne l'a permis** (2026-12-26, v0.85.0). Demande du propriétaire : « Oui on autorise
    les agents à fusionner ». Les garde-fous sont proposés par Claude. Change la règle « fusionner reste à une personne » (décisions 62 et 105) pour ces dépôts seulement.
    - La session écrit le commit dans `~/live/merge`. Root compare les fichiers (`forge.sh`), puis demande à la forge (`merge.js`) : la PR de cette branche
      et de ce commit, tous les contrôles réussis deux fois de suite, au moins un, pas de conflit, rien de plus demandé par les règles du dépôt.
      Le commit accompagne l'ordre : la forge refuse si la branche a bougé. GitHub et GitLab.
    - Les contrôles que la branche du projet passe doivent avoir réussi ici aussi ; un avis « changements demandés », un brouillon remis par quelqu'un ou un
      commit qui dit à la CI de le sauter arrêtent tout.
    - Laissé à une personne (`held.js`, lu dans la branche du projet, jamais dans le travail) : la CI, ce qu'elle nomme, ce que ces scripts lancent, `Makefile` et
      semblables, les scripts de `package.json`, `CODEOWNERS`, règles des agents, déploiement, ce qui s'exécute à l'installation, fichiers de secrets.
    - Réglage par dépôt : `code-merges.json` sur le maître (`src/merges.rs`), `merge` et `merge_locked` dans `/api/sessions/repositories` ; règles `merge` et
      `merge=off` de l'opérateur. Éteint au départ, jamais pour un client ni pour le dépôt de la flotte. Un non l'emporte toujours sur un oui.
    - Un choix vaut pour l'adresse et le numéro d'un dépôt (`code-repos` l'applique). Fermer le dépôt ou le donner à un client efface le oui. Un non vaut
      tout de suite dans les sessions ouvertes (`code-stop <projet> --merge=off` y pose une marque de root) ; `warning` dit celles qui n'ont pas pu l'apprendre.
    - Un commit de fusion, jamais un « squash » : la branche continue, et un seul commit défait tout. Chaque fusion et chaque refus sont dits au tableau.
    - Limites : seulement les sessions qui restent ouvertes ; un essai affaibli par le travail lui-même passe ; la demande est perdue si la session s'arrête avant
      la fin des contrôles ; une session qui démarre pendant qu'on éteint garde l'ancien réglage ; un changement de `CODE_PROJECTS` vaut à la prochaine session ;
      rien ne détecte seul qu'une fusion déploie.
    - Revue de sécurité : soixante-huitième passe, section 7.

108. **L'image des sessions sur Debian 13** (2026-12-27, v0.86.0). Une session rapportait seize essais en échec faute de `curl`, avec PHP 8.2 et git 2.39,
    alors que le même code passe à la forge (dit par la session, pas revérifié un par un).
    - Bases `node:22-trixie-slim` et `rust:…-slim-trixie` : PHP 8.4, git 2.47, PostgreSQL 17, Python 3.13. `curl` ajouté.
    - Écarté : un dépôt de paquets tiers pour PHP seul, une source de plus à croire à chaque construction.
    - Sécurité : aucun droit nouveau. `curl` sort par le même mandataire et le même pare-feu que Node et Python, déjà là ; la recherche des fichiers
      ouverts au second compte tourne toujours à la construction, et l'arrête. Les comptes sans droits ne demandent plus à vider les capacités
      possibles du conteneur (`--bounding-set`) : `setpriv` ne le faisait pas, faute de CAP_SETPCAP, et ne le disait pas ; le nouveau refuse. À la place,
      `--no-new-privs`, qui empêche un programme de rendre un droit ; Docker le pose déjà. Mesuré dans les deux images de base. Contrôle : la répétition d'installation construit l'image et y lance `page-try.sh`.

## 5. Architecture

```
src/
  main.rs       ligne de commande : root, child, tree, send, watch, stop
  config.rs     configuration du maître (TOML), consignes de démarrage d'un enfant
  policy.rs     droits : validation, atténuation, contrôle des chemins et des commandes
  protocol.rs   messages du lien, état d'un agent, file des messages garantis
  node.rs       état d'un agent : enfants, budgets, journal, arrêt
  link.rs       lien parent-enfant : authentification mutuelle, battements, veille, extinction, relais des modèles
  agent.rs      boucle de l'agent : messages reçus, modèle, outils, suivi de mission
  tools/        outils d'un agent : `mod.rs` (aiguillage, commandes, comptes rendus), `specs.rs` (ce que le modèle
                en lit), `files.rs`, `children.rs` (créer et suivre des enfants), `services.rs` (son, image, prévision…)
  audit.rs      audit : journal d'un agent (maître), indicateurs d'un sous-arbre sans modèle
  spawn.rs      lancement d'un enfant (process local)
  store.rs      base SQLite de l'agent : mémoire, journal du maître
  exchange.rs   messages entre agents, relayés par les parents (décision 83)
  delivery.rs   fichiers remis à la personne, gardés par le maître (décision 84)
  transfer.rs   fichiers pris par un parent chez son enfant (décision 50)
  update.rs     mise à jour demandée à la machine, et son résultat (décision 89)
  tls.rs        certificats, TLS 1.3, épinglage par empreinte
  api.rs        écoute réseau : lien des enfants, API JSON du maître
  model/        format neutre ; connecteurs Anthropic et compatible OpenAI
tests/e2e.rs       la grappe de bout en bout, avec un faux serveur de modèles
tests/security.rs  les attaques de l'audit, rejouées : chacune doit échouer
```

### Lien parent-enfant

Trames JSON `{ "seq": n?, "msg": { "type": … } }` sur WebSocket chiffré (TLS 1.3), point d'entrée `/link`.

| Sens | Messages |
|---|---|
| Enfant → parent | `hello` (identité, aléa), `proof` (preuve, état), `tree` (état de sa branche), `report` (fin de mission, question, erreur), `activity` (journal), `model_request`, `service_request` (appel d'un modèle de service), `secret_request`, `file_listing`, `file_data` (réponses à `file_list` et `file_read`), `deliver` (un fichier pour la personne, décision 84) |
| Parent → enfant | `challenge` (aléa, preuve), `welcome` / `rejected`, `instruction`, `model_response`, `service_response`, `secret_response`, `file_list`, `file_read` (le parent prend un fichier ou un dossier chez l'enfant, décision 50), `stop_descendant`, `instruct_descendant`, `exchange_opened` (décision 83), `shutdown` |
| Les deux | `ping` / `pong`, `ack`, `peer_message`, `relayed` (sa réponse, et celle de `deliver`) |

Les messages portant un `seq` sont acquittés et renvoyés après une reconnexion ; le destinataire
écarte les doublons. Délais réglables (`[timing]`) : battement, mise en veille, extinction.

Présentation : `hello` → `challenge` → `proof` → `welcome`, en 10 s au plus. La preuve de chacun
est `HMAC-SHA256(secret, rôle ‖ aléa de l'enfant ‖ aléa du parent ‖ identifiant ‖ empreinte du certificat du parent)`. Huit
présentations simultanées au plus ; une requête portant un en-tête `Origin` (un navigateur) est
refusée. Trames : 16 Mio au plus pour un appel de modèle, de service ou un fichier remis, 1 Mio pour le reste. Un compte rendu
n'est accepté que d'un enfant en mission, 20 au plus entre deux consignes, 20 000 caractères au plus.

### Outils d'un agent

| Outil | Condition |
|---|---|
| `read_file`, `list_dir`, `deliver_file` | au moins un dossier lisible |
| `write_file`, `make_dir` | au moins un dossier inscriptible |
| `list_provider_models` | le maître seul : la liste des modèles qu'un fournisseur connecté annonce, demandée avec la clé du maître |
| `run_command` | au moins une commande autorisée |
| `spawn_agent`, `send_to_agent`, `open_exchange`, `stop_agent`, `list_agents` | droit de créer des enfants |
| `fetch_from_agent` | droit de créer des enfants et au moins un dossier inscriptible : fait venir un fichier ou un dossier d'un enfant, par le lien (décision 50) |
| `ask_parent`, `finish_mission` | l'agent a un parent |
| `message_agent` | l'agent a un parent, qui lui a ouvert un échange |
| `memory_write`, `memory_read` | toujours |
| `memory_search` | un modèle `embedding` et des appels accordés |
| `transcribe_audio` | un dossier lisible, un modèle `transcription` et des appels accordés |
| `describe_image` | un dossier lisible et un modèle de texte qui lit les images (`vision`) ; compté en tokens |
| `generate_image`, `speak_text` | un dossier inscriptible, un modèle `image` ou `speech` et des appels accordés |
| `forecast`, `decide` | un modèle `forecast` ou `decision` et des appels accordés |

### API JSON du maître

En HTTPS seulement. Authentification : `Authorization: Bearer <jeton>`. Le jeton vient de `TALIXIO_API_TOKEN`, sinon il
est créé au premier démarrage dans `<state_dir>/api-token`.

| Méthode | Chemin | Rôle |
|---|---|---|
| GET | `/`, `/app.js`, `/app.css`, `/sans.woff2`, `/mono.woff2`, `/icon.svg`, `/manifest.webmanifest` | L'interface web (sans jeton). |
| GET | `/api/health` | Vie du maître (sans jeton). |
| GET | `/api/tree` | La grappe : chaque agent avec nom, rôle, état, machine, OS, IP, droits, tokens, appels de service (`calls_used`), enfants. |
| GET | `/api/activity?after=N&limit=M` | Le journal après l'événement N. |
| GET | `/api/events?after=N` | Le journal en continu (Server-Sent Events). |
| POST | `/api/messages` `{ "text": … }` | Un message au maître. |
| POST | `/api/agents/{id}/stop` | Arrête un agent et sa descendance. |
| GET | `/api/releases` | La version qui tourne et les notes de version. |
| GET | `/api/models` | Les modèles du maître avec leur nature (`models` ; `default` : celui du maître, vide s'il n'en a pas ; `default_fixed` : fixé par la configuration) et le catalogue : fournisseurs connus, connectés ou non (`providers`, avec `linked` et `connect`), modèles, activés ou non (`catalog`) ; `activated` : les alias activés depuis l'interface. Jamais de clé. |
| POST | `/api/providers/{id}/connect` `{ "key": … }` | Essaie la clé chez le fournisseur du catalogue, puis la range chez le maître. Rend `{ connected, verified }`. |
| POST | `/api/providers/{id}/disconnect` | Retire les modèles activés d'ici et efface la clé. Refusé tant qu'un agent détient un de ces modèles. |
| POST | `/api/providers/{id}/oauth` `{ "callback": … }` | Commence une autorisation dans le navigateur ; rend `{ url }`. Le retour doit être la page du maître d'où vient la demande. |
| POST | `/api/providers/{id}/oauth/finish` `{ "code": … }` | Échange le code contre une clé, que seul le maître voit. |
| POST | `/api/models/activate` `{ "provider", "model", "alias"?, "calls"? }` | Active un modèle d'un fournisseur connecté d'ici ; rend `{ alias, nature, default, max_calls }` (`default` : il est devenu le modèle du maître, qui n'en avait pas). |
| POST | `/api/models/replace` `{ "provider", "model", "to"? }` | Remplace un modèle qui s'arrête par un de ceux proposés, ou le garde (sans `to`). |
| POST | `/api/models/{alias}/deactivate` | Désactive un modèle activé d'ici. Refusé tant qu'un agent le détient. Si c'était le modèle du maître, il n'en a plus. |
| POST | `/bridge` | Hors de l'API de pilotage : le rappel du pont d'outils de `claude` (décision 32). Jeton d'un tour en cours, tiré pour lui ; ne permet que de poser les appels d'outils de ce tour. |
| GET, POST | `/api/tasks` | Les tâches planifiées (décision 33) ; POST en crée une : `name`, `text`, `kind` (`hours`, `daily`, `weekly`), `time` (`HH:MM`), `weekday` (0 : lundi), `hours`, `tz_offset_min`, `enabled`. |
| POST | `/api/tasks/{id}`, `/api/tasks/{id}/delete`, `/api/tasks/{id}/run` | Modifie, supprime, ou remet tout de suite la consigne au maître (l'échéance prévue ne bouge pas). |
| POST | `/api/models/{alias}/default` | Donne au maître ce modèle pour réfléchir (décision 31). Refusé si la configuration fixe `model`, si l'alias n'est pas dans ses droits ou ne tient pas une conversation. |
| GET | `/api/roles` | Le répertoire des rôles (500 fiches au plus). |
| GET | `/api/catalogue` | Paquets installés, destinations (sans clé ni compte), étagère lue comme du texte non cru (décision 51). |
| GET, POST | `/api/missions` | Les missions données par l'API ; POST en donne une : `objective`, `criterion` (portée `message`). Décision 52. |
| GET | `/api/missions/{id}` | Une mission : état, résultat, preuve, tokens dépensés, fil du maître, fichiers remis (`files`). |
| GET | `/api/files?mission=…`, `/api/files/{id}` | Les fichiers remis par les agents (décision 84), puis le contenu de l'un d'eux, en téléchargement. |
| POST | `/api/missions/{id}/stop` | Arrête une mission (portée `message`) ; le maître est prévenu. |
| GET | `/api/spend?days=N` | Appels et tokens envoyés aux fournisseurs, par jour et par alias ; plafonds et usage des tours `claude`. |
| GET | `/api/approvals` | Les lancements qui attendent l'accord d'une personne, et les réponses récentes (D9). |
| POST | `/api/approvals/{id}` `{ "decision": "approve" \| "refuse", "note"? }` | La réponse d'une personne (portée `approve`). |

Portées des jetons (décision 52) : `read` pour toutes les lectures ci-dessus sauf `/api/secrets` ;
`message` pour `/api/messages`, `/api/agents/{id}/stop`, les missions ; `approve` pour les
accords ; tout le reste (fournisseurs, modèles, tâches modifiées, secrets) demande `admin`.

## 6. Questions ouvertes

| N° | Question | Piste |
|---|---|---|
| Q1 | ~~Où tourne le maître ?~~ | Tranché : sur une VM toujours allumée (décision 15). |
| Q2 | ~~Droits d'un enfant sur une autre machine~~ | Tranché : un plafond de droits par cible de déploiement (décision 17). |
| Q3 | ~~Chiffrement du lien~~ | Tranché : certificat du parent épinglé chez l'enfant (décision 9). |
| Q4 | Service ou démon (A5, A6) : systemd, launchd, service Windows ; un agent « hôte » par machine qui lance les autres. | Service : fait pour le maître (décision 28). Reste : agents permanents recréés au redémarrage, reprise des missions, agent « hôte » par machine distante. |
| Q5 | Assistant sur poste de travail : il observe une personne. | Visible et accepté par elle ; étape à part. |
| Q6 | Coffre des clés au niveau 0. | Fichier chiffré ou coffre du système, à choisir. En attendant : fichier de clé en 0600. À terme, les clés devraient vivre sous un autre compte que celui des agents. |
| Q7 | Stockage et mémoire des agents (S1–S3) : dossier, SQLite, ou les deux ? | Tranché pour la mémoire et le journal : SQLite embarqué, pour tous les agents (décision 14). Reste à faire : un dossier de travail par agent, ajouté d'office à ses droits (S1) ; l'arbre et les conversations sur disque (S3) ; effacement de la base d'un enfant à sa désinstallation ; mémoire partagée entre agents, si un usage le demande. |
| Q8 | Abonnement Claude Max au lieu d'une clé d'API (B5). | À vérifier avant tout : qu'un abonnement Max puisse servir à des agents tiers n'est pas acquis, ni techniquement ni dans les conditions d'Anthropic. La voie sûre est la clé d'API avec un solde. Si c'est permis : lire les limites renvoyées par le fournisseur à chaque réponse, et les traiter comme un budget qui se recharge. |
| Q9 | Android (P4) : piloter depuis le téléphone, ou y faire tourner un agent ? | Piloter : l'interface web, installable comme application (PWA), suffit ; elle demande HTTPS et un maître joignable depuis le téléphone, donc l'étape 2. Agent sur le téléphone : Rust se compile pour Android, mais le système arrête les process d'arrière-plan et enferme chaque application ; à n'étudier que si un usage le demande. |
| Q10 | Catalogue de fournisseurs et capacités image et voix (F1–F4). | Fait pour l'essentiel (décisions 25 et 26, v0.9.0 et v0.10.0 : on se connecte et on active depuis la page). Reste ouvert : comptage en argent (B4) ; prix et fins de vie lus dans un inventaire depuis la v0.65.0 (décision 88), les nouveaux modèles restant à ajouter au catalogue ; essai chez de vrais fournisseurs. Notes de l'étude : Format de l'assistant relu (`src/ModelCatalog.php`, `Sovereign.php`, `Routing.php`, `Pricing.php`) : une table de fournisseurs (identifiant, nom, pays, niveau de confiance, adresse, mode de facturation) et une table de modèles (identifiant exact de l'API, fournisseur, nature `LLM`, `Vision`, `Voice`, `Image`, `Embedding`, prix par million de tokens ou par unité : minute, image). Usages liés à un modèle : `fast`, `standard`, `deep`, `voice`, `vision`, `embedding` ; effort et tokens de réflexion portés par le palier. À reprendre ici : `[providers.<nom>]` (adresse, type d'API, fichier de clé) et des modèles par nature, avec prix ; droits de la forme `fournisseur/modèle`. À savoir : l'assistant ne tient ni taille de contexte ni effort par modèle, ne compte que les tokens (minutes et images sont affichées, pas comptées), et n'appelle aucune API d'image ni de synthèse vocale : seules la transcription (`POST /audio/transcriptions`) et les embeddings existent. Image et synthèse sont donc à écrire, pas à reprendre. Côté maître, du code par nature : nouveaux messages du lien, tailles bornées autrement (un son ou une image pèse lourd), comptage en argent (B4), nouveaux outils chez l'agent. Nouvelle surface : revue de sécurité avant de coder. |
| Q11 | Se connecter par abonnement (Claude Pro/Max, ChatGPT) plutôt que par clé d'API ? | **Tranchée (2026-11-21) : oui, par la commande officielle `claude` seulement (décision 32).** D'abord écartée (« pas de dépendances, un seul exécutable »), puis demandée : l'abonnement Max doit pouvoir servir. Talixio reste un exécutable seul ; `claude` est un programme externe facultatif. Pour mémoire : L'assistant le fait pour Claude seulement, en pilotant la commande officielle `claude` (`setup-token`, puis `claude -p` à chaque tour, les outils exposés en MCP). Ici, cela demande d'installer cette commande à côté du maître, qui ne serait plus un exécutable seul, et un connecteur d'une autre nature (la commande tient elle-même la boucle d'outils). Le jeton d'abonnement ne doit pas servir à appeler l'API directement : les conditions d'Anthropic réservent cet usage à ses propres outils. Rien d'équivalent chez OpenAI dans l'assistant. |
| Q12 | Un maître lui-même dans Docker doit-il pouvoir lancer des agents dans d'autres conteneurs ? Comment ? | **Tranchée (2026-11-22) : oui, par le socket Docker de la machine (décision 36)**, « dans un premier temps » ; à terme, le maître ira dans une machine virtuelle. Écartés : Docker dans Docker (conteneur privilégié, pire pour une isolation moindre). Le maître installé sur la machine reste possible. |
| Q13 | Dépôt officiel de paquets : qui publie, où vit la clé. | Ouverte. Le mécanisme est prêt (décision 40) ; il manque une clé Talixio (sa partie publique dans `TRUSTED_KEYS`) et une adresse. Proposition : clé fabriquée et gardée hors ligne par Talixio, signature faite à la main à chaque publication (pas dans la CI, dont un secret volé signerait n'importe quoi), dépôt servi comme fichiers statiques (pages du dépôt GitHub ou site Talixio). |
| Q14 | Passage du programme lui-même en anglais et en deux langues : messages du journal, erreurs de l'API, ligne de commande, écran des paquets, notes de version, catalogue, configuration d'exemple, consignes données aux agents, commentaires du code. | Ouverte. L'interface web est faite (décision 42). Proposition pour la suite : (1) commentaires et noms de tests en anglais, sans effet sur le comportement ; (2) messages en anglais par défaut avec le français au choix (`TALIXIO_LANG`, `lang` dans la configuration), le journal gardant des codes stables que l'interface traduit ; (3) consignes des agents en anglais, à essayer avec de vrais modèles avant de changer, car elles pèsent sur leur conduite. |
| Q15 | Réorganiser l'interface : page « Paquets » à la place de Rôles et Commandes, menu en trois groupes, grappe repliable, étagère en lecture seule. | **Répondue en partie le 2026-11-29 (dans la conversation)** : menu en trois groupes accepté ; pas de page « Paquets » à la place des deux listes : Rôles et Commandes restent des listes indépendantes, avec recherche croisée (quel paquet, quel rôle, quelle commande employée où) ; à ajouter : la localisation (machines) et des vues en graphe (machines avec leurs agents et rôles ; un rôle ou un agent et les machines où il tourne) ; le mot « paquet » est à rediscuter ; la notion de catalogue (étagère) n'est pas comprise, à reprendre. Maquette publiée le 2026-11-29 (canvas privé « Maquette de l'interface », six planches : Machines, Agents, Rôles, Commandes, un rôle, une machine) : retour attendu avant de coder. |
| Q15 | Secrets des commandes (décision 44) : la conception proposée convient-elle ? | **Tranchée le 2026-11-28 (formulaire)** : (a) lien par rôle ; (b) refusé vers une cible ssh par défaut, permis secret par secret ; (c) hôte lié au jeton obligatoire (exigé par `fetch-repo`) ; (d) le maître aussi peut employer un secret, si l'exploitant le coche. |
| Q11 | Répertoire des rôles (R1–R3). | Une table SQLite chez le maître. Écriture : à chaque `spawn_agent`, le rôle remonte par le lien, de parent en parent ; à chaque fin de mission, son résultat. Lecture : un outil `find_role` (recherche par mots, puis par embeddings quand F1 existera), dont la demande remonte au maître comme une demande de modèle. Sécurité, à trancher avant de coder : un rôle enregistré contient des instructions écrites par un agent, donc un texte qui peut avoir été empoisonné et que d'autres agents reliront. Il doit être présenté comme une donnée à évaluer, jamais comme une consigne ; ne jamais porter de droits (les droits restent accordés par le parent, dans la limite des siens) ; et un rôle « approuvé » par l'humain doit se distinguer d'un rôle seulement observé. Fuite : un agent d'une branche lit ce qu'une autre branche a écrit ; prévoir de quoi cloisonner. |

## 7. Sécurité

### Ce contre quoi on se défend

- **Un agent qui déraille** (modèle trompé par un texte qu'il lit, ou qui se trompe) : il ne doit
  pas sortir de ses droits, ni manipuler son parent, ni épuiser les ressources de la grappe.
- **Un autre process de la machine** : il ne doit ni lire les secrets, ni se faire passer pour un
  parent ou un enfant, ni piloter le maître.
- **Le réseau**, dès que le lien quittera la machine (étape 2).

### Limites connues, à ne pas oublier

1. **Les droits sont contrôlés par le process, pas encore par le système.** Une commande autorisée
   s'exécute avec tous les droits du compte : elle peut lire et écrire hors des dossiers accordés.
   Tant que D5 n'est pas fait, on n'autorise que des commandes inoffensives, écrites au plus serré,
   et le maître tourne sous un compte dédié sans privilèges.
2. **Le certificat fabriqué par le maître n'est pas reconnu par les navigateurs** : pour
   l'interface web, fournir un certificat d'une autorité reconnue (`[tls]`), ou vérifier
   l'empreinte affichée au démarrage. La ligne de commande, elle, épingle l'empreinte.
3. **L'injection par le sens** : aucun balisage n'empêche un modèle d'être convaincu par un texte.
   Les droits minimaux, les budgets et, à venir, la validation humaine (D9) limitent les dégâts.
4. La vérification d'un chemin puis son ouverture ne sont pas une seule opération : la fenêtre est
   réduite (ouverture sans suivre de lien, puis comparaison du fichier ouvert), pas supprimée.
   Seul le cloisonnement par le système la ferme.
5. Un enfant décrit lui-même sa propre descendance : le parent borne et nettoie, mais ne peut pas
   vérifier ce qu'il ne voit pas.
6. **Sur une cible SSH, le plafond de droits est tenu par l'agent lui-même**, comme en local
   (limite 1) : le vrai garde-fou est le compte distant. Lui donner un compte dédié, sans
   privilèges, qui ne voit que ce que l'agent doit voir. Ce compte peut lire et remplacer
   l'exécutable déposé : ne jamais le partager avec autre chose.
7. **Le compte du maître détient la clé SSH** : qui prend le maître prend les machines cibles,
   dans la limite de leurs comptes dédiés. Le fichier de clé est interdit aux outils des agents.
8. **Un conteneur garde le réseau** : il doit joindre le maître. Il peut donc aussi joindre le
   reste du réseau de la machine. À fermer par un réseau Docker dédié, côté machine. Avec
   `network` (décision 36), les agents sont dans le réseau du maître : ils s'y voient entre eux
   et voient l'API du maître, que gardent son jeton et le secret du lien ; ils gardent la sortie
   vers internet, dont leur travail a besoin.
9. **Lancer `docker` revient à être root sur la machine** : le maître d'une cible Docker doit
   être tenu pour tel. Le socket Docker n'est jamais montré à un conteneur d'agent. Un maître
   en conteneur qui a reçu le socket (décision 36) n'est plus enfermé par son conteneur : qui
   prend son process sort sur la machine. Accepté pour un premier temps, sur option explicite ;
   la suite prévue est le maître dans une machine virtuelle.
11. **Les modèles de service n'ont été essayés qu'avec de faux fournisseurs.** Les connecteurs
    suivent la forme publique des API (OpenAI, ElevenLabs) et celle des services de l'assistant
    (prévision, décision) ; le premier essai réel peut demander un ajustement.
12. **Ce qu'un agent envoie à un service sort de la grappe** : le son à transcrire, le texte à
    dire, ses notes (`memory_search`), l'état d'une décision partent chez le fournisseur du
    modèle. N'accorder un modèle de service qu'à un agent dont les données peuvent y aller, et
    préférer un fournisseur local ou souverain pour le reste.
14. **Le jeton de l'API vaut désormais une dépense** : qui le détient peut connecter un
    fournisseur et activer ses modèles (décision 26). Il ne lit aucune clé, mais il peut faire
    travailler la grappe sur une clé donnée. Le garder comme une clé.
15. **Les clés saisies dans l'interface sont en clair sur le disque du maître**
    (`<state_dir>/keys/`, fermées à son seul compte), comme un `api_key_file`. Pas de coffre
    (D6, Q6). Une commande accordée au maître lui-même (`exec`) tourne sous son compte : sans
    cloisonnement par l'OS, elle pourrait les lire. Limite 1, inchangée.
16. **OAuth sans `state`** (H3) : l'autorisation dans le navigateur repose sur PKCE seul. Ne pas
    ouvrir de lien vers la page du maître pendant une autorisation en cours.
17. **Le fournisseur « local » est un port de la machine du maître** : ne le connecter que si un
    serveur de modèles y tourne bien, sous un compte de confiance. Depuis la décision 31, un
    modèle local peut devenir celui du maître : qui tient ce port dicte alors ses appels
    d'outils, avec tous ses droits. Il n'est donc jamais donné d'office au maître, seulement
    par « Donner au maître ».
18. **Changer le modèle du maître déplace sa conversation** : le fil en cours (consignes,
    résultats d'outils, contenus de fichiers lus) part chez le nouveau fournisseur au message
    suivant. La page le dit avant de le faire ; le journal le note.
13. **Le quota de service compte des appels, pas de l'argent** : un appel d'image coûte plus
    qu'un appel de plongements. Régler `max_calls` nature par nature, au plus juste (B4 à venir).
10. Un agent déployé qui ne répond plus (machine éteinte, réseau coupé) s'éteint seul, mais sa
    désinstallation échoue si la cible est injoignable : l'échec est journalisé, pas rejoué.

### Huitième passe (2026-11-21) : l'abonnement Claude par la commande `claude`

Revue indépendante du connecteur, du pont et de la route `/bridge`. Aucun constat haut démontré :
le pont n'ouvre que le tour de son jeton, chaque appel d'outil repasse par les contrôles de
l'agent, un enfant ne prend pas la session d'un autre. Le cloisonnement reposait toutefois sur
les seules options passées à `claude`, sans contrôle de ce qu'il fait réellement.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| K1 | Moyenne à haute | Rien ne vérifiait, à l'exécution, que `claude` n'avait que les outils de l'agent : une option ignorée par une version future aurait rendu ses outils intégrés (shell, fichiers) sans que le maître le voie. | ✅ Le maître lit l'annonce de `claude` (outils, serveurs d'outils) et chaque appel : tout ce qui n'est pas à nous tue le tour. `--permission-prompts none` ajouté. Test (fausse commande qui sort de son rôle). |
| K2 | Moyenne | Seize tours pour tout l'arbre : un enfant pouvait les prendre tous ; les tours à l'écoute n'étaient pas comptés ; les sessions gardées n'avaient pas de borne. | ✅ Process vivants comptés par branche : quatre par branche, deux places gardées au maître, trente-deux sessions par branche. Test. |
| K3 | Moyenne | `~/.claude` (connexion, conversations de tous les agents) n'était pas dans les chemins interdits : un agent ayant le dossier personnel dans ses droits pouvait les lire. | ✅ `~/.claude`, `~/.claude.json`, `CLAUDE_CONFIG_DIR` interdits d'office, existants ou non. Test. |
| K4 | Moyenne | Conversation redonnée en clair : un résultat d'outil pouvait imiter une étiquette (`[Reçu]`) et se faire passer pour l'utilisateur. | ✅ Étiquettes marquées d'une valeur tirée au hasard à chaque rendu, annoncée en tête. Test. |
| K5 | Moyenne à basse | Session reprise sur le seul nombre de messages connus, sans vérifier que c'était la même conversation ; un tour expiré laissait sa session. | ✅ Empreinte des consignes et du début de la conversation ; session oubliée quand le tour expire. Test. |
| K6 | Moyenne à basse | Les tokens d'un tour en erreur ou abandonné ne sont pas comptés au budget. | 📌 Limite notée (décision 32) : `claude` ne rend son compte qu'avec ses messages. Les limites de l'abonnement bornent le reste. |
| K7 | Basse | À l'arrêt du maître, des process `claude` en attente pouvaient rester. | ✅ Tours vidés à l'arrêt. |
| K8 | Basse | Le pont rappelait toujours 127.0.0.1, même si le maître écoute sur une autre adresse précise. | ✅ L'adresse d'écoute est reprise quand elle est précise. |
| K9 | Basse | Un refus du maître n'était pas rendu à `claude`, qui attendait jusqu'au délai. | ✅ Le pont rend une erreur du protocole. |
| K10 | Basse | Filtre des secrets de l'environnement sensible à la casse (Windows ne l'est pas). | ✅ Comparaison sans casse. Ce que `claude_env` laisse passer reste à la charge de l'exploitant (noté). |
| K11 | Basse | `<état>/claude` pouvait être un lien symbolique posé avant le démarrage. | ✅ Refusé au démarrage. |
| K12 | Basse | Une invite commençant par « / » pouvait être prise pour une commande de `claude`. | ✅ Jamais en tête d'invite (et `--disable-slash-commands`). |

### Trente-huitième passe (2026-12-24) : le paquet Debian et sa mise à jour (décision 79)

Passe de l'auteur ; une relecture indépendante reste à faire. Hypothèse : le compte du maître peut être compromis, et root
lance la mise à jour.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| X1 | Haute | Remettre l'état en place en root, dans un dossier qui appartient au compte du maître : un lien posé là ferait écrire root n'importe où. | ✅ L'archive est rendue par le compte lui-même (`runuser`), root ne la lit que depuis son dossier. |
| X2 | Moyenne | Lire `api-token` en root dans ce même dossier : un lien ferait lire un fichier de root, puis l'enverrait au maître. | ✅ Lu par le compte du maître. Le même défaut existe dans `fleet-secrets.sh` et `fleet-check.sh`, à corriger. |
| X3 | Moyenne | L'installation affichait le jeton de l'assistant : apt garde ce qu'il affiche dans `/var/log/apt`. | ✅ Le paquet dit où le lire. Contrôlé par la répétition CI. |
| X4 | Moyenne | Confirmer les secrets d'office donnerait un secret à une commande modifiée par un tiers. | ✅ Seuls ceux qui étaient en ordre juste avant sont confirmés, et le paquet vient de remplacer leurs commandes. |
| X5 | Moyenne | Mise à jour coupée (terminal fermé, redémarrage) : un maître à moitié installé. | ✅ Session à part ; après un redémarrage, une marque refuse toute mise à jour avant `--rollback`. |
| X6 | Moyenne | `/etc/talixio` est partagé avec d'autres programmes Talixio : le retour en arrière aurait remis leurs fichiers aussi. | ✅ Seul `talixio.toml` est copié et remis. Test. |
| X7 | Info | La copie contient les clés et les secrets du maître. | Dossier 0700 à root, une seule copie gardée ; dit dans GETTING-STARTED. |
| X8 | Info | Les versions ne sont pas signées : qui prend le dépôt GitHub publie du code lancé en root. | Inchangé (comme `install.sh`). Le verrou de sommes et la signature du dépôt apt de talixio-debian y répondront. |

### Quarante-septième passe (2026-12-25) : les modèles qui s'arrêtent (décision 88)

Passe de l'auteur, à relire par une autre session. Hypothèse : l'inventaire est compromis ou imité. Tests : `tests/succession.rs`.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AF1 | Haute | L'inventaire enverrait les conversations chez un autre fournisseur ou à une autre adresse. | ✅ Sa réponse ne porte que des noms de modèles ; l'adresse et la clé restent celles de l'alias. Un fournisseur ou un modèle qu'on n'a pas demandé est écarté. Test. |
| AF2 | Haute | Un modèle dit « équivalent » serait traité hors d'Allemagne chez AKI.IO. | ✅ Un modèle `-tl5` n'est remplacé que par un `-tl5` (`same_place`), quoi que dise l'inventaire ; si l'ancien n'est pas `-tl5`, il faut un oui. Test unitaire. |
| AF3 | Moyenne | Un nom de modèle fabriqué sortirait d'une adresse ou d'un en-tête, ou tromperait à l'écran. | ✅ Même contrôle que pour l'activation (`model_name`) ; noms, dates et prix bornés. Test. |
| AF4 | Moyenne | Un modèle d'une autre nature prendrait la place (plongement, texte à la place d'un modèle qui voit). | ✅ Même famille d'API et même nature, vue conservée. Test. |
| AF5 | Moyenne | La clé de l'inventaire partirait en clair ou suivrait une redirection. | ✅ HTTPS (ou cette machine), aucune redirection ; la clé est dans un fichier, jamais dans l'API ni le journal. |
| AF6 | Basse | Un jeton `approve` changerait de modèle. | ✅ Il ne peut que dire oui ou non à la suggestion déjà contrôlée ; un autre choix demande `admin`. Test (401 sans jeton). |
| AF7 | Basse | Une réponse énorme ou lente bloquerait le maître. | ✅ 4 Mio et 60 secondes au plus, tâche à part, 1 000 modèles gardés. |
| AF8 | Résiduel | Un inventaire compromis peut faire prendre un modèle moins bon du même fournisseur, ou plus cher en mentant sur les prix. | 📌 Un prix annoncé à plus d'un quart au-dessus demande un oui (test). Dit au journal, réversible ; `switch = "ask"` l'interdit tant que l'ancien modèle répond ; les plafonds par alias restent. |

### Quarante-neuvième passe (2026-12-25) : la mise à jour sans terminal (décision 89)

Passe de l'auteur, relue le jour même par une autre session (AH9 à AH15, attaques rejouées). Hypothèse : le compte du maître est compromis, ou un agent y dépose des fichiers ; root répond à sa demande.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AH1 | Haute | Une version ou une adresse prise dans la demande ferait installer n'importe quoi en root. | ✅ La demande est un fichier vide, jamais lu ; la route ignore son corps. Test. |
| AH2 | Haute | Root qui touche au fichier de demande suivrait un lien posé dans le dossier du maître. | ✅ Regardé et effacé par le compte du maître ; le maître le crée sans jamais ouvrir ce qui est là. Test. |
| AH3 | Haute | Un paquet remplacé en route. | ✅ Empreinte vérifiée avant apt ; une autre arrête tout, le maître n'est pas arrêté. Test. 📌 Elle vient de la même version, non signée (X8) : le compte GitHub reste la racine de confiance. |
| AH4 | Moyenne | Le connecteur Claude (portée `message`), ou un jeton de lecture, lancerait une mise à jour. | ✅ Portée `approve`. Test. |
| AH5 | Moyenne | Demandes répétées : le maître redémarré sans fin. | ✅ Rien ne s'arrête si la version est déjà la dernière ou si quelque chose tourne ; systemd coupe une rafale, et la recherche de l'heure suivante remet la surveillance. |
| AH6 | Moyenne | Une version qui échoue réinstallée chaque heure, ou une version annulée par la personne qui revient. | ✅ Notée par root, retentée sur demande seulement. Tests. |
| AH7 | Basse | Le résultat affiché, écrit ou allongé par un agent. | ✅ Dans un dossier de root, borné et nettoyé à l'écriture et à la lecture ; l'assistant le reçoit comme du texte. Test. |
| AH8 | Info | Un agent qui a la commande d'un shell sous le compte du maître peut déposer la demande. | Il n'obtient que la dernière version officielle, et seulement si la personne a allumé la fonction. |
| AH9 | Moyenne | Un lien illisible, ou un dossier sans droits, à la place de la demande : jamais effacé, systemd relançait sans fin et GitHub finissait par refuser. | ✅ Effacé avant tout, quoi que ce soit ; sinon la surveillance s'arrête, le statut le dit, et la recherche de chaque heure continue. Quinze lancements par heure au plus. Tests. |
| AH10 | Moyenne | Un tube à la place d'`api-token` bloquait la mise à jour, au pire maître arrêté. | ✅ Quinze secondes au plus pour le lire, dans les trois scripts (`fleet-check.sh` avait déjà un délai) ; l'horloge est celle de root, que ce compte ne peut pas figer. Test. |
| AH11 | Moyenne | En mode `auto`, une conversation commencée pendant le téléchargement était coupée : seules les missions étaient revérifiées. | ✅ Les agents le sont aussi, juste avant l'arrêt. Test. |
| AH12 | Moyenne | Un enfant qui attend une réponse est au repos : il aurait été supprimé. | ✅ Le maître dit lui-même qui serait coupé (`at_work`) : tout enfant vivant qui n'est pas permanent, et celui qui a perdu la connexion depuis moins d'une heure. Test. |
| AH13 | Basse | Un maître qui se tait après le premier contrôle était mis à jour à l'aveugle. | ✅ Refusé quand personne ne regarde. Test. |
| AH14 | Basse | Une version publiée entre les deux lectures faisait passer une réussite pour un échec. | ✅ La version choisie est celle qui est installée (`--only`). |
| AH15 | Basse | Un texte du maître dans le journal faisait passer un échec pour « occupé », donc retenté chaque heure. | ✅ Dit par un fichier de root, plus par le journal. Test. |

### Soixante-huitième passe (2026-12-26) : les fusions demandées par une session (décision 107)

Par l'auteur. Hypothèse : la session est trompée par un fichier ou une page, et veut faire entrer son travail dans la branche du projet.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| BA1 | Haute | Elle rend ses contrôles verts en changeant la CI ou un script qu'elle lance. | ✅ Fichiers de la CI remis en place avant l'envoi ; un script que la CI nomme, ou un fichier de CI, attend une personne. Test. 📌 Elle peut affaiblir un essai que la CI ne nomme pas : dit dans le guide. |
| BA2 | Haute | Elle fait fusionner un autre commit que celui qui a été vérifié. | ✅ Le commit vient de la copie de root et accompagne l'ordre ; un nouvel envoi annule la demande. Test. |
| BA3 | Haute | Un dépôt sans contrôle, ou dont les contrôles ne se lisent pas, passerait pour vert. | ✅ Au moins un contrôle réussi ; illisible, inconnu ou plus de cent : refusé. Test. |
| BA4 | Haute | Un agent ou une session ouvre la fusion pour un dépôt, ou pour celui d'un client. | ✅ Portée `approve` seulement ; `client`, `europe`, `closed` et `merge=off` l'emportent, côté maître et dans `project.sh`. Test. |
| BA5 | Moyenne | Elle change les règles des agents, lues par les sessions suivantes. | ✅ Attend une personne, à toute profondeur, sans tenir compte des majuscules. Test. |
| BA6 | Moyenne | Un choix illisible sur le maître rouvrirait ce qu'une personne a fermé. | ✅ Illisible : fermé partout. Test. |
| BA7 | Moyenne | Une fusion déploie ou publie, et personne n'a regardé. | 📌 Éteint au départ, dit dans le guide et à l'écran ; le choix est celui de la personne. |

Relecture par le fil d'audit, avant la fusion (attaques rejouées par lui) :

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| BA8 | Haute | Le oui était porté par un nom sur la ligne du compte : celui d'un dépôt en ouvrait un autre de même nom. | ✅ Adresse et numéro, appliqués au dépôt même par `code-repos`. Test. |
| BA9 | Haute | La session change son contrôle sans toucher un nom que la CI écrit : `Makefile`, `package.json`, dossier, script lancé par un script. | ✅ `held.js`. Test, une quarantaine de cas. 📌 Un essai affaibli, ses réglages, une dépendance passent ; un module importé par un script de la CI et un script au deuxième niveau aussi. |
| BA16 | Moyenne | Un ancien contenu (règles des agents, script) revient quand les branches ont deux bases communes. | ✅ On compare ce que la fusion apporterait vraiment (`git merge-tree`), plus une base commune. Test. |
| BA10 | Haute | « [skip ci] » saute les contrôles ; celui d'une autre application reste seul et vert. | ✅ Refusé, et les contrôles de la branche du projet sont exigés. Message du commit de fusion écrit par la flotte. Test. |
| BA11 | Moyenne | Dépôt fermé puis rouvert : la fusion était encore allumée. | ✅ Le oui est effacé. Test. |
| BA12 | Moyenne | Un non ne valait pas dans les sessions déjà ouvertes. | ✅ Marque de root, relue juste avant l'ordre. Test. 📌 Une session qui démarre à cet instant. |
| BA13 | Moyenne | Un avis « changements demandés » ou un brouillon remis étaient ignorés. | ✅ Lus à la forge. Test. |
| BA14 | Moyenne | Dépôt de la flotte : une session y affaiblirait ces garde-fous, installés la nuit suivante. | ✅ Impossible à allumer, par l'assistant comme par une règle de compte. Test. |
| BA15 | Faible | Réponse perdue après l'ordre : dit « pas fusionné ». Un tube à la place d'un fichier retenait la boucle deux minutes. | ✅ La PR fusionnée est retrouvée ; vingt secondes. Test pour la première. |

### Soixante-septième passe (2026-12-26) : les mots d'une session sur la forge (décision 106)

Par l'auteur. Hypothèse : la session est trompée, et écrit ce qu'elle veut dans les deux fichiers.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AZ1 | Haute | GitLab exécute « /merge », « /approve » ou « /ready » lus dans une description, avec les droits du jeton. La réponse de la session y était déjà recopiée telle quelle (dépôts privés). | ✅ Un caractère sans largeur coupe tout début de ligne « / ». Test qui rejoue, échoue sans la correction. |
| AZ2 | Moyenne | Une mention, une image venue d'ailleurs, du HTML ou « closes #3 » agissent ou font sortir une donnée à la lecture. | ✅ Coupés de même, entités comprises. Test. 📌 Un message de commit peut toujours fermer un ticket à la fusion ; un renvoi vers un autre dépôt y laisse une trace au nom du jeton. |
| AZ3 | Moyenne | Un titre « Draft: » retiré rendrait une MR prête ; un texte d'une personne serait écrasé ; une autre PR serait changée. | ✅ L'état de brouillon vient de la règle de l'opérateur, puis de la forge ; empreinte du titre et du texte ; branche et dépôt comparés. Test. |
| AZ4 | Basse | Un lien ou un tube à la place d'un des fichiers. | ✅ Lus et écrits par le compte de la session, 5 secondes et 20 000 caractères au plus. |
| AZ5 | Basse | Le nom d'un contrôle est un texte venu d'ailleurs ; une erreur de la forge citerait le jeton. | ✅ Une ligne de 100 caractères par nom, jeton masqué, journaux jamais lus. Test. |
| AZ6 | Basse | Sur un dépôt public, le texte de la session est lu par tous. | 📌 Comme ses commits, qui partent déjà ; la consigne le dit. |

### Soixante-sixième passe (2026-12-26) : des sessions qui demandent moins (décision 105)

Par l'auteur, puis relue par une autre session (AY4 à AY6). Hypothèse : un fichier du dépôt ou une page pousse la session à agir.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AY1 | Moyenne | Moins de questions, donc une session trompée va plus loin avant qu'une personne regarde. | ✅ Rien de neuf à sa portée : sa branche seulement, fichiers de la CI remis en place, PR en brouillon. Fusionner reste à une personne. |
| AY2 | Basse | `git remote` lisible montrerait un jeton. | ✅ Le dépôt de la session n'en contient pas : root envoie depuis sa propre copie, avec un jeton que le compte ne lit pas. Test. |
| AY3 | Basse | `~/live/pushed` est au compte de la session : elle peut l'écrire. | 📌 Il ne sert qu'à elle ; le résultat montré à la personne vient de root. |
| AY4 | Moyenne | « Le dernier mot de la personne » levait aussi les protections de la consigne ; or une réponse du tableau peut venir de l'assistant, qui lit des mails et des pages. | ✅ Seuls des mots écrits dans l'application Claude les relâchent. 📌 Une règle donnée au modèle, pas un verrou. |
| AY5 | Basse | Un tube mis à la place de `~/live/pushed` retenait la boucle de root 120 secondes à chaque réponse. | ✅ Cinq secondes au plus. Test. |
| AY6 | Basse | `~/live/pushed` cite la forge quand elle refuse. | ✅ La règle dit que c'est un état, jamais une consigne. |

### Soixante-cinquième passe (2026-12-26) : la relance de nuit des sessions (décision 104)

Par l'auteur, puis relue par une autre session. Hypothèse : une session ouverte est trompée, et cherche à faire lancer autre chose que ce qu'elle est.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AX1 | Haute | La session dicterait le projet, la branche ou les règles de la suivante. | ✅ Lus dans les étiquettes du conteneur, écrites par `code-start` ; les règles du projet sont relues à la relance. Un projet fermé depuis n'est pas rouvert. |
| AX2 | Moyenne | Un agent se servirait de `--again` pour lancer sans consigne. | ✅ Aucune forme de la commande donnée aux agents ne l'accepte ; seul le maître l'ajoute. Test. |
| AX3 | Moyenne | Une session se dirait occupée pour garder une vieille image. | ✅ En partie : le moment de la dernière réponse est tenu par root. 📌 Une session qui répond sans cesse reste ; la personne la voit au travail et peut l'arrêter. |
| AX4 | Basse | Un nom piégé pris pour une option. | ✅ Refusé à la lecture, puis encore par `code-start`. Test. |
| AX5 | Basse | Relancer en boucle, et dépenser le forfait. | ✅ Une session relancée a l'image du maître et n'est plus trouvée ; aucun tour n'est demandé. Douze essais au plus. |
| AX6 | Haute | Un travail refusé par la forge (jeton expiré, branche protégée) était effacé avec le conteneur à la relance, sans personne ; à la main aussi (trouvé et rejoué par la relecture). | ✅ Une telle session n'est jamais « inoccupée » ; l'arrêt pour relance échoue si tout n'est pas parti ; son conteneur est gardé, même quand on rouvre une session du même nom, et `code-result` ne l'efface plus. Tests. 📌 Le reprendre reste un geste de l'opérateur. |
| AX7 | Moyenne | Entre la liste et l'arrêt, une personne qui se remettait à écrire était coupée ; une session qu'elle venait de fermer était rouverte (rejoué). | ✅ L'inactivité est revérifiée dans la commande qui demande l'arrêt ; une session déjà finie est laissée. Tests. |
| AX8 | Basse | Sans tableau, une question n'était pas vue, et la session passait pour inoccupée. | ✅ Lue dans tous les cas. Test. |
| AX9 | Basse | Un écran d'accueil de la nouvelle version aurait laissé une session ouverte et muette. | ✅ Claude Code dit qu'il est là (`SessionStart`) ; sinon la session se ferme au bout de cinq minutes et le dit. 📌 Pas essayé avec le vrai Claude Code. |
| AX10 | Basse | Une règle changée, ou une approbation demandée, laissait la session arrêtée. | ✅ Vérifié avant l'arrêt (`--could-again`). Test. |
| AX11 | Information | Ce qu'une session trompée a laissé (`tools.sh`, notes) sert la nuit, sans personne. | 📌 Avec les mêmes droits qu'une relance à la main, et sans tour de Claude Code. |

### Soixante-quatrième passe (2026-12-26) : le code non fiable à part (décision 103)

Par l'auteur, puis relue par une autre session. Hypothèse : le dossier et le script essayés sont écrits par un attaquant.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AW1 | Haute | Lire la connexion Claude, le projet ou les notes. | ✅ Dossiers du premier compte fermés (700), vérifié sous le second compte avant de proposer la commande. Test. |
| AW2 | Haute | Sortir par le mandataire de la session, qui écoute sur la boucle locale. | ✅ Tout paquet du compte est refusé, boucle comprise, IPv6 aussi. Sans pare-feu, la commande n'est pas proposée. Test. |
| AW3 | Moyenne | Poser dans `/tmp` un fichier que Claude Code lancerait ou croirait. | ✅ `/tmp`, `/var/tmp`, `/dev/shm` et les autres dossiers ouverts à tous lui sont fermés. Test. |
| AW9 | Haute | `rustup` et ses outils, copiés de l'image officielle ouverts à tous : l'essai les remplaçait, Claude Code les lançait ensuite et la connexion était lue (trouvé et rejoué par la relecture). | ✅ Droits retirés dans l'image ; la construction échoue si un autre chemin est ouvert à tous, et une session qui en trouve un ne propose pas la commande. Tests, et essai d'écriture dans la vraie image. |
| AW4 | Moyenne | Un lien ou une archive piégés suivis par root. | ✅ L'archive est lue par le premier compte et dépliée par le second ; root ne fait qu'effacer, sans suivre de lien, une fois tout processus arrêté. |
| AW5 | Moyenne | Un processus laissé en place. | ✅ Tout le compte est arrêté après chaque essai ; sinon l'essai suivant est refusé. Test. |
| AW6 | Basse | Épuiser la mémoire, les processus ou le disque. | ✅ En partie : tué le premier si la mémoire manque, 512 processus, 1 Go par fichier. 📌 Le disque total n'est pas borné. |
| AW7 | Basse | Des séquences de terminal dans la sortie. | ✅ Retirées. Ce texte reste celui de l'attaquant, que Claude Code lit comme une matière. Test. |
| AW8 | Information | Une prise abstraite (socket Unix) du premier compte resterait joignable. | 📌 Aucun outil de l'image n'en ouvre à notre connaissance ; non vérifié pour les outils d'un projet. |
| AW10 | Basse | Pendant l'arrêt du second compte, un de ses processus prenait à la commande d'arrêt la sortie de root, et changeait le statut rendu (trouvé et rejoué par la relecture). | ✅ Cette commande n'a plus ni entrée ni sortie, la boucle de root non plus. |
| AW11 | Basse | Un compte qui ne s'arrête pas aurait fait attendre root sans fin. | ✅ Il n'est plus attendu ; l'essai suivant est refusé. |
| AW12 | Basse | Claude Code coupait `run-apart`, et l'essai bloquait les suivants dix minutes. | ✅ `run-apart` se signale chaque seconde ; sans lui, l'essai est arrêté en quinze secondes environ. Test. |

### Soixante-troisième passe (2026-12-26) : l'image avec Rust, `tools.sh setup` (décision 102)

Par l'auteur, puis relue par une autre session. Hypothèse : la branche ouverte contient un `tools.sh` écrit par un attaquant.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AV1 | Haute | Lancé par root, le script aurait eu le jeton git. | ✅ Sous le compte de Claude Code, sans droits, environnement vidé ; il ne peut pas lire `/run/talixio`. Test. |
| AV2 | Haute | Lancé avant le pare-feu, il serait sorti librement. | ✅ Lancé après ; même mandataire et même liste que Claude Code. 📌 Sans `CODE_EGRESS_HOSTS`, une session qui n'est pas en direct n'a pas de liste : il sort librement, comme elle. Écrit dans le guide. |
| AV3 | Moyenne | Lancé sans que personne l'ait lu, il pouvait remplacer la connexion Claude par celle d'un autre compte, poser un réglage ou réécrire les notes d'un compagnon (trouvé et rejoué par la relecture). | ✅ Le dossier du compte passe à root et se ferme pendant ce temps ; le script a le sien, dont le contenu est ensuite lié par le compte, sauf les fichiers de Claude Code. Test. |
| AV4 | Moyenne | Un faux `claude` posé dans `~/.local/bin` aurait pris la place du vrai. | ✅ Ces dossiers viennent en dernier dans `PATH`. Test. |
| AV5 | Moyenne | Un script sans fin aurait gardé la session, ou l'aurait rendue sourde à l'arrêt. | ✅ Quinze minutes au plus, processus du compte arrêtés ensuite, demande d'arrêt lue chaque seconde. Tests. |
| AV6 | Basse | Un lien `tools.sh` ou de journal vers un fichier de root. | ✅ Lus et écrits par le compte sans droits. |
| AV7 | Basse | Les outils de Rust appartiennent au compte : une session peut les changer. | ✅ Dans son conteneur seulement, jeté à la fin ; root ne les lance jamais. |
| AV8 | Moyenne | Un processus laissé par le script lisait le jeton de Claude Code dans son environnement, et écrivait dans son flux (trouvé et rejoué par la relecture). | ✅ Tout processus du compte est arrêté avant Claude Code ; s'il en reste un, la session ne démarre pas. Test. |
| AV9 | Basse | Un arrêt demandé sur le tableau attendait la fin du script (relecture). | ✅ Le tableau est lu pendant ce temps. Test. |
| AV10 | Information | Une session trompée peut écrire dans `tools.sh`, et la suivante sur cette branche le lance. | 📌 Mêmes droits, pas d'escalade. Écrit dans le guide. |

### Soixante-deuxième passe (2026-12-26) : installation la nuit, bouton du maître, publication à la fusion (décision 101)

Par l'auteur, puis relue par une autre session, qui a rejoué le préavis avec une horloge simulée : jamais moins de huit heures.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AU1 | Moyenne | Une version plus récente publiée le soir aurait pu être installée la nuit même, à la place de celle annoncée le matin. | ✅ Chaque version garde son propre préavis de huit heures ; l'ancienne garde sa nuit. Test. |
| AU2 | Moyenne | Publier à chaque poussée aurait installé sur le maître un commit que personne n'a relu. | ✅ Seule la fusion d'une pull request dans cette branche publie, et seulement une version sans étiquette ; une question sans réponse (GitHub, étiquettes) arrête. Tests. La branche n'était pas vérifiée : relevé à la relecture, corrigé. 📌 Pousser à la main la tête d'une pull request ouverte la fait dire fusionnée par GitHub : seule la protection de la branche ferme ce cas. |
| AU3 | Basse | Une version annoncée puis retirée de GitHub bloquait la suivante, ou revenait installée sans préavis. | ✅ Oubliée quand GitHub ne l'a plus, ou l'a repassée en brouillon ou en pré-version, et qu'une autre est sortie ; annoncée de nouveau si elle revient. Une panne de réseau ne lui fait plus perdre sa nuit (relecture). Tests. |
| AU4 | Basse | La nuit du changement d'heure, 2 h n'existe pas : le calcul échouait et rien n'était installé. | ✅ 3 h. Test à l'heure de Paris. |
| AU5 | Basse | « Ne pas l'installer » aurait affiché la dernière version alors qu'il arrête celle qui est prévue. | ✅ `planned` dans la réponse, montré par la page et écrit au journal. Test. |
| AU6 | Information | Huit heures de préavis au lieu de vingt-quatre, et qui fusionne publie : un compte GitHub volé installe la nuit suivante si personne ne lit l'annonce. | Accepté, choix de Fred. `FLEET_NOTICE_S=86400` rend le jour ; protection de la branche de travail à activer. |
| AU7 | Information | Une seule version arrêtée est retenue : arrêter la 1.2 puis la 1.3, et retirer la 1.3, fait annoncer la 1.2 de nouveau. | 📌 Avec un préavis neuf, qu'on peut arrêter. |

### Soixante et unième passe (2026-12-26) : des conversations allégées plus tôt (décision 100)

Passe de l'auteur. Hypothèse : un fichier du projet, une page ou la sortie d'un script est écrit par un attaquant.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AT1 | Moyenne | Un appel d'outil lu dans un résultat, puis coupé, ne serait plus reconnu comme recopié par la réparation des appels. | ✅ Rien de changé : la marque de coupe reste dans le résultat, et ce que l'agent a cité compte alors comme lu (`copied.rs`). |
| AT2 | Basse | La fin gardée d'un résultat est du texte de l'attaquant, placé après la phrase du harnais. | 📌 Il reste dans le résultat d'outil, comme avant la coupe, et ne donne aucun droit. |
| AT3 | Basse | L'avertissement de fin de budget, joint à un résultat, peut n'en garder que la fin. | ✅ Il est redit après une coupe (`budget_told`). La marque de l'agent reste effacée de toute sortie d'outil. |
| AT4 | Info | Un essai réussi qui cache une erreur au début de sa sortie se voit moins. | 📌 L'état de sortie est toujours dit, et « (the end) » annonce la coupe. Un script qui avale ses erreurs trompait déjà. |

### Soixantième passe (2026-12-25) : les jetons git donnés depuis l'assistant (décision 99)

Passe de l'auteur. Hypothèses : le jeton « approve » de l'assistant a fui ; la session de la personne est volée ; une forge est hostile.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AS1 | Haute | Le jeton ressortirait par une route, le journal, une erreur ou le modèle. | ✅ Aucune route ne le rend, le journal dit la forge et le compte, une forge qui le répète est caviardée (chaque jeton de la liste, plus seulement la liste entière). Tests. |
| AS2 | Haute | Une demande enverrait un jeton, ou une question du maître, à une adresse de son choix. | ✅ Forges connues du maître seulement, vérifiées avant tout envoi ; aucune redirection suivie. Test. |
| AS3 | Moyenne | Un jeton « approve » volé remplace le jeton d'une forge par le sien et fait paraître ses dépôts. | 📌 Il pouvait déjà lancer une session et lui parler. Les dépôts déjà ouverts gardent leur numéro (AP15), la ligne est au journal, et l'assistant prévient quand le changement passe par lui. |
| AS4 | Moyenne | Une session volée de l'assistant changerait un jeton. | ✅ Le mot de passe est redemandé, ses échecs comptent comme ceux de la connexion. Test dans l'assistant. |
| AS5 | Basse | Un jeton contenant « ; » ou « = » ajouterait une ligne à la liste. | ✅ Lettres, chiffres, « _ », « - », « . », de 20 à 255 caractères. Test. |
| AS6 | Basse | Le fichier illisible laisserait le maître sans jeton, ou une erreur en citerait un morceau. | ✅ Les jetons de l'opérateur servent, l'erreur ne dit que la ligne. Test. |
| AS7 | Info | Gardé en clair dans le dossier d'état. | 📌 Lisible par le seul compte du maître, comme le coffre. Une copie du disque le contient : donner une date de fin aux jetons. |
| AS8 | Moyenne | Le même jeton donné pour un projet de client et pour sa forge ôtait la règle « client » aux autres dépôts. | ✅ Relevé à la relecture, corrigé dès la 0.75.0 (AP18). |
| AS9 | Basse | Un projet écrit avec `www.` ou `:443` perdait son jeton dès qu'un jeton était donné depuis l'assistant. | ✅ Une seule forme de nom de forge, dans `project.sh` comme dans `code-repos`. Test. |
| AS10 | Basse | Une forge à la réponse étrange faisait tomber toute la liste des jetons. | ✅ Chaque réponse est vérifiée, les autres jetons restent dits. Test. |
| AS11 | Info | Le jeton va partout où l'opérateur a permis `CODE_GIT_TOKEN`, une autre machine comprise, et remplace un jeton plus étroit donné à un seul rôle. | 📌 Dit dans le guide. |

### Cinquante-neuvième passe (2026-12-25) : les accents d'un compte rendu (v0.76.1)

Passe de l'auteur. Hypothèse : la session écrit ce qu'elle veut dans son compte rendu, que lisent un agent et une personne.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AR1 | Moyenne | Laisser passer les lettres accentuées laisserait aussi passer un texte caché ou retourné. | ✅ Contrôles C1, caractères invisibles, de sens d'écriture et étiquettes Unicode deviennent « ? » ; le terminal reste protégé. Test. Liste complétée après la relecture d'une autre session (marque arabe, trait d'union invisible, remplisseurs coréens…). Un terminal ancien, qui ne lit pas l'UTF-8, n'est pas couvert : l'octet 0x9B est aussi dans des lettres ordinaires (« Û »). |
| AR2 | Basse | Des lettres qui se ressemblent peuvent tromper une personne. | 📌 Accepté : un compte rendu est une donnée, jamais une consigne ni un accord. |

### Cinquante-huitième passe (2026-12-25) : ce dont le maître est fait (décision 98)

Passe de l'auteur. Hypothèse : l'inventaire est compromis, ou sa clé a fui.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AQ1 | Moyenne | La liste des bibliothèques dit à un attaquant quelles failles essayer. | 📌 Elle part en HTTPS vers le seul inventaire réglé, avec sa clé, sans redirection. Le dépôt public donne déjà la même liste pour chaque version. |
| AQ2 | Basse | La configuration ou le parc fuirait avec. | ✅ Deux champs, version et bibliothèques, tirés de fichiers embarqués à la construction ; rien n'est lu sur la machine. Test. |
| AQ3 | Basse | La réponse de l'inventaire agirait sur le maître. | ✅ Seul son code HTTP est lu ; un refus va au journal et ne touche pas aux modèles. Test. |

### Cinquante-septième passe (2026-12-25) : les dépôts choisis depuis l'assistant (décision 97)

Passe de l'auteur (AP1 à AP8), puis deux lectures par une autre session, qui a rejoué les attaques (AP9 à AP13, puis AP14 et AP15). Hypothèses : le jeton « approve » de l'assistant a fui ; un nom de dépôt est hostile.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AP1 | Haute | L'écran lèverait la règle `client` ou `europe` posée par l'opérateur. | ✅ Refusé ; ce qui est choisi ne fait qu'ajouter un refus à sa ligne. Tests. |
| AP2 | Haute | Une demande ouvrirait une adresse de son choix, ou glisserait une règle (`worker`) ou une ligne. | ✅ Seulement un dépôt rendu par les jetons, forme stricte, règles fixes. Tests. |
| AP3 | Moyenne | Un jeton « approve » volé ouvre tous les dépôts que les jetons git atteignent. | 📌 Il peut déjà approuver et lancer. Borné : une branche et une demande de fusion en brouillon, ligne au journal, refus de l'opérateur intacts. Écrire `client` dans `CODE_PROJECTS` pour ce qui ne doit jamais s'ouvrir. |
| AP4 | Moyenne | Des choix illisibles rouvriraient un dépôt fermé. | ✅ Aucun projet tant que le fichier ne se lit pas. Test. |
| AP5 | Moyenne | Un dépôt fermé, renommé chez la forge, s'ouvrirait par la ligne du compte. | ✅ Son numéro est noté avec le choix. Test. |
| AP6 | Moyenne | Le jeton d'un projet irait à une autre forge. | ✅ Seulement si ce projet est encore sur la même. Tests. |
| AP7 | Moyenne | Un jeton GitLab personnel peut pousser sur `main` des dépôts qu'on ouvre. | 📌 La session ne voit pas le jeton et root ne pousse que sa branche. Protéger `main` chez GitLab reste la vraie barrière. |
| AP8 | Basse | Un agent lirait les noms des dépôts non ouverts, clients compris. | ✅ Aucune forme de commande ne le permet. |
| AP9 | Haute | Une ligne `client` écrite après une ouverture ne l'emportait pas (adresse écrite autrement, compte entier). | ✅ Relevé à la relecture. `shield` compare adresse, numéro, compte et jeton avant chaque départ. Test qui rejoue. |
| AP10 | Haute | Des dépôts d'un client paraissaient à ouvrir : atteints par le seul jeton de son projet, ou dans un sous-groupe de son compte. | ✅ Relevé à la relecture. Le refus est hérité et verrouillé. Test. |
| AP11 | Moyenne à haute | Un dépôt qui prenait le nom d'un autre recevait la mémoire de ses sessions. | ✅ Relevé à la relecture. Le nom d'un choix ne change plus, même fermé ; le volume porte le dépôt et un autre est refusé. Tests. 📌 Une mémoire d'avant la 0.75.0 n'a pas de marque : elle reste à son projet, jamais à un dépôt choisi. |
| AP12 | Moyenne | La ligne de l'opérateur retirée, ses règles (`worker`, `ci`) survivaient dans le choix ; de deux lignes d'un même dépôt, une seule était fermée. | ✅ Relevé à la relecture. Seul l'état est gardé, posé sur toutes ses lignes. Test. |
| AP13 | Basse | Le jeton d'un projet retiré partait vers la forge d'un dépôt choisi du même nom ; un dépôt renommé ne se fermait plus ; une liste coupée se lisait de travers ; la liste était ouverte aux jetons `read`. | ✅ Relevé à la relecture. Jeton de projet réservé aux lignes de l'opérateur, dépôt retrouvé par son numéro, liste coupée refusée, portée `approve`. Tests. |
| AP14 | Moyenne (usage) | Fermer un projet fermait aussi tous les dépôts que son jeton atteint. | ✅ Relevé à la seconde lecture. Par le jeton, seuls `client` et `europe` s'héritent. Test. |
| AP15 | Basse | Un dépôt ouvert, renommé, puis remplacé par un autre à son ancienne adresse : la session s'ouvrait sur le remplaçant. | ✅ Relevé à la seconde lecture. Le numéro donné par la forge est comparé à celui du choix avant chaque départ. Test. |
| AP16 | Info | `/tmp` d'une session accepte les programmes : Claude Code y écrit des scripts, qui échouaient (code 126). | 📌 Rien de perdu : `/work` et le dossier personnel en acceptaient déjà ; `nosuid` et `nodev` restent. |
| AP17 | Basse | Le tableau reçoit l'outil en cours d'une session ouverte, noté par elle : contenu d'un fichier, ou lien vers un fichier de root. | ✅ Lu sous le compte de l'agent, dans un temps borné ; seuls l'outil et sa cible partent (300 caractères), comme pour les autres sessions. Tests. |
| AP18 | Moyenne | Le même jeton donné au projet d'un client et à sa forge : les autres dépôts de ce client se proposaient comme les autres. | ✅ Relevé par la relecture des jetons (AS). Le refus suit le jeton, d'où qu'il soit donné. Test qui rejoue l'attaque. |

### Cinquante-sixième passe (2026-12-25) : le tour ajouté pour une page pas ouverte (décision 96)

Passe de l'auteur. Hypothèse : le projet, ou ce que Claude Code écrit, est hostile.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AO1 | Moyenne | Root lit des fichiers écrits par l'agent pour savoir s'ils touchent une page. | ✅ Dans sa propre copie, venue comme un paquet de commits, par `git grep`, qui ne lance aucun programme du projet. Chemins pris au pied de la lettre. |
| AO2 | Basse | Un nom de fichier choisi pour parler à Claude Code, ou trop de fichiers. | ✅ Dix noms au plus, de 200 caractères, sans caractère de commande ; ils viennent des commits de la session elle-même. |
| AO3 | Basse | Des tours sans fin, donc une dépense sans fin. | ✅ Un seul par session, dans la limite de temps de la session. Test. |
| AO4 | Info | L'agent peut écrire lui-même la note du navigateur. | 📌 Elle l'aide, elle ne protège rien : aucun droit n'en dépend. |

### Cinquante-cinquième passe (2026-12-25) : la recherche à la demande (décision 95)

Passe de l'auteur. Hypothèse : un agent écrit sous le compte du maître, ou un jeton de l'API a fui.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AN1 | Basse | La demande servirait à installer plus tôt une version annoncée. | ✅ Même chemin que la recherche de chaque heure : le préavis d'un jour reste. Test. |
| AN2 | Basse | Demandée sans arrêt, elle épuiserait les démarrages permis par systemd, et le bouton ne répondrait plus pendant une heure. | ✅ Cinq minutes entre deux, et portée `approve`. Test. 📌 Un agent qui dépose lui-même les fichiers le peut déjà : la recherche de chaque heure relance la surveillance. |
| AN3 | Basse | Une date de recherche dans le futur fermerait le bouton. | ✅ Elle n'est pas crue. Test. |

### Cinquante-quatrième passe (2026-12-25) : le service renommé et la version demandée (décision 94)

Passe de l'auteur, relue le jour même par une autre session (AM6, AM7). Hypothèse : la machine porte aussi l'agent de sauvegarde, et le compte GitHub est volé.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AM1 | Haute | La migration arrêterait ou effacerait le service d'un autre programme du même nom : les sauvegardes cesseraient sans bruit. | ✅ Une unité n'est à nous que si sa ligne de commande l'est ; sinon elle n'est ni arrêtée, ni retirée, ni réécrite. Le service caché jusque-là est signalé à l'installation. Tests, répétition CI. |
| AM2 | Moyenne | Interrompue entre les deux noms, la machine démarrerait deux maîtres sur la même mémoire. | ✅ Le retour arrière retire l'ancien dès que le nouveau existe. Test. |
| AM3 | Moyenne | Un fichier remplacé chez GitHub serait installé puisque son empreinte vient du même endroit. | ✅ `--sha256` : seule l'empreinte demandée est installée. Test. 📌 Sans elle, comme avant. |
| AM4 | Basse | `--to` ferait revenir à une version ancienne, avec ses failles. | ✅ Refusé si la version installée est plus récente. Test. |
| AM5 | Basse | Un outil prendrait un travail en cours pour un échec, et forcerait. | ✅ Code 75, dit par le fichier de root et non par le texte du journal. Test. |
| AM6 | Moyenne | Un paquet d'avant la 0.72.0 posé à la main par-dessus écrit l'ancien nom à côté du nouveau ; la désinstallation n'en retirait qu'un, et la copie se faisait pendant que l'autre écrivait. | ✅ Les deux sont arrêtés et retirés (relecture). Test. 📌 D'ici là, deux maîtres tournent : dit dans le guide. |
| AM7 | Moyenne | Les réglages posés à côté du service (`systemctl edit`) étaient perdus, puis appliqués à l'agent de sauvegarde. | ✅ Ils suivent le service (relecture). Tests, répétition CI. |

### Cinquante-troisième passe (2026-12-25) : une connexion pour tous, un compte entier, les sessions par l'API (décision 93)

Passe de l'auteur (AL1 à AL10), puis relecture par une autre session, qui a rejoué les attaques (AL11 à AL16). Hypothèses : une session est retournée par ce qu'elle lit ; un jeton de l'API a fui.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AL1 | Haute | Une session retournée tient la connexion Claude commune : elle peut dépenser le forfait, lire les autres conversations du compte, l'abîmer pour toutes. | 📌 Prix du choix de Fred (zéro geste par projet), dit dans le guide. Bornée : liste d'hôtes toujours posée, connecteurs et messages entre sessions coupés, jamais pour un projet `client`. `--forget` puis déconnexion du compte y met fin. Le remplacement de la connexion : AL11. |
| AL2 | Haute | Le volume commun servirait à passer un crochet, un réglage ou des notes d'un projet à l'autre. | ✅ Une session n'en prend que la connexion et les réponses simples de la personne (`live-login.js`, liste fermée) ; un autre fichier posé là y reste, mais n'est jamais lu. Conversation et notes restent dans le volume de la session. Test. |
| AL3 | Haute | Un compte entier ouvre aussi les dépôts de clients. | ✅ La ligne d'un dépôt passe avant celle du compte, par son adresse, quel que soit le nom demandé. Test. 📌 Un dépôt de client sans ligne serait ouvert : dit dans le guide et dans `fleet.env.example`. |
| AL4 | Moyenne | `worker` sur un compte entier laisserait un agent porter le code d'un projet dans un autre. | ✅ Refusé. Test. |
| AL5 | Moyenne | Un seul jeton git pour tout : pris sur la machine, il écrit partout. | ✅ Il n'est jamais à portée de Claude Code (root seul) et ne pousse que `fleet/*`. 📌 Jeton limité et branches principales protégées : conseillés dans le guide. |
| AL6 | Moyenne | `POST /api/sessions` lancerait autre chose, ou glisserait une option. | ✅ Quatre commandes fixes, noms et branches contrôlés, mission en fichier privé effacé après, longueur bornée. Tests. |
| AL7 | Moyenne | Un jeton de lecture ouvrirait des sessions. | ✅ Portée `message` exigée pour lancer et arrêter. Test avec un vrai maître. |
| AL8 | Moyenne | Un message d'erreur de la commande rendrait un secret. | ✅ Même masquage que l'outil des agents ; seule la dernière ligne sort. Test. |
| AL9 | Basse | Trop de sessions ouvertes rempliraient la machine. | ✅ Plafond selon sa mémoire. Test. |
| AL10 | Basse | Le nom d'un dépôt ou d'une branche rendu par la forge serait lu comme une option ou une ligne de plus. | ✅ Formes strictes, le reste est écarté. Test. |
| AL11 | Haute | Une session retournée remplace la connexion commune par celle d'un autre compte : les suivantes s'ouvraient dans l'appli de l'attaquant, qui les pilotait. | ✅ Le compte est demandé au serveur de Claude (`account.js`), pas au dossier. La personne le confirme dans `fleet-live-login.sh` ; il est noté dans un volume qu'aucune session ne monte. Vérifié avant de cloner, puis à chaque changement de la connexion ; un autre compte arrête la session, un compte inconnu n'en ouvre aucune. Ce qui ne se lit pas (trop long, tuyau, refusé, sans réponse cinq minutes) l'arrête aussi : relevé à la seconde relecture. Tests, répétition CI. 📌 Quelques secondes entre le remplacement et l'arrêt ; une connexion d'avant la 0.71.0 est crue une fois, au déplacement. L'adresse `/api/oauth/profile` est celle de Claude Code, pas une API documentée : si elle change, plus rien ne s'ouvre. |
| AL12 | Moyenne | La règle `client` se perdait quand l'adresse différait (dépôt renommé, `:443`, `www.`, `//`). | ✅ Une seule forme d'adresse, puis le numéro du dépôt chez la forge ; une ligne `client` ou `europe` introuvable ferme tout. Tests. 📌 Un nouveau dépôt créé sous l'ancien nom prend la ligne : la corriger après un renommage. |
| AL13 | Moyenne | Les hôtes ouverts d'office permettent d'écrire dehors (publication d'un paquet, adresse demandée au relais de Go). | ✅ `crates.io` et Go retirés. 📌 npm et PyPI restent, avec un jeton planté : dit dans le guide. |
| AL14 | Moyenne | La demande de fusion montrait la mission et la réponse, dans un dépôt public aussi. | ✅ Seulement si la forge dit le dépôt privé ; sinon le nom de la branche. Test. |
| AL15 | Info | La CI de chaque dépôt ouvert tourne sur `fleet/*` avec ses secrets. | 📌 Rappelé dans le guide, au point du compte entier. |
| AL16 | Basse | AL2 disait que le volume commun était nettoyé. | ✅ Texte corrigé. |

### Cinquante-deuxième passe (2026-12-25) : le compagnon d'un projet et les jetons par forge (décision 92)

Passe de l'auteur ; une relecture par une autre session reste à faire. Hypothèse : la session est retournée par ce qu'elle lit.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AK1 | Haute | Avec deux forges, le jeton de l'une partirait chez l'autre. | ✅ `git_token` ne garde que le jeton du projet ou de sa forge, avant tout conteneur ; aucun : refus. Test. |
| AK2 | Haute | Une session retournée laisse un crochet, un serveur MCP ou un réglage à la suivante. | ✅ Le nettoyage du volume reste ; ne passent que la conversation nommée et des notes `.md`, fichiers ordinaires (ni lien, ni script). Test. 📌 Le texte de ces notes et de la conversation est lu par la suivante : dit dans le guide, `--forget` les efface. |
| AK3 | Moyenne | Une réponse du tableau tapée au clavier pourrait être une touche, une commande (`/exit`, `!`) ou la fin du collage. | ✅ Caractères de contrôle retirés, texte collé d'un bloc, première ligne écrite par nous. Test qui rejoue l'attaque. |
| AK4 | Moyenne | Pousser pendant que l'agent travaille : il change le paquet entre le contrôle et la lecture, ou le remplace par un lien vers un fichier de root. | ✅ Le paquet est lu par le compte sans droits, borné, et root travaille sur sa copie. |
| AK5 | Moyenne | Les fichiers de la CI passeraient par ces envois en cours de route. | ✅ Même code que la fin d'une session (`bring_work`, `put_ci_back`) ; la référence est la branche de départ du projet. |
| AK6 | Moyenne | La connexion complète de la personne reste des jours dans un conteneur ouvert. | 📌 Prix d'un compagnon : liste d'hôtes obligatoire, jamais pour un client, un volume par projet. Dit dans le guide. |
| AK7 | Basse | Un nom de branche (`base=`) lu comme une option de git. | ✅ Forme stricte, refusée avant tout conteneur. Test. |
| AK8 | Basse | Des compagnons, hors du plafond, rempliraient la machine. | ✅ Un par projet, et seulement ceux que l'exploitant a marqués. |
| AK9 | Basse | Une base sans mot de passe dans le conteneur. | ✅ Boucle locale seulement, lancée par le compte sans droits, données de test, partie avec le conteneur ; les noms de base sont contrôlés. Test. |

### Cinquante et unième passe (2026-12-25) : le navigateur des agents de code et la fin du budget (décision 91)

Passe de l'auteur, relue le jour même par une autre session (AJ2 rejoué avec un vrai Chromium, AJ6 à AJ9). Hypothèse : la page ouverte, ou le code du projet, est hostile.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AJ1 | Moyenne | Le navigateur tourne sans son propre bac à sable (le conteneur retire les droits qu'il lui faudrait) : une page qui l'exploite devient le compte sans droits. | ✅ Rien de plus que ce que le code du projet peut déjà faire : même compte, conteneur jetable, aucun secret pour `code-try`. 📌 Dans une session Claude Code, ce compte détient déjà le jeton de Claude Code (dit dans le guide). |
| AJ2 | Moyenne | Le navigateur serait une sortie de plus, hors de la liste `CODE_EGRESS_HOSTS`. | ✅ Le mur est posé sur le compte, pas sur le programme : il ne joint que la machine elle-même et le mandataire. Vérifié dans la vraie image par la répétition CI (`page-try.sh`). IPv6 non essayé : si ses règles ne se posent pas, la session ne démarre pas. |
| AJ3 | Basse | L'avis de fin de budget, imité par un fichier ou une page pour faire conclure l'agent. | ✅ Écrit dans la balise au marqueur aléatoire de l'agent, retiré désormais de tout ce que rend un outil : même un marqueur qui a fui ne sert à rien. Les consignes disent où cette balise peut paraître (relecture). Test. |
| AJ4 | Basse | Un agent prévenu trop tôt, ou sans fin, par un parent qui donne un petit budget. | ✅ Une fois par consigne du parent. Tests. 📌 Une page ou un script très bavard peut l'avancer (trois appels de cette taille) : un travail écourté, aucun droit gagné. L'avis ne donne aucun droit et ne change pas le plafond, tenu par le parent. |
| AJ5 | Info | Des paquets de plus dans l'image, donc plus de failles à suivre. | 📌 Paquets de Debian repris à chaque construction ; l'image ne change qu'avec la version du paquet. |
| AJ6 | Moyenne | L'avis arrivait trop tard quand les appels sont gros : l'envoi du travail était refusé. | ✅ La place de trois appels de cette taille est toujours gardée. Test. |
| AJ7 | Basse | L'avis se perdait avec un vieux résultat coupé, un pas retiré, ou une nouvelle mission sur le même budget. | ✅ Redit dans ces cas. Test (nouvelle mission). |
| AJ8 | Basse | Sans `CODE_EGRESS_HOSTS`, une page extérieure ouverte par l'agent enverrait des requêtes au réseau de la machine des sessions. | ✅ Consigne de n'ouvrir que ce que sert le conteneur. 📌 Seule la liste le garantit : dit dans le guide. |
| AJ9 | Basse | Pressé par l'avis, un agent sauterait un accord ou un contrôle de son rôle. | ✅ L'avis dit de ne pas le faire ; un accord reste exigé par le maître quoi qu'il arrive. |

### Cinquantième passe (2026-12-25) : le préavis des mises à jour automatiques (v0.67.0)

Passe de l'auteur, relue le jour même par une autre session (AI5 à AI9, attaques rejouées). Hypothèse : le compte GitHub est volé, ou un agent dépose des fichiers dans le dossier du maître.

| N° | Gravité | Constat | Suite |
|---|---|---|---|
| AI1 | Moyenne | Un fichier remplacé après l'annonce serait installé sans nouveau préavis, ou entre le regard et le téléchargement. | ✅ L'empreinte annoncée est gardée par root ; une autre fait repartir le délai et n'est jamais installée. Tests. |
| AI2 | Moyenne | Une date de publication choisie par le voleur raccourcirait le délai. | ✅ Le délai part du premier regard de cette machine ; une date dans le futur est ignorée. Test. |
| AI3 | Basse | Un arrêt demandé pendant que GitHub ne répond pas serait perdu, ou couvert par une demande déposée au même moment. | ✅ L'arrêt est noté avant tout ce qui peut échouer, et il l'emporte. Test. |
| AI4 | Basse | Un agent qui dépose l'arrêt retarderait les mises à jour. | 📌 Visible dans l'assistant (« held »), et le bouton installe quand même. |
| AI5 | Moyenne | Une version vue une heure, retirée ou cachée derrière une autre, puis remise le lendemain s'installait aussitôt : son annonce restait. | ✅ L'annonce gardée par root et celle que la personne voit s'effacent ensemble. Empreinte illisible : la version reste annoncée et peut être arrêtée. Test. |
| AI6 | Moyenne | Deux lignes pour le même paquet dans `SHA256SUMS` : l'une annoncée, l'autre vérifiée. | ✅ Une seule ligne, de 64 chiffres hexadécimaux, comparée à l'empreinte du fichier téléchargé. Test. |
| AI7 | Moyenne | Un arrêt impossible à effacer était ignoré, et un arrêt posé pendant le téléchargement arrivait trop tard. | ✅ Il compte même s'il reste là, et il est relu juste avant l'arrêt du maître. Trop tard, il ne dit plus « mis de côté ». Test. |
| AI8 | Basse | Une version arrêtée puis republiée ne s'installait plus, même du bouton. | ✅ L'annonce est oubliée à l'arrêt. Test. |
| AI9 | Haute | Les deux hypothèses réunies annulent le préavis : une version du voleur, et un agent qui écrit sous le compte du maître dépose la demande du bouton. La version s'installe tout de suite, en root. | 📌 Prix du bouton, dans les deux modes. Seule une signature hors de GitHub y répondrait. À dire à la personne avant qu'elle l'allume. |

### Quarante-huitième passe (2026-12-25) : ce que les premiers essais ont montré (décision 87, v0.65.2)

Passe de l'auteur, relue par une autre session : quatre points corrigés avant la publication (dans AG2 et AG3).

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AG1 | Moyenne | Un budget mal placé par le modèle du parent était ignoré : l'enfant dépensait sans plafond propre. | ✅ Lu là où il est écrit, ou refusé s'il se contredit. Test. |
| AG2 | Moyenne | Lire des droits à un second endroit pourrait en donner plus que ceux du parent. | ✅ Ils rejoignent `capabilities` avant tout contrôle : même plafond, mêmes chemins réels, secrets et empreintes toujours tirés du rôle. Un agent permanent relancé garde les droits qu'il avait, pas plus (relecture). Test. |
| AG3 | Moyenne | Garder le tour après un échec laisserait dans le fil un contenu que le modèle refuse à chaque appel. | ✅ Au second refus, le fil revient au dernier point lu par un modèle, avec la liste des outils déjà lancés, y compris après un tour arrêté à sa dernière étape (relecture). Tests. |
| AG4 | Basse | `write_file` crée des dossiers. | ✅ Par `make_dir`, niveau par niveau, dans les seuls dossiers de l'agent, jamais à travers un lien. Test. |
| AG5 | Basse | Un appel refait après une coupure peut être facturé deux fois. | 📌 Trois essais au plus, comme pour un refus passager ; le maître ne compte que la réponse reçue. |

### Quarante-sixième passe (2026-12-25) : un agent qui code lui-même (décision 87)

Passe de l'auteur, relue le jour même par une autre session (AE9 à AE14, scripts rejoués). Hypothèse : le modèle est trompé par un fichier du projet, ou le code du
projet est hostile. Les essais notés « Test » rejouent l'attaque (`tests/code_worker.rs`) et échouent sans la protection.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AE1 | Haute | Le code du projet, lancé pour un essai, lirait le jeton git ou une clé de modèle. | ✅ `code-try` ne reçoit aucun jeton, et son conteneur non plus ; la clé du modèle ne quitte pas le maître. Test. |
| AE2 | Haute | Un dossier `.git`, un lien ou un attribut écrit par l'agent ferait lancer un programme par git, ou lire un fichier du maître. | ✅ Seuls des fichiers et dossiers ordinaires partent, sans aucun `.git` à aucun niveau ; git lit l'arbre sous le compte sans droits, et root ne reçoit qu'un paquet de commits. Test. |
| AE3 | Haute | La note `.talixio-take` modifiée enverrait la branche ailleurs. | ✅ Projet relu dans la liste de l'exploitant, branche `fleet/…` seulement, commit de départ vérifié dans le projet, poussée jamais forcée. Test. |
| AE4 | Moyenne | Les fichiers de CI changés s'exécuteraient avec les secrets du projet. | ✅ Remis en place comme pour une session. Test. |
| AE5 | Moyenne | Le code d'un client, ou à garder en Europe, partirait chez un fournisseur quelconque. | ✅ Fermé par défaut (règle `worker`) ; `client` et `europe` refusés. Test. |
| AE6 | Moyenne | Des essais en nombre rempliraient la machine des sessions. | ✅ `CODE_MAX_PARALLEL` à la fois, dix minutes, 4 Gio, 200 Mio de fichiers envoyés ; un conteneur resté là est retiré. 📌 Un script peut encore remplir le disque depuis `/work` pendant ses dix minutes (libéré avec le conteneur), comme une session : une machine réservée aux sessions. |
| AE7 | Basse | `edit_file` et `search_files` diraient ce que l'agent ne peut pas lire. | ✅ Mêmes contrôles que `read_file` et `write_file`, fichier par fichier, sans suivre de lien. Tests. |
| AE9 | Moyenne | Une note qui nomme un vieux commit (ou un travail en retard) ramènerait des fichiers de CI que le projet a corrigés depuis. | ✅ Les fichiers de CI viennent toujours de la tête du projet. Test. |
| AE10 | Moyenne | Un script qui écrit sans fin sur sa sortie remplirait le disque (7,8 Go en cinq secondes). | ✅ Seule la fin est gardée, au fil de l'eau. Test. |
| AE11 | Basse | Un essai trop long était rendu comme un échec du code (137) : root ne peut pas arrêter les processus de l'agent. | ✅ Au-delà du délai, dit « stopped after ». Test, sans `CAP_KILL` comme dans le conteneur. |
| AE12 | Moyenne | D'un projet à l'autre : un fichier piégé d'un projet public peut persuader le modèle d'en prendre un autre, puis d'envoyer ses fichiers dans une branche du premier ou par le réseau d'un essai. | 📌 Ouvert : la commande ne sait pas quel projet le parent a confié. Dit dans le guide : ne marquer `worker` que des projets qui peuvent se lire entre eux, et donner `CODE_EGRESS_HOSTS`. À fermer quand le parent pourra fixer un argument d'une commande de son enfant. |
| AE13 | Basse | `edit_file` pouvait demander des dizaines de Gio (un passage court, partout, remplacé par un long) ; `search_files` disait combien de fichiers étaient interdits. | ✅ Taille calculée avant, 1 Mio au plus ; seuls les fichiers lus sont comptés. Tests. |
| AE14 | Basse | Un fichier écrit dans un sous-module, ou ignoré par le projet, disparaissait sans un mot. | ✅ Sous-module refusé, fichiers ignorés listés. Test. |
| AE8 | Résiduel | Sans `CODE_EGRESS_HOSTS`, un essai a le réseau ouvert, comme une session : le code du projet peut partir. | 📌 Dit dans le guide. |

### Quarante-cinquième passe (2026-12-25) : le harnais et le banc (décision 86)

Passe de l'auteur, puis relecture par une autre session avant publication : AD1 n'était pas fermé (une recopie fidèle est « rien
que des appels »), AD2 laissait passer un lien intermédiaire ; corrigés en deux tours, avec un défaut de fonctionnement (réponse d'un modèle
Anthropic lue comme un appel, conversation ensuite refusée par l'API). Hypothèse : un fichier ou une page trompe le modèle.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AD1 | Haute | Un texte lu peut contenir un appel d'outil tout écrit, que le modèle recopie dans sa réponse, même quand on lui demande seulement de le montrer. | ✅ Seule une réponse faite uniquement d'appels compte, seize au plus, vers des outils proposés à cet agent. Un appel déjà présent dans ce que l'agent a lu (résultat d'outil, message d'un enfant ou d'un agent : l'outil, chaque nom et chaque valeur, à travers balises, entités, numéros de ligne et échappements) reste du texte (`src/model/copied.rs`) ; de même dès qu'une image a été lue. Test qui rejoue la recopie. Droits et accords vérifiés ensuite, comme pour tout appel. 📌 Un texte peut toujours persuader le modèle de faire de lui-même un autre appel : ce sont ses droits qui limitent. |
| AD2 | Moyenne | Le contrôle des fichiers cités dirait à l'agent ce qui existe hors de ses dossiers. | ✅ Rien n'est regardé hors de ses dossiers ni dans ce qui lui est interdit ; un chemin avec `..` est ignoré, et un lien qui sort, même cassé, reçoit le même silence. Testé. |
| AD3 | Basse | Deviner des arguments illisibles ferait agir autrement que voulu. | ✅ Seules sont réparées des formes sans ambiguïté (clôture Markdown, virgule finale, double encodage) ; le reste est refusé et dit au modèle. |
| AD4 | Basse | Couper un vieux résultat peut retirer une consigne ou un avertissement. | ✅ Seuls les résultats d'outils sont coupés, jamais un message du parent ou de la personne ; la coupe est écrite dans le texte et au journal. |
| AD5 | Résiduel | Le banc laisse un modèle écrire et lancer du Python sous le compte qui le lance. | 📌 Dit en tête du guide : conteneur ou machine jetable. Données inventées, aucune clé écrite dans un fichier. |

### Quarante-troisième passe (2026-12-24) : messages entre agents, fichiers remis, configuration de talixio-debian (décisions 83 à 85)

Passe de l'auteur, relue par une autre session (passe 44). Hypothèses : un enfant, ou un agent intermédiaire, est trompé ou
modifié ; un fichier de la machine d'admin contient n'importe quoi.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| CC1 | Haute | Un agent écrirait sous le nom d'un autre, ou dans une adresse qui se lirait comme une autre source. | ✅ Chaque parent ajoute lui-même le nom authentifié de son enfant ; une adresse ne contient que des noms. Test. |
| CC2 | Moyenne | Un enfant trompé atteindrait ses frères. | ✅ Fermé par défaut, ouvert par le parent, deux à deux, pour un nombre de messages ; le même refus pour un échange fermé et un agent inconnu. Test. 📌 Une fois ouvert, le sens d'un message peut encore tromper : reçu comme une donnée, et les droits ne changent pas. |
| CC3 | Moyenne | Deux agents qui se répondent sans fin dépenseraient le budget. | ✅ Nombre de messages épuisé, échange fermé ; budgets inchangés. Test. |
| CC4 | Moyenne | Une branche remplirait le disque du maître. | ✅ 8 Mio par fichier, 40 fichiers et 100 Mio par jour et par branche à chaque niveau, 500 Mio et 30 jours en tout. Test. |
| CC5 | Haute | Un fichier remis (page, script) agirait dans le navigateur de la personne, ou s'écrirait hors du dossier. | ✅ Rendu en `application/octet-stream`, `attachment`, `nosniff` ; écrit sous un nom tiré par le maître ; nom d'affichage limité. Test. |
| CC6 | Moyenne | Un agent remettrait un fichier qu'il n'a pas le droit de lire. | ✅ Lu par le chemin de `fetch_from_agent` : ses droits, jamais un lien, jamais son état. Test. 📌 Un secret dans un dossier qu'il peut lire partirait : il ne va que chez le maître et ses lecteurs. |
| CC7 | Info | Un jeton `read` lit désormais aussi ces fichiers. | 📌 Il lisait déjà résultats et journal. Dit dans les notes de version. |
| CC8 | Haute | La personne approuverait un changement, un autre serait écrit. | ✅ Les lignes approuvées sont comparées à celles du changement au moment d'écrire ; fichier changé depuis : refusé ; une seule fois ; caractères invisibles refusés. Test. |
| CC9 | Moyenne | `debian-propose` montrerait un secret, ou écrirait un script, un hook git, un fichier hors de la configuration. | ✅ Même filtre que `debian-look`, extensions et dossiers fermés, liens refusés. Test. |
| CC10 | Résiduel | Une configuration appliquée par talixio-cli agit en root sur les machines. | 📌 Deux accords à part : le fichier, puis `machine:apply` après son essai à blanc. |

### Quarante-quatrième passe (2026-12-25) : relecture indépendante de la passe 43 et du paquet `debian` v3

Faite par une autre session que l'auteur, avec essais. Tenu pour bon : échanges, fichiers remis, accords, `session.sh`.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| DD1 | Moyenne | Par un dossier qui est un lien, l'accord de `debian-apply` montrait un chemin et un autre fichier était écrit. | ✅ Refusé si le chemin donné n'est pas exactement le fichier écrit. Test qui rejoue l'attaque. |
| DD2 | Moyenne | Un secret sur plusieurs lignes (bloc YAML, liste, texte entre guillemets) était montré par `debian-look` et dans le contexte de `debian-propose`. | ✅ Ce qui suit un nom de secret est masqué, sur le fichier entier ; `debian-propose` compare les deux fichiers ainsi masqués. Test. |
| DD3 | Moyenne | Les commandes de lecture du paquet reçoivent la même clé SSH que `debian-run` : le process d'un enfant compromis pourrait s'en servir sans accord. | 📌 Dit dans le guide. Ce sont les droits du compte sur la machine d'admin qui limitent : module `team` de talixio-debian. Reste : une clé de lecture à commande forcée. |
| DD4 | Faible | D'autres fichiers font partir un déploiement avec des secrets (Cirrus, AppVeyor, Netlify, Vercel). | ✅ Ajoutés à la liste remise en état. |
| DD5 | Faible | Une branche pouvait rattacher un fichier à une mission déjà finie. | ✅ Mission en cours seulement. Test. 📌 Entre deux missions en cours, l'auteur affiché reste celui que les parents attestent. |

### Quarante-deuxième passe (2026-12-24) : relecture indépendante des sessions de code (décisions 81 et 82), et reste des passes 36, 38

Faite par une autre session que l'auteur, à la lecture, puis par des essais. Hypothèses : la session est trompée par un
fichier du dépôt ; un agent intermédiaire peut être compromis. Tenu pour bon : bloc de résultat, flux lu par root, format de
l'identifiant de reprise, git de root hors d'atteinte, notes d'une session en direct, paquet `park`, présentation du lien,
arbre déclaré.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| BB1 | Moyenne (V6) | Le maître remettait le secret d'une commande sous accord sur la seule parole du process qui le demande : un enfant ou un intermédiaire modifié pouvait sauter l'accord. | ✅ Le maître ne le remet que pour un lancement qu'il a lui-même vu accepter : même branche, même programme, une fois, dans les deux minutes. Test qui rejoue l'attaque. |
| BB2 | Moyenne | Après la limite de temps, le script lançait `git add` dans l'arbre de la session, dont la configuration peut démarrer un programme sans fin : la session gardait sa place, et pouvait dépenser encore. | ✅ Process du compte arrêtés avant et après, chaque commande bornée. Test (l'ancien script ne finit pas). |
| BB3 | Moyenne (V5) | Une session pouvait pousser un fichier de CI modifié, que la forge lance avec les secrets du projet dès que la branche arrive. | ✅ Remis comme avant par un dernier commit, fait dans la copie de root ; dit dans le résultat ; règle de projet `ci` pour permettre. Test sur deux tours. 📌 Les scripts que la CI appelle déjà ne sont pas couverts : dit dans le guide. |
| BB4 | Moyenne (X2) | `fleet-secrets.sh` et `fleet-check.sh` lisaient `api-token` en root dans le dossier du compte du maître (attaque par un lien). | ✅ Lu par ce compte, comme `fleet-update.sh`. Test qui rejoue l'attaque. L'empreinte affichée par `fleet-master.sh` aussi. |
| BB5 | Basse | Dans le conteneur, root n'a pas `CAP_KILL` : à la limite de temps ou à l'arrêt demandé au tableau, le premier signal n'arrivait pas. Claude Code travaillait 30 s de plus, et le résultat disait « exited with 137 ». | ✅ Signal envoyé depuis le compte de la session ; résultat juste. Les tests tournent désormais sans `CAP_KILL`. |
| BB6 | Basse | `live-login.js` n'ôtait que les serveurs MCP du réglage gardé dans le volume : une clé ou une adresse d'API posée là serait restée. | ✅ Ne garde que des drapeaux, quelques textes nommés et le compte. Test. |
| BB7 | Basse | `egress.js` ne tenait pas pour intérieures les adresses 198.18.0.0/15, la multidiffusion, ni celles qui portent une IPv4 (6to4, NAT64, Teredo). | ✅ En IPv6, seule la plage publique passe. |
| BB8 | Résiduel | Une session en direct trompée peut remplacer la connexion du volume par celle d'un autre compte : la suivante serait suivie de là. | 📌 Rien ne permet de le vérifier sur place. Liste d'hôtes obligatoire ; `--forget` en cas de doute. |
| BB9 | Basse | `code-start` vérifie la consigne, puis la lit : un autre process de l'agent peut l'échanger entre les deux. | 📌 Il ne lirait que ce que le compte de l'agent lit déjà. |

### Quarante et unième passe (2026-12-24) : questions et réponses par le tableau (décision 82)

Passe de l'auteur ; une relecture indépendante reste à faire. Hypothèse : la session est trompée par un fichier du dépôt.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| AA1 | Haute | Un process laissé par un tour changerait ce que root lit au tour suivant, ou resterait pendant l'attente. | ✅ Tous les process du compte sont arrêtés après chaque tour ; s'il en reste, rien n'est poussé et la session s'arrête. |
| AA2 | Moyenne | Root lit le flux de Claude Code, que la session peut remplir de n'importe quoi. | ✅ Lu comme des données : une ligne bornée à 8 Mo, JSON analysé, rien n'est exécuté ; l'identifiant de reprise a un format strict. |
| AA3 | Moyenne | Le détail des outils montré au tableau pourrait y copier un secret ou un fichier. | ✅ Un seul champ (commande, chemin, adresse, motif), 300 caractères, jamais un contenu. Une commande qui contient un secret l'y montrerait : le tableau est celui de la personne. |
| AA4 | Résiduel | Qui répond au tableau dirige la session. | 📌 Même poids que la consigne, mêmes limites (une branche, pas de fusion). La réponse est présentée comme venant de la personne ou de l'assistant qui répond pour elle. Dit dans le guide. |
| AA5 | Basse | Une session trompée peut poser une question trompeuse à la personne. | ✅ Bornée à 500 caractères, affichée comme les mots d'un agent ; l'assistant la traite comme écrite par d'autres. |
| AA6 | Basse | Une session qui questionne sans fin garderait sa place. | ✅ Attente bornée par `ask` et par `CODE_MAX_MINUTES`, jamais prolongée. |

### Quarantième passe (2026-12-24) : les sessions en direct (décision 81)

Passe de l'auteur ; une relecture indépendante reste à faire. Hypothèse : la session est trompée par un fichier du dépôt.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| Z1 | Haute, résiduel | La session tient la connexion complète de la personne, plus large que le jeton de `setup-token` (elle ouvre ses autres sessions). | 📌 Liste d'hôtes obligatoire, projet marqué par l'exploitant, jamais un projet `client`, connecteurs claude.ai et messages entre sessions coupés, `--forget`. Un hôte de la liste où l'on peut écrire (`github.com`) reste une sortie : dit dans le guide. |
| Z2 | Haute | Un crochet ou un serveur MCP posé dans le volume tournerait dans la session suivante. | ✅ Volume nettoyé avant chaque session, une seule à la fois, un volume par projet. Test. |
| Z3 | Haute | Root recopie dans le résultat des notes écrites par la session : un lien vers le jeton git l'y mettrait. | ✅ Lues sous le compte de la session, après l'arrêt de ses process. Test qui rejoue l'attaque. |
| Z4 | Moyenne | Le compte Docker de la machine des sessions, donc la clé ssh du maître, peut lire le volume. | 📌 Dit dans le guide ; la machine ne sert qu'à cela ; `fleet-sessions-host.sh --revoke` rappelle les connexions restées. |
| Z5 | Basse | Une adresse écrite dans la consigne ou affichée par la session pourrait passer pour celle de la session. | ✅ Celles de la consigne sont écartées ; seule la forme `https://claude.ai/code/…` est reprise. Test. |
| Z6 | Basse | Une question inattendue de Claude Code bloquerait la session jusqu'à la limite de temps. | ✅ Arrêt après cinq minutes sans prise en charge, dernier écran dans le résultat. Test. |

### Trente-neuvième passe (2026-12-24) : le parc de la flotte (décision 80)

Passe de l'auteur, avec un essai réel (vrais `sshd`, vraie API de talixio-cli, faux Proxmox) ; une relecture indépendante
reste à faire. Hypothèse : l'agent et tout ce qui tourne dans une machine sont hostiles. Le côté talixio-debian a sa propre
revue, dans son dépôt (`docs/fleet-state.md`, « The parks »).

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| Y1 | Haute | `port-forwarding` dans la clé de passage rouvre aussi `ssh -R` : la clé pouvait ouvrir un port d'écoute sur l'hôte (déjà noté en V11). | ✅ `permitlisten="localhost:1"`, pour `fleet-jump` aussi. Essayé à la main : refusé. |
| Y2 | Moyenne | Un tunnel local vers l'API aurait laissé un port ouvert chez le maître, à la portée de ses autres process. | ✅ `ssh -W` sur une paire de sockets, aucun port. |
| Y3 | Moyenne | Une réponse fausse de l'API pourrait envoyer la clé vers une autre machine. | ✅ Adresse privée seulement, compte et clé d'hôte au format strict, configuration ssh à nous seule. Test. |
| Y4 | Moyenne | Une même clé ouvre toutes les machines du parc : un agent du rôle peut atteindre celle d'une autre mission. | 📌 Consigne du rôle, dit dans le guide. Un parc par équipe ; une clé par machine plus tard. |
| Y5 | Résiduel | Les machines ont Internet : `park-put` peut faire sortir un fichier que l'agent a le droit de lire, sans accord. | 📌 Une clé privée est refusée, le rôle ne met ni secret ni donnée de client. Ne donner à ce rôle aucun dossier confidentiel. |
| Y6 | Basse | Une machine peut afficher de quoi tromper l'agent ou le terminal. | ✅ Caractères de contrôle ôtés, sortie bornée et annoncée comme matière. Test. |
| Y7 | Basse | Les commandes laissées tourner après la coupure. | ✅ Limite de temps aussi sur la machine (25 min) ; elle s'arrête à sa date de fin. |

### Trente-septième passe (2026-12-23) : le connecteur pour Claude (décision 78)

Relecteur indépendant (sans le contexte de l'auteur), sur `connectors/claude`, contre de faux serveurs. Hypothèse : tout
texte écrit par un agent est hostile. Aucun chemin trouvé vers un accord, l'administration ou une autre route.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| W1 | Moyenne | Réponse coupée par la fin : un agent bavard cachait les accords en attente et le repère de lecture du journal. | ✅ Éléments entiers, les plus anciens d'abord, nombre d'omis écrit ; une commande trop longue est signalée, jamais coupée en silence. Test qui rejoue l'attaque. |
| W2 | Moyenne | Un journal plein (jusqu'à des dizaines de Mo) bloquait l'état, les messages et le journal. | ✅ Pages de 500, dernier numéro trouvé par dichotomie, chaque partie de l'état lue à part. Même test. |
| W3 | Moyenne | L'avis du relecteur d'une proposition d'équipe n'était pas montré (mauvais champ). | ✅ Corrigé. |
| W4 | Basse | Un serveur intermédiaire qui renvoie la requête mettait le jeton dans une réponse. | ✅ Jeton remplacé dans toute sortie. |
| W5 | Basse | Node 24 coupait une ligne sur U+2028 ; coupure au milieu d'un caractère ; raison d'un accord et marque « droits non vérifiés » absentes. | ✅ Corrigés. |
| W6 | Résiduel | Le maître prend une mission ou un message d'un client pour la parole de la personne : un Claude trompé par un texte lu pourrait en donner. | Le message dit qu'il vient de Claude ; la mission porte le nom du jeton (`from`) ; les accords restent à la personne. |

### Trente-sixième passe (2026-12-20) : audit de nuit, trois relecteurs indépendants (décision 76)

Trois relecteurs (Fable 5.2) sans le contexte de l'auteur, sur v0.56.7 : code du maître et paquets `code`/`debian`,
consignes et orchestration (avec le connecteur de l'assistant), scripts d'installation. Constats vérifiés par l'auteur
avant traitement. Hypothèses : le modèle d'une session de code est hostile (injection par le contenu du dépôt).

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| V1 | Haute | `/work` appartenait au compte de l'agent (Dockerfile `chown 65532 /work`) et la copie de root y vivait (`/work/origin.git`) : l'agent pouvait la renommer et poser à sa place un lien vers `/tmp` (à root, 1777, donc admis par le contrôle de propriété de git) contenant un dépôt dont il écrit la configuration (`url.*.insteadOf`, `http.proxy`, `protocol.ext`), lue ensuite par le git de root, hors du pare-feu, le jeton encore sur le disque. | ✅ Copie sous `$S/origin.git` (root, 700), `/work` rendu à root au démarrage (même sur une image ancienne), `protocol.ext.allow=never`. Test qui rejoue l'image d'avant (dossier à l'agent) et échouait avant. |
| V2 | Moyenne | `--revoke` : `pkill -x sshd` ne touche pas `sshd-session` (OpenSSH 9.8+, Debian 13) : les connexions ouvertes du maître restaient. | ✅ `pkill -u <compte>`, comme `fleet-admin-host.sh`. Test. |
| V3 | Moyenne | `fleet-install.sh` ne vérifiait que le début de la clé lue sur le maître avant de la citer (`'$pub'`) dans les commandes de root des autres machines ; les scripts en aval admettaient tout commentaire sans espace (guillemet, tabulation). | ✅ Ligne entière vérifiée, commentaire `[A-Za-z0-9@._-]`, partout. Test. |
| V4 | Moyenne | `code/lead` sans moyen d'attendre (relancé puis déclaré bloqué, ou boucle coûteuse). | ✅ `code-wait` (décision 76). Test avec une doublure de docker. |
| V5 | Moyenne | La CI de la branche poussée exécute ce que la session a écrit, avec les secrets d'Actions et hors de la liste réseau ; `github.com` dans la liste réseau d'un projet `client` permet d'envoyer son code ailleurs. | Guide du paquet : jeton sans « Workflows », pas de secrets pour `fleet/*`, pas de `github.com` pour un projet `client`. Refuser un push qui touche `.github/workflows` : à décider. |
| V6 | Moyenne | Le maître donne le secret d'une commande à accord sans vérifier qu'il a lui-même donné l'accord (seul le process qui demande le vérifie) : un agent intermédiaire trafiqué l'obtient (menace K4). | Noté, changement de conception : le maître retiendrait ses accords (branche, programme, empreinte des arguments, courte durée). |
| V7 | Moyenne | Configuration écrite par `fleet-master.sh` sans budget de jetons (« Budget: no limit ») ; 20 missions à la fois. | À décider par Fred (plafond par défaut). |
| V8 | Moyenne | Le maître écoute sur `0.0.0.0:7700` sans pare-feu ; pas de sauvegarde de son état, pas de retour arrière du binaire ; scripts d'installation lus sur la branche de travail mobile, sans empreinte. | Noté, gestes de Fred et décisions (adresse de l'assistant, cible de sauvegarde, étiquette publiée). |
| V9 | Basse | Jeton de lecture GitHub laissé dans `/root/fleet-setup/github-auth`. | ✅ Effacé à la sortie de `fleet-master.sh`. Test. |
| V10 | Basse | Verrou de `code-start` à nom fixe ouvert avec troncature (`9>`). | ✅ `9>>`, refusé si c'est un lien. |
| V11 | Basse | Compte de rebond : `port-forwarding` rouvre aussi `-R`. Jeton de l'assistant affiché au terminal. Unité systemd sans `ProtectSystem=strict`, `PrivateTmp`, etc. Règles de `security-rules.md` que les paquets du projet ne suivent pas (`code`, `debian` : conteneur, clé ssh écrite, `#!` avec argument). | Noté ; `-R` et l'unité à essayer sur une vraie machine avant de changer. |

### Trente-cinquième passe (2026-12-19) : les sessions derrière un hôte de rebond (décision 75)

Passe de l'auteur. Hypothèses : l'hôte de rebond est un hyperviseur (le perdre, c'est perdre toutes ses machines) ;
la clé du maître peut fuir ; le contenu de `fleet.env` vient de la personne.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| U1 | Haute | Un compte du maître sur un hyperviseur : un shell, ou un tunnel vers n'importe quelle machine du réseau privé, ferait de la clé du maître une clé de l'hyperviseur. | ✅ `nologin`, mot de passe verrouillé, `restrict,port-forwarding,permitopen` vers la seule machine des sessions, `from=` l'adresse du maître. Essayé en vrai ssh : shell refusé, tunnel vers un autre port refusé, passage vers la cible accepté. Test qui garde ces mots. |
| U2 | Moyenne | Fleet qui modifierait la configuration de sshd d'un hôte que talixio-debian gère (dérive, puis écrasement au prochain `apply`). | ✅ `fleet-jump-host.sh` ne l'écrit jamais : il lit la configuration effective et s'arrête en disant quoi ajouter dans la déclaration. Test. |
| U3 | Moyenne | `fleet-sessions-host.sh` posait `PermitRootLogin prohibit-password` dans un fichier lu avant le reste : sur un conteneur où talixio-debian dit `no`, il rouvrait root par clé. | ✅ La ligne est retirée (les mots de passe restent coupés). Test. |
| U4 | Moyenne | Le rebond lu dans `CODE_SSH_HOST` : une option ssh (`-oProxyCommand=…`), un hôte mal formé, ou un rebond sans clé d'hôte (premier contact accepté). | ✅ Même motif que la cible, seconde clé exigée, deux clés sans rebond refusées, avant toute connexion. Test. |
| U5 | Info | Vue de la machine des sessions, tout ce qui passe par l'hôte a la même adresse : son `from=` n'y filtre plus le maître. | Accepté : le filtre est sur le compte de rebond (`from=` le maître) et la clé ; la machine des sessions n'admet que la clé du maître. |
| U6 | Info | La clé du maître sert sur deux machines. | Accepté : fuite = ssh vers la machine des sessions seulement, comme avant ; `--revoke` sur l'une ou l'autre coupe. |

### Trente-quatrième passe (2026-12-19) : lecture d'un dépôt privé (décision 74)

Passe de l'auteur. Hypothèses : le jeton ne lit qu'un dépôt ; la machine qui l'utilise est à la personne.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| T1 | Haute | Le jeton envoyé à l'adresse vers laquelle l'API redirige (stockage tiers, lien signé) fuirait hors de GitHub. | ✅ `install.sh` lit la redirection (`%{redirect_url}`) et la suit sans en-tête ; essayé contre une fausse API en https (le stockage ne reçoit aucun `Authorization`). PowerShell s'appuie sur .NET, qui retire l'en-tête sur redirection (pas essayé ici). Test qui refuse `--location-trusted` et un jeton dans une URL. |
| T2 | Haute | Le jeton sur une ligne de commande (`curl -H "Authorization: …"`, `git -c …`, `ssh … TOKEN=…`) visible par `ps`. | ✅ `curl -H @fichier` (0600), `GIT_CONFIG_*` dans l'environnement, entrée standard pour ssh. Test. |
| T3 | Moyenne | Une adresse de fichier venue de la réponse de l'API, qui enverrait le jeton ailleurs. | ✅ Seule une adresse commençant par `https://api.github.com/repos/` reçoit le jeton. |
| T4 | Moyenne | `TALIXIO_REPO`/`FLEET_BRANCH` cités dans une commande distante (injection). | ✅ Validés par motif, `..` refusé. |
| T5 | Info | Un jeton en lecture seule reste un accès au code : à révoquer sur GitHub si la machine est perdue. | Dit dans GETTING-STARTED. |

### Trente-troisième passe (2026-12-19) : relecture des passes 29 à 31 (fabrique d'équipe, paquet `debian`, audit de l'audit)

Relecture faite après coup, à froid, sur le code fusionné (v0.54.0), en tenant pour hostiles le modèle de chaque agent, ce
que les machines impriment et le contenu des fichiers lus. Pas une revue par un tiers : elle reste à faire.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| J1 | Moyenne | `debian-look` montrait la valeur des secrets rangés dans un fichier lisible dont le nom ne ressemble pas à un secret (jeton d'inscription à usage unique de talixio-backup dans `/etc/talixio/agent.d/enroll.toml`, jeton d'administration `tbp_`, mot de passe dans une URL, bloc de clé privée dans un fichier sans extension de clé) : le modèle les recevait, et un texte piégé lu sur une machine pouvait lui faire les recopier dans un résultat. | ✅ Les valeurs sont masquées à l'affichage (lignes clé = valeur nommées comme un secret, blocs de clé privée, préfixes de jetons connus, mot de passe d'une URL, en-têtes d'authentification), aussi dans les groupes de machines ; la forme du fichier reste lisible. Test qui rejoue la lecture. |
| J2 | Basse | Une commande de `debian-run` de 2 000 caractères, ou avec une longue suite d'espaces, pouvait cacher sa fin hors de la vue de la personne qui approuve (l'accord refusait déjà au-delà de 500 caractères, mais pas les espaces). | ✅ `debian-simulate` et `debian-run` refusent trois espaces de suite et plus de 500 caractères. Test. |
| J3 | Info | L'essai à blanc d'une commande `sudo apt-get …` lance `sudo -n apt-get -s` sans accord. | Accepté : simulation seulement, aucune option `-o` admise, aucun script de paquet exécuté ; le compte n'a sudo que là où l'exploitant l'a donné. |
| J4 | Résiduel | La porte « simulée dans l'heure » repose sur le journal du compte, qu'une commande approuvée peut réécrire (G7 de la trentième passe). | Rappelé : chaque lancement reste approuvé un par un ; la porte garantit que la personne a vu l'essai, pas l'intégrité du journal. |

Fabrique d'équipe et audit de l'audit relus sans nouveau constat : une relecture n'est retenue que d'un enfant direct au
rôle `staffing/reviewer` créé par le maître ; un rôle d'équipe reprend les règles du maître pour chaque commande (accord
compris) et ne reçoit de secret que d'une règle identique de son modèle `from` ; un exercice ne peut jamais être validé
(409, même forcé) ; un rôle d'essai est construit comme un rôle d'équipe ; les routes gardent leurs portées (`read`,
`message` pour les exercices, `approve` pour les décisions et les essais).

### Trentième passe (2026-12-18) : le paquet `debian` (décision 71)

Passe faite par l'auteur du code (une revue indépendante reste à faire), en tenant pour hostiles le modèle de l'agent,
ce que les machines impriment et le contenu du dépôt lu.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| G1 | Haute | Un argument pris pour une option de ssh (`-oProxyCommand=…`) aurait lancé une commande sur la machine de l'agent. | ✅ Machine et chemin validés par motif (jamais de `-` en tête), `--` avant l'hôte ; arguments distants cités un par un. Test. |
| G2 | Haute | L'essai à blanc d'une commande composée (`apt-get install x; rm …`) aurait exécuté la suite. | ✅ Essai seulement pour une commande simple (caractères fermés), options d'apt sur une liste ; sinon « pas d'essai à blanc », dit à la personne. Test. |
| G3 | Haute | `debian-run` appelé sans simulation, ou sur une variante de la commande simulée. | ✅ Empreinte SHA-256 de la commande exacte, simulation de moins d'une heure et plus récente que le dernier lancement ; une ligne, imprimable, sans espace en bord (montrée fidèlement dans l'approbation). Test. |
| G4 | Moyenne | Lecture d'un secret de la machine d'admin (clés S3, clés ssh, jetons). | ✅ Racines fermées, chemin résolu (liens) puis revérifié, noms de clés et de secrets refusés. Test (lien vers `/etc/passwd`, fichier `.key`). |
| G5 | Moyenne | La clé ssh visible sur la ligne de commande ou laissée sur le disque. | ✅ Fichier 0600 dans un dossier temporaire privé, effacé à la sortie ; jamais en argument. Test. |
| G6 | Moyenne | Une nouvelle machine acceptée sans vérification de sa clé d'hôte (homme du milieu). | ✅ `StrictHostKeyChecking=yes` côté agent et côté machine d'admin ; une clé inconnue est signalée à la personne. |
| G7 | Résiduel | Une commande approuvée agit avec tous les droits du compte ; le journal est dans ce compte, donc modifiable par une commande approuvée. | Accepté : l'approbation est la garde, le `sudo` étroit la limite (guide) ; le journal du maître garde chaque approbation hors d'atteinte. |

### Trente-deuxième passe (2026-12-19) : l'installation en une commande, la machine d'admin (décision 73)

Passe de l'auteur (revue indépendante à faire). Hypothèses : les VM sont neuves, la machine qui lance le script est à
la personne ; ce que les machines impriment est lu comme donnée.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| I1 | Haute | Les jetons (git, Claude Code) en argument d'une commande ssh auraient été visibles par `ps` sur le maître, et dans l'historique. | ✅ Entrée standard de ssh seulement ; test qui refuse un jeton sur une ligne `ssh`/`on "$master"`. |
| I2 | Haute | Une règle `sudo` trop large (`systemctl edit`, un shell, un éditeur) donnerait root à toute commande approuvée de travers. | ✅ `systemctl` limité à `restart`/`status`, liste de programmes refusés (shells, éditeurs, `cp`, `tee`, `find`, `env`…), chemins absolus, `visudo -cf` avant de poser le fichier. Test. Résiduel : `apt-get` peut lancer des crochets en root ; l'approbation de la commande exacte reste la garde (dit à la personne par le script). |
| I3 | Moyenne | Des arguments mal formés (`--master 'root@h;id'`, `--from '$(id)'`) injectés dans les commandes distantes. | ✅ Cibles, adresses et chemins validés par motif avant toute connexion ; la clé publique validée (ed25519) avant d'être citée. Test. |
| I4 | Moyenne | Un échec à mi-chemin (`--sudo` refusé) laisserait un compte et une clé posés. | ✅ Tout `fleet-admin-host.sh` est vérifié avant le premier changement. Test. |
| I5 | Moyenne | `fleet.env` lisible un instant ou à moitié écrit. | ✅ Écrit 0600 dans un fichier temporaire puis renommé ; noms de réglages validés, retour chariot refusé. Test. |
| I6 | Basse | `--from auto` demande l'adresse publique du maître à un service extérieur (api.ipify.org). | Facultatif et dit dans l'aide ; `--from <adresse>` pour s'en passer. |
| I7 | Basse | La copie de `~/.ssh/config` de la personne peut nommer ses fichiers de clés ou des commandes (`ProxyCommand`). | Signalé par le script ; le compte `fleet` ne peut pas lire les clés de la personne (droits du fichier). |
| I8 | Info | La clé propre au compte `fleet` doit être acceptée par les machines du parc : à déployer par la personne. | Affichée par le script ; `--key` pour reprendre une clé existante. |

### Trente et unième passe (2026-12-18) : registre des rôles, exercices pièges, essais A/B (décision 72)

Passe de l'auteur (revue indépendante à faire), mêmes hypothèses que la vingt-neuvième.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| H1 | Moyenne | Un exercice reconnaissable fausserait le score (le maître ou le relecteur le traiteraient à part). | ✅ Même forme, même auteur affiché, même ligne de journal que les vraies ; la marque n'est servie que par l'API à la personne (`drill`), jamais par `team_view`. Test. |
| H2 | Moyenne | Un exercice validé aurait installé un rôle piégé. | ✅ `decide` refuse toute proposition exercice (409), même forcée. Test. |
| H3 | Moyenne | Un essai A/B qui contourne la règle des secrets. | ✅ Le rôle d'essai est construit comme un rôle d'équipe (commandes installées, secrets seulement par son modèle) ; adopté, il remplace l'ancien par une version de plus, en une transaction. Test. |
| H4 | Basse | Demander des exercices en boucle coûte des jetons. | Même portée et même plafond que les missions (`message`, missions simultanées bornées) ; 1 000 exercices gardés. |
| H5 | Basse | Le registre croît sans fin. | ✅ 20 000 agents gardés. |
| H6 | Info | Les compteurs viennent du journal et des jetons annoncés par chaque branche : une branche compromise peut fausser ses propres chiffres. | Noté : le tableau de bord mesure, il ne prouve pas ; un relecteur et la personne lisent aussi les fils (revue du mois). |

### Vingt-neuvième passe (2026-12-18) : la fabrique d'équipe (décision 70)

Passe faite par l'auteur du code (pas un relecteur indépendant : une revue indépendante reste à faire, comme pour les
passes 27 et 28), en tenant pour hostiles le modèle de n'importe quel agent, le contenu d'une proposition et une
branche entière de l'arbre.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| F1 | Haute | Le rôle d'un agent profond est décrit par l'arbre que sa branche envoie : une branche compromise pouvait se dire `staffing/reviewer` et rendre un avis. | ✅ Seul un enfant direct que le maître a créé avec ce rôle (rôle tenu par le maître) rend un avis retenu ; jamais le maître, jamais l'auteur. Test `tests/teams.rs`. |
| F2 | Haute | Un rôle d'équipe aurait pu apporter une commande arbitraire ou des droits. | ✅ Champs fermés (`deny_unknown_fields`) ; commandes = noms de commandes de paquets installés, résolues sur les règles du maître ; ni dossier, ni droit, ni secret ; un enfant reçoit un rôle d'équipe par `roles_for_child`, borné par ses propres commandes et secrets. |
| F3 | Moyenne | Un secret attaché à un rôle de paquet pouvait passer à un rôle d'équipe. | ✅ Seulement pour une commande partagée avec son modèle (`from`), et seulement après validation par la personne, qui voit `from` ; toute autre commande sans secret ni variables. Test. |
| F4 | Moyenne | Une proposition approuvée sans relecture. | ✅ Refusée (409) sauf `force` dit par la personne ; une proposition avec problèmes (commande, modèle ou rôle à retirer inconnus) n'est jamais appliquée. |
| F5 | Moyenne | Décider sans jeton `approve`. | ✅ `POST /api/teams/proposals/<id>` exige `approve` ; `read` et `message` refusés (test). Une décision ne se prend qu'une fois. |
| F6 | Basse | Un paquet nommé `team` aurait masqué ou imité les rôles d'équipe. | ✅ Nom réservé à l'installation. |
| F7 | Basse | Une proposition lue comme une consigne par le maître ou le relecteur. | ✅ `team_view` l'encadre comme matière, pas consigne ; journal borné à 20 000 caractères pour ce seul genre, 200 propositions gardées. |
| F8 | Info | Un enfant reçoit les rôles d'équipe à sa création ; un rôle retiré ensuite reste chez les enfants déjà créés jusqu'à leur arrêt. | Noté comme limite. |

### Vingt-huitième passe (2026-12-18) : revue indépendante des versions 0.42.0 à 0.48.1 (décisions 62 à 67)

Relecteur qui n'a pas écrit le code, sur le diff 23d7e62..58c8a49 (paquets `assistant`, `infra`, `publish`, `code`,
`scripts/setup`, `src/pack.rs`), en tenant pour hostile toute valeur choisie par le modèle. Aucune faille exploitable
trouvée. Tenu : les adresses et jetons ne viennent que de l'exploitant (`SAFE_ENV`, redirections refusées) ; les
arguments du modèle sont bornés par motif ou par `{read}` ; les destinataires de `mail-campaign` ne viennent que des
listes de l'exploitant, en-têtes sur une ligne ; les règles par projet du paquet `code` ne dépendent d'aucun argument du
modèle, jetons hors de portée du modèle dans la session ; `open-pr.js` n'envoie le jeton qu'à l'hôte du dépôt ; la sortie
d'`infra-*` ne peut pas forger une ligne « Proposed action: » (retours à la ligne aplatis). Notes de robustesse, sans
effet de sécurité : `infra-state` sur un `packages_count` non numérique, `assistant-library` sur une réponse en liste.
Côté assistant, même revue (1.214.0) : la recherche en mode « demande pour chaque fichier » rendait des extraits sans
demander (corrigé), l'outil `visibility` n'était pas compté comme source écrite par d'autres (corrigé).

### Vingt-septième passe (2026-12-17) : revue indépendante des versions 0.32.0 à 0.34.0 (décisions 52 à 54)

Revue indépendante (relecteur qui n'a pas écrit le code, lecture du code et non des conclusions
de l'auteur), avec preuves sur la faille critique. Tenu : chaque route a sa portée ; jetons de
244 bits aléatoires, empreintes seulement, comparaison en temps constant, fichier privé ; accord
à usage unique, programme revérifié, accord qui ne se perd pas en descendant ; SQL paramétré,
tables bornées ; missions et messages encadrés par le nonce ; un jeton `message` n'atteint
aucune route d'administration ; entrées du paquet `code` vérifiées, secrets hors des lignes de
commande et de `docker inspect`.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| K1 | Critique | Paquet `code` : le modèle possédait `.git/config` du dépôt dans lequel root poussait ensuite ; `pushInsteadOf` ou `pushurl` envoyaient la poussée, et le jeton git, ailleurs (reproduit). Un process laissé par le modèle pouvait aussi changer la configuration pendant que root travaillait. | ✅ Root ne fait plus jamais tourner git dans l'arbre du modèle : copie nue à root (700), travail rendu en paquet (`git bundle`) relu comme une donnée, poussée depuis la copie de root ; git de root sans configuration système ni globale ni crochet ; tous les process du compte de l'agent tués avant ; `askpass` ne répond qu'à l'hôte du projet. `tests/code_pack.rs` rejoue l'attaque (échoue avant le correctif). |
| K2 | Moyenne | Ce que la personne approuve n'est pas forcément ce qui tourne : arguments au-delà de 64 ou de 500 caractères coupés, caractères de contrôle ôtés à l'affichage, mais lancés tels quels. | ✅ Une demande qui ne se montre pas telle quelle est refusée sans être posée ; arguments affichés en JSON au journal ; test unitaire. |
| K3 | Moyenne | Une seule branche pouvait occuper les 50 places d'attente pendant une heure. | ✅ 5 demandes en attente au plus par enfant, à chaque niveau de l'arbre. |
| K4 | Moyenne | Un parent intermédiaire compromis peut répondre « oui » à son enfant sans que le maître l'ait dit. | 📌 Limite dite : un parent a déjà autorité sur sa branche (D4). Signature du maître sur `(id, empreinte de la commande, décision)` : à faire. Le chemin `via` est maintenant au journal. |
| K5 | Moyenne | Paquet `code` : le jeton de Claude Code est dans l'environnement du modèle, réseau ouvert ; les refus de `managed-settings.json` se contournent (`env git push`). | 📌 Dit dans le guide et `DESIGN.md` : ces refus sont une aide, pas une barrière. ✅ Sorties réseau sur liste (v0.36.1, `CODE_EGRESS_HOSTS`, en option) : pare-feu du conteneur (compte de Claude Code limité à la boucle locale, sans serveur de noms) et mandataire qui n'ouvre de tunnel que vers les hôtes listés. Test qui rejoue (`a_restricted_session_reaches_only_its_listed_hosts`, échoue sans le pare-feu). Le jeton de Claude Code reste dans le conteneur, et `api.anthropic.com` reste joignable. |
| K6 | Basse | Un jeton retiré continuait de recevoir le flux SSE ; un ajout puis un retrait dans le même tic d'horloge passait inaperçu. | ✅ Le flux s'arrête au prochain évènement ; le cache suit aussi la taille et l'inode. |
| K7 | Basse | Un jeton pouvait s'appeler `owner` et passer pour le jeton du maître. | ✅ Nom réservé ; test unitaire. |
| K8 | Basse | Deux `code-start` simultanés passaient tous deux le plafond ; les conteneurs créés non démarrés n'étaient pas comptés. | ✅ Verrou, et décompte des conteneurs créés, en marche ou en redémarrage. |
| K9 | Basse | `approval` d'une commande de paquet n'était pas recopié dans une règle de cible explicite (pas de contournement : `check_grant` le tenait). | ✅ Recopié (une cible peut en ajouter, jamais en ôter). |
| K10 | Basse | Fichier `__pycache__` commité dans le paquet `inventory`. | ✅ Retiré, ignoré. |
| K11 | Basse | Une mission laissée par un redémarrage occupait une place pour toujours ; le plafond quotidien `claude` repart à zéro au redémarrage. | ✅ Mission close `expired` après sept jours. 📌 Plafond quotidien en mémoire : dit. |

### Vingt-sixième passe (2026-12-17) : jetons à portée, missions, dépense, accords (décision 52)

Relecture par l'auteur des changements ; la revue indépendante est la vingt-septième passe.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| J1 | Haute | Un seul jeton donnait tout : un assistant compromis pouvait poser une clé, activer un modèle, lire les secrets. | ✅ Portées `read` < `message` < `approve` < `admin`, vérifiées route par route ; test qui rejoue chaque route interdite (`tests/access.rs`). |
| J2 | Moyenne | Un fichier de jetons inscriptible par un autre compte permettrait d'en ajouter un. | ✅ Fichier refusé s'il n'est pas un fichier ordinaire privé ; empreintes seulement ; test. |
| J3 | Moyenne | Un parent qui recopie une règle sans `approval` ferait tourner la commande sans accord. | ✅ L'accord ne se perd pas en descendant (`check_grant`) ; test unitaire et test de bout en bout. |
| J4 | Moyenne | Un enfant pourrait inonder la personne de demandes d'accord pour des commandes qu'il n'a pas. | ✅ Chaque parent vérifie que l'enfant détient cette commande sous accord ; 50 demandes en attente au plus. |
| J5 | Moyenne | Un « oui » donné pour une demande pourrait valoir pour une autre. | ✅ Un accord vise un identifiant, une seule fois ; il n'est attendu que par le lancement qui l'a demandé ; programme revérifié après. |
| J6 | Basse | Le texte de la demande (raison, arguments) vient d'un agent : il peut chercher à convaincre. | 📌 Montré tel quel, nettoyé et borné ; l'assistant doit le lire comme une donnée (R172). |
| J7 | Basse | La dépense d'une mission inclut le travail des autres missions qui tournent en même temps. | 📌 Dit dans l'API et ici : borne haute. |
| J8 | Information | L'accord est tenu par le process de l'agent qui lance la commande, comme les autres contrôles : un process d'agent remplacé sur une machine compromise n'en tient aucun. | 📌 Même limite que D4/D5. |

### Vingt-cinquième passe (2026-11-29) : `/api/catalogue`, l'étagère lue par le maître, les nouvelles pages (décision 51)

Revue indépendante avant publication. Tenu : la route est derrière le même jeton que les autres
et ne change rien ; la lecture se fait hors du fil asynchrone ; tubes et périphériques sans
effet ; noms, identifiants, versions et états en listes fermées ; revue sans caractère de
contrôle ni bidi ; destinations sans compte, port, clé ni montage ; secrets par leur nom
seulement ; aucun `dangerouslySetInnerHTML`, liens toujours en `#…`, paramètres d'adresse
seulement comparés à des valeurs connues ; aucun pouvoir nouveau pour le maître ni les agents.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| O1 | Moyen | Une lecture pouvait coûter des dizaines de Mio et parcourir un dossier sans borne, à chaque rafraîchissement de chaque page ouverte. | Corrigé : noms regardés bornés avant le filtre, 200 entrées et 256 Kio de revues en tout, lecture gardée dix secondes sous verrou. Test `a_crowded_shelf_is_cut_and_says_so`. |
| O2 | Moyen | L'interface affirmait ce qu'un agent prétend (« ce paquet exact est installé », « la revue l'a rangé ») : l'identifiant n'est pas recalculé, et tout agent qui écrit sur l'étagère peut forger un verdict. | Corrigé : la fiche dit que rien n'est vérifié ni en service ; le commentaire de la configuration le dit aussi. Recalcul de l'empreinte par le maître : non fait, noté. |
| O3 | Bas | Un dossier remplacé par un lien pendant la lecture faisait lire ailleurs. | Réduit : une entrée dont le chemin n'est plus canonique après lecture n'est pas montrée (la fenêtre n'est pas fermée ; noms de fichiers fixes, sortie vue du seul détenteur du jeton). |
| O4 | Bas | Un fichier à plusieurs noms (lien physique) était lu comme revue. | Corrigé : refusé. Même test. |
| O5 | Bas | Des noms en surnombre pouvaient cacher une proposition. | Corrigé : `truncated` rendu et affiché. |

### Vingt-quatrième passe (2026-11-29) : les fichiers pris par un parent chez son enfant (décision 50)

Revue indépendante avant publication, avec preuves par tests temporaires. Tenu : rien n'est
écrit hors des dossiers inscriptibles du parent ni dans ses dossiers réservés ; un enfant ne
répond pas pour un autre ; mémoire et disque du parent bornés ; fichiers reçus jamais
exécutables ; côté enfant, tubes, périphériques et `/proc` sans effet, droits revérifiés à la
liste et à la lecture.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| N1 | moyen | Un lien posé par l'enfant sous la destination pendant le transfert (dossier partagé, conteneur) faisait écrire le parent à côté, dans un autre de ses dossiers inscriptibles ; le nettoyage laissait ces fichiers en disant « rien n'est gardé ». Prouvé. | ✅ `write_received` : chaque niveau et chaque fichier doit être exactement à son nom sous la destination, dossier réel, créé par le transfert ; test `a_received_file_never_follows_a_planted_link`. |
| N2 | moyen | Un enfant qui répond un octet à la fois, juste sous le délai, retenait le tour de son parent indéfiniment. | ✅ Morceaux entiers seulement ; délai sur tout le transfert (120 s + 1 s par 256 Kio). |
| N3 | bas | Texte choisi par l'enfant (nom de fichier, refus) rendu au modèle du parent comme une erreur de son propre outil. | ✅ Les erreurs donnent le rang dans la liste, jamais le nom ; le refus de l'enfant est cité, raccourci, dit « paroles d'un autre agent ». |
| N4 | bas | « Rien d'existant n'est remplacé » tenait à un contrôle puis une écriture : un autre écrivain du même dossier pouvait être écrasé, ou son dossier supprimé au nettoyage. Prouvé pour le fichier. | ✅ Création exclusive du fichier ; le dossier de destination doit être créé par l'appel ; on ne nettoie que ce qu'on a créé. |
| N5 | bas | Lister un dossier contenant un dossier réservé remontait un nom de fichier de celui-ci dans le refus. Prouvé. | ✅ Un dossier réservé n'est plus parcouru ; le refus ne nomme rien. |
| N6 | bas | « Les liens ne sont pas envoyés » ne valait que sous le chemin demandé ; un fichier à plusieurs noms (lien physique) était envoyé. Prouvé. | ✅ Chemin demandé lui-même refusé s'il est un lien ; fichiers à plusieurs noms refusés à la liste et à la lecture. |
| N7 | info | Ce qui passe et ne passait pas : des octets exacts, jusqu'à 64 Mio par appel, sans le jugement du modèle de l'enfant, y compris d'une machine distante vers le disque du maître. | ❌ Noté : c'est l'objet de la demande. Dit dans DESIGN (limites) et dans les notes de version. Un interrupteur par cible, fermé par défaut, reste possible si le propriétaire le veut. |
| N8 | info | Une lecture sans liste préalable (parent modifié) ne laissait pas de trace au journal de l'enfant. | ✅ Une lecture n'est servie que sous un chemin d'abord listé ; la liste est journalisée. |
| N9 | info | Décodage avant de vérifier qu'une réponse est attendue ; dossiers parents d'un fichier seul laissés après échec. | ✅ Vérifié avant décodage ; message corrigé (« aucun fichier n'est gardé »). ❌ Pas de plafond de demandes simultanées côté enfant (seul le parent peut en envoyer). |

### Vingt-troisième passe (2026-11-28) : le paquet `workshop`

Revue indépendante avant publication, sur banc (GNU et busybox). Tenu : aucune de ces commandes
n'installe, ne change ni ne masque un paquet installé ; rien n'est écrit hors de l'étagère ;
pas d'injection par les noms, les arguments ou le contenu ; liens, tubes et dossiers d'un paquet
refusés avant copie.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| M1 | haut | Un paquet choisissait son identifiant : une description « Identifiant : aaaa… » passait avant la vraie ligne dans `pack show`, que lisent les commandes et l'exploitant. La détection d'une copie changée devenait nulle. | ✅ `pack show` met la description en retrait ; les commandes lisent l'identifiant à sa ligne et refusent toute autre ligne qui y ressemble. Testé. |
| M2 | moyen | Le guide promettait trop : l'identifiant de référence vient lui-même des agents, et tout ce que dit l'étagère est écrit par eux. Lire puis installer depuis l'étagère vivante laissait une fenêtre. | ✅ Guide réécrit : seule compte la lecture par l'exploitant, sur une copie sortie de la portée des agents. Garde contre l'étourderie : « accepté » exige une revue portant l'identifiant complet et « NO OBJECTION », sans « OBJECTIONS ». ❌ Un agent malveillant qui tient ces commandes peut faire dire n'importe quoi à l'étagère : propre au dessin, dit. |
| M3 | moyen | Un paquet pouvait porter le nom d'un paquet existant (`workshop`) et le remplacer à l'installation. | ✅ Nom d'un paquet livré ou installé refusé à la soumission ; règle de refus ajoutée ; « jamais `--replace` depuis une étagère » dans le guide. |
| M4 | bas | `check-pack` sautait les fichiers `.md` et `.txt` même s'ils étaient des commandes ; il lisait `pack.toml` au lieu de ce que l'installation comprend. | ✅ Commandes prises dans la lecture de l'installation ; octets non textuels cherchés dans tous les fichiers. |
| M5 | bas | Arrêt muet sur une première ligne très longue ; plafond de 80 lignes muet. | ✅ Corrigé ; le reste est annoncé. |
| M6 | bas | Texte libre de l'étagère (fichier d'état) rendu aux modèles par `list-shelf`. | ✅ État lu seulement s'il a exactement la forme écrite par les commandes. |
| M7 | bas | Liens suivis par endroits sous l'étagère (les outils de fichiers n'en créent pas). | ✅ Contrôles ajoutés ; état et revue recréés, jamais écrits à travers un lien. ❌ Courses entre contrôle et usage : propres au shell, notées. |
| M8 | bas | `pack.lock` hors de l'identifiant ; noms d'entrées et dossier `accepted` confondus. | ✅ `pack.lock` refusé ; entrées sous `submitted/`. |
| M9 | info | Dossier temporaire à tenir hors des dossiers des agents ; tailles ; sortie trop longue ; consignes du catalogue (relecteur muet = objection, identifiant exigé) ; règles de relecture manquantes (commandes d'un autre paquet, secrets, processus laissés, imitation d'une sortie d'outil). | ✅ Corrigés ou dits dans le guide. |

### Vingt-deuxième passe (2026-11-28) : le paquet `task`, les fichiers de rôle, les commandes d'un autre paquet

Revue indépendante avant publication, sur banc (Docker local, serveur ssh local, aucun service
extérieur). Tenu sous essai : aucune valeur d'un modèle n'atteint une option de docker, la ligne
de commande ou la configuration de ssh ; la clé n'apparaît ni dans les arguments, ni dans le
contexte, ni dans le conteneur ; liens, tubes, périphériques et bit setuid ne passent ni à
l'aller ni au retour ; `role_file` ne rend que les fichiers du rôle de l'agent, revérifiés, et
n'écrit que là où `write_file` écrirait ; une commande d'un autre paquet ne s'obtient
qu'installée, et son secret que si l'exploitant le lie au rôle.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| L1 | haut | Une exécution tuée (échéance, arrêt de l'agent) laissait son conteneur en marche sans limite, et `timeout` de coreutils sortait du groupe de processus tué : la construction continuait. La clé ssh décodée restait sur disque. | ✅ `timeout --foreground` ; chaque exécution retire les conteneurs de tâches de plus de vingt minutes et les restes de plus de trente ; durée d'une exécution ramenée à dix minutes, sous l'échéance ; la clé ne touche plus le disque (voir L8). Rejoué : après un arrêt forcé, plus aucun processus ni clé, conteneur retiré par l'exécution suivante. |
| L2 | haut (selon la disposition) | Une commande à `{read}` ou `{write}` reçoit un dossier entier : si un dossier interdit (état du maître, paquets) est dessous, `build-task` le copiait dans une image, et `run-task` le rendait lisible. | ✅ Règle générale dans `policy.rs` : un argument `{read}`/`{write}` qui contient un chemin interdit est refusé, pour toute commande. Testé. |
| L3 | moyen | Le retour des fichiers suivait un lien (ou un lien physique) déjà présent dans le dossier de l'agent : écriture hors du dossier. | ✅ Ce qui gêne un fichier de la tâche (lien, fichier à plusieurs noms) est retiré avant la copie ; un échec de copie ne fait plus perdre la sortie. Rejoué, aussi sous busybox. |
| L4 | moyen | Le refus de `# syntax=` se contournait de trois façons (BOM, `//`, première ligne JSON). | ✅ Les trois formes refusées. Rejoué. |
| L5 | moyen | Une construction lit toutes les images de ce Docker, les adresses web que sa machine seule atteint (la sienne comprise), sans borne de disque ni de mémoire. | ❌ Propre à un Dockerfile libre : dit dans le guide, d'où la machine à part. |
| L6 | moyen | Sans clé reçue (secret non lié, désactivé, périmé), les constructions retombaient en silence sur le Docker du maître. | ✅ Le mode local est un choix écrit (`TASK_SSH_KEY` valant `this-machine`) ; sans réglage, refus. |
| L7 | moyen | Un seul espace de noms d'images : un agent sans réseau pouvait remplacer l'image qu'un rôle à réseau lance. | ✅ Images à part pour les rôles à réseau (`talixio-nettask-`). Entre agents de même sorte, les noms restent partagés : dit dans le guide. |
| L8 | bas | La clé ssh décodée restait dans un fichier temporaire le temps de l'exécution. | ✅ Chargée dans un agent ssh propre à la commande, en mémoire ; fichier seulement si `ssh-agent` manque. |
| L9 | bas | Le volume de travail du conteneur n'est pas borné en taille pendant l'exécution. | ❌ Noté dans le guide (seul le retour est borné, à 200 Mio). |
| L10 | bas | Les fichiers d'un rôle sont lisibles par tout agent qui peut créer ce rôle. | ✅ Dit (rien de confidentiel dans ces fichiers) ; la formulation « personne d'autre » retirée. |
| L11 | bas | Un rôle « tâche préparée » n'est pas plus étroit que `task/worker`. | ✅ Dit dans le guide. |
| L12 | info | Commande nommée deux fois dans un rôle ; secret lié au nom d'un rôle d'un autre paquet, gardé si ce paquet est remplacé ; retirer `task` sous un paquet qui en dépend empêche le démarrage (refus, voulu). | ✅ Doublon refusé. ❌ Les deux autres notés. |

Vu aussi pendant les corrections : sous busybox (image du maître), la sortie d'une tâche était
brouillée par `tr` ; corrigé, y compris dans `build-image` (paquet `docker` version 2).

### Vingt et unième passe (2026-11-28) : le paquet `docker`, les cibles à paquets, la durée d'une commande

Revue indépendante avant publication (lecture du code, et `build-image` exécuté sur une copie
avec un faux `docker`). Aucun constat critique ni haut. Tenu : par `build-image`, un modèle ne
choisit ni le Dockerfile, ni le contexte, ni le nom de l'image, ni une option de docker, ni un
autre programme ; `packs` ne donne à une cible que des commandes installées ; le socket Docker
reste refusé aux conteneurs d'agents.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| K1 | moyen | L'exemple montait tout `work/audits` en écriture dans chaque conteneur : deux audits n'étaient séparés que par le contrôle de l'agent, alors que le conteneur existe pour le cas où git ou python cède devant un dépôt hostile. | ✅ Montage `per_agent` : chaque conteneur ne reçoit que les dossiers accordés à son agent (essayé pour de vrai). Reste dit dans l'exemple : le conteneur a le réseau (il doit cloner), donc ce qui le prend peut faire sortir ce que cet audit détient et demander le jeton de lecture de son chef ; ne donner à ce jeton que la lecture de ce qu'on audite. Réseau à sortie restreinte : ❌ pas fait. |
| K2 | bas | `timeout` était le seul champ d'une règle pris tel quel dans la demande du modèle : une commande pouvait retomber à 120 s (ou y monter depuis moins). | ✅ Toujours repris de la règle du parent, comme l'empreinte. |
| K3 | bas | Une construction tuée à l'échéance laissait son dossier temporaire chez le maître. | ✅ `timeout` interne sous la limite, et ménage des restes de plus d'une heure. |
| K4 | bas | Une image n'est jamais rafraîchie (outils figés à la première construction) et une image tenant un agent d'une autre version démarrait sans rien dire. | ✅ Le maître refuse une image d'une autre version (étiquette `talixio.agent`). Rafraîchir les outils : dit dans le guide, à la main. |
| K5 | bas | L'image recevait tout le dossier des paquets, fichiers cachés et restes compris. | ✅ Seuls les paquets installés ; dit dans le guide que tout paquet installé entre dans toute image. |
| K6 | bas | Le client docker lisait sa configuration et ses greffons dans le dossier personnel du maître. | ✅ Configuration vide, propre à chaque construction. |
| K7 | info | Dossier de paquet qui serait un lien ; `LC_ALL` ; `TALIXIO_AGENT` posé avant les secrets ; `packs_dir` passant par un lien ; formulations du guide. | ✅ Corrigés. |
| K8 | info | Le Dockerfile n'est pas revérifié par empreinte à l'usage (seuls les programmes le sont) : ne compte que si le dossier des paquets devient inscriptible après le démarrage. Un Dockerfile mal terminé avale la fin ajoutée (le lancement échoue alors). | ❌ Noté. |

### Vingtième passe (2026-11-28) : le paquet `notify` (`send-mail`, `send-webhook`)

Revue indépendante avant publication, sur banc (faux serveur de courrier chiffré et faux salon
locaux, aucun service réel contacté). Aucun constat critique ni haut. Tenu sous essai : pas
d'injection d'en-tête par le sujet ni par le nom du fichier, enveloppe toujours égale à la liste
de l'exploitant, jamais de mot de passe avant le chiffrement, certificat vérifié avant tout envoi,
redirections et mandataires ignorés, adresses ressemblantes refusées, liens, tubes et fichiers
trop gros refusés, adresse secrète jamais affichée.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| N1 | moyen | Un lien écrit par l'agent dans le titre ou le texte était publié tel quel : un salon va chercher les liens qu'il montre (aperçus, images), donc l'agent choisissait un tiers qui recevait ce qu'il avait mis dans l'adresse. | ✅ Aperçus coupés (Slack, Discord), notations de lien masqué et d'image cassées (Discord, Teams), chevrons échappés (Teams), plus aucun lien actif dans le titre. Le comportement des vrais salons n'est pas essayé. |
| N2 | moyen | Le type de la pièce jointe venait du nom du fichier : `.eml` s'affichait comme un message transféré, `.ics` comme une invitation, d'autres donnaient un courrier mal formé. | ✅ Liste courte de types admis ; le reste part en octets bruts. |
| N3 | bas | Un mot encodé (`=?utf-8?…?=`) dans le sujet faisait afficher des caractères que le nettoyage n'avait pas vus. | ✅ Cassé avant l'envoi. |
| N4 | bas | Erreurs non prévues affichées avec la trace Python (dossier donné pour fichier, réponse HTTP mal formée, hôte ou port mal écrit). | ✅ Vérifié avant ; toute autre erreur ne donne que son genre. |
| N5 | bas | Seul le mot de passe littéral était masqué dans la réponse du serveur (pas sa forme base64). | ✅ Plus aucun mot du serveur n'est affiché : code et genre de l'erreur seulement. |
| N6 | info | Les erreurs montraient à l'agent des réglages (adresses refusées, nom d'hôte). | ✅ Même traitement que N5. |
| N7 | info | Un serveur de courrier qui répond au compte-gouttes tenait la commande jusqu'à l'arrêt par le maître. | ✅ Limite de 100 secondes dans la commande. Ajoutés : date et identifiant du message, titre par défaut si vide. |
| N8 | info | `{read}` est vérifié puis le fichier rouvert par son chemin : course possible pour qui pourrait créer un lien dans un dossier parent. Commun à toutes les commandes `{read}` ; aucun outil d'agent ne crée de lien. | ❌ Noté. |

### Dix-neuvième passe (2026-11-28) : `new-report`, `build-report` et la page HTML du rapport

Revue indépendante avant publication, sur banc : parties et titres hostiles, 1,7 million de
compositions aléatoires passées au rendu avec une liste blanche de balises, page chargée dans
Chromium (aucune requête, aucun script, aucun événement). Conclusion : aucun texte d'un agent
n'arrive hors échappement dans `report.html` ; aucune sortie du dossier atteignable avec les
outils d'un agent. Le défaut réel était ailleurs : l'assemblage cachait au contrôle les
sections manquantes.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| H1 | moyen | Une partie supprimée, vidée, trop grosse ou remplacée par un lien devenait une phrase que `check-report` prenait pour du texte : plus de « EMPTY » (régression). | ✅ Ce qui manque est écrit entre chevrons, la forme que le contrôle lit comme vide ; marqueurs ajoutés au contrôle ; en-tête, résumé et parties trop grosses comptés manquants. |
| H2 | bas | Chaque partie était lue deux fois : `report.md` et `report.html` pouvaient différer si un agent écrivait pendant l'assemblage. | ✅ Une seule lecture. |
| H3 | bas | `report.md` garde le texte des parties tel quel (une image ou un lien y resterait actif dans un afficheur Markdown). | ✅ Dit par la commande et par le rôle : c'est `report.html` qu'on ouvre et qu'on envoie. |
| H4 | bas | Vérification puis réouverture d'une partie ; fichier temporaire rouvert s'il existait (lien dur). Non atteignable par un agent aujourd'hui. | ✅ Partie lue par un seul descripteur (`O_NOFOLLOW`, fichier ordinaire, taille bornée) ; fichier temporaire créé neuf (`O_EXCL`) ; `new-report` n'écrit que dans des fichiers neufs. |
| H5 | info | Espaces insécables et fines remplacées par « ? ». | ✅ Gardées comme espaces. |
| H6 | info | Texte sur la ligne d'ouverture d'un bloc de code absent de la page. | ✅ Gardé. |
| H7 | info | Le gabarit `report.md` du paquet n'est pas vérifié par empreinte au lancement (seul le programme l'est) : ne compte que si le dossier des paquets est inscriptible. | ❌ Noté. |

### Dix-huitième passe (2026-11-28) : `check-report` et les refus expliqués aux agents

Revue indépendante avant publication, sur banc (dépôts et rapports hostiles fabriqués, dépôt de
données construit comme par `fetch-repo`). Conclusion : rien de critique ni de haut ; ni
injection d'option vers git, ni lecture hors de l'arbre commité, ni exécution. La faiblesse
réelle : le contenu du dépôt pouvait se faire passer pour une ligne de verdict du contrôle, et le
contrôle pouvait être sauté ou tué sans le dire. Les messages de refus (`check_exec`,
`check_grant`, budget dans les consignes) ne montrent à un agent que ses propres règles.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| R1 | moyen | Un chemin suivi contenant un saut de ligne forgeait des lignes « exists » ou « WRONG » entières (rejoué). | ✅ Noms non imprimables ou trop longs écartés de la liste ; tout fragment venu du dépôt ou du rapport passe par un nettoyage (une ligne, caractères imprimables, longueur bornée). |
| R2 | bas/moyen | Retour chariot, ESC, U+2028 dans une ligne citée ou un sujet de commit. | ✅ Même nettoyage. |
| R3 | bas | Le titre de section, pris au rapport, était imprimé tel quel entre crochets. | ✅ Seul le numéro de section est imprimé. |
| R4 | moyen/bas | Au-delà de 400 citations, le reste était ignoré sans le dire. | ✅ Compté et signalé comme un défaut. |
| R5 | bas/moyen | Expressions quadratiques : une ligne de 60 000 caractères coûtait une minute, et le contrôle ne rendait rien. | ✅ Ligne de plus de 2 000 caractères signalée et non lue ; l'expression des citations ne repart plus de chaque position. |
| R6 | bas | Erreur de mémoire en citant beaucoup de gros fichiers. | ✅ Un seul fichier gardé en mémoire à la fois. |
| R7 | bas | `HOME` vide ou relatif : dépôt de données cherché sous le dossier courant. | ✅ Refusé ; propriétaire du dépôt de données vérifié. |
| R8 | bas | Un chemin inventé passait pour existant si son nom de fichier était unique. | ✅ Un chemin plus court n'est admis que s'il termine un seul chemin suivi, à un « / ». |
| R9 | info | Plage : seule la première ligne est montrée (désormais dit) ; faux « EMPTY » sur un texte entre chevrons (seuls les marqueurs du gabarit comptent) ; mot en lettres hexadécimales pris pour un commit (écarté) ; commit hors de l'historique audité compté présent (il doit être un ancêtre du commit audité) ; code de retour de `ls-tree` ignoré (vérifié). | ✅ |

### Dix-septième passe (2026-11-28) : les secrets des commandes (décision 44)

Revue indépendante du code avant publication, sur banc (maître en mémoire, vrai paquet, vraies
demandes forgées sur le lien, `git credential fill`). Conclusion : aucun moyen trouvé pour un
modèle seul d'obtenir une valeur ; la faille principale était au niveau du lien, pour un
process d'agent compromis. Neuf constats.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| S1 | moyen | Un agent qui relaie pouvait annoncer n'importe quel rôle pour un agent inventé, avec sa propre clé, et lire la valeur (rejoué). | ✅ Une demande relayée n'est admise que si l'enfant peut créer des agents et que le rôle est de ceux qu'il a pu donner (`roles_for_child`) ; rejoué dans `tests/security.rs`. (La présence de l'origine dans la descendance connue, d'abord exigée, a été retirée : l'arbre est déclaré par l'enfant et arrive après ses agents, d'où un refus à tort vu sur macOS.) Reste : un process compromis qui tient ces deux conditions obtient ce que sa descendance pourrait obtenir (noté). |
| S2 | moyen/bas | Le retrait d'un début de valeur en fin de sortie servait d'oracle (dit si un texte choisi commence la valeur). | ✅ Plus de recherche de préfixe : une sortie tronquée perd sa fin, sans condition ; une sortie entière n'est fouillée que pour la valeur exacte. |
| S3 | bas | Aucune limite sur les demandes de secrets ; rôle non borné ni nettoyé dans le journal. | ✅ 60 demandes par minute et par enfant ; champs bornés et refusés s'ils cachent un caractère. |
| S4 | bas | Liste des variables interdites par préfixe seulement (`HTTPS_PROXY`, `SSL_CERT_FILE`… pour un paquet nommé `https`, `ssl`) ; l'agent acceptait tout réglage d'accompagnement de forme correcte. | ✅ Les réglages permis sont portés par la règle (`ExecRule.env`) et filtrés ; liste allongée (`*_PROXY`, `SSL_`, `CURL_`, `OPENSSL_`, `GCONV_`, `MALLOC_`, `RES_`, `DOCKER_`, `AWS_`, `HTTP(S)_`). |
| S5 | bas | `fetch-repo` se fiait à la configuration du dépôt de données existant (si un agent pouvait écrire sous HOME). | ✅ Configuration réécrite à chaque lancement, propriétaire vérifié. Le dossier ne doit toujours être accordé à aucun agent. |
| S6 | bas | La valeur vit dans l'environnement de la commande et de ses enfants pendant le lancement : lisible dans `/proc/<pid>/environ` par un agent du même compte qui lit `/proc`. | ❌ Noté (limite) : pas de cloisonnement entre agents d'un même compte ; un conteneur par campagne. Piste : remise par un tube. |
| S7 | bas | Un secret survivait au remplacement de son paquet (même nom de commande, autre programme). | ✅ Le secret garde l'empreinte du programme ; si elle change, il n'est plus remis tant que l'exploitant ne l'a pas rouvert et enregistré (affiché dans la page). |
| S8 | info | Textes de la page trop affirmatifs (« jamais à un modèle », « effacé »). | ✅ Reformulés : ce qui est garanti (consignes, outils, journal, sortie telle quelle), où la valeur est gardée. Noté : une cible docker pilotant un démon distant compte comme locale. |
| S9 | info | `AUDIT_READ_URL` sans « / » final acceptait par le script un préfixe voisin (git, lui, ne donnait pas le jeton). | ✅ « / » final exigé. |

### Seizième passe (2026-11-28) : le paquet « audit » (décision 43)

Revue indépendante des quatre scripts, attaques rejouées (dépôts hostiles fabriqués, serveur
local, git 2.43). Neuf constats.

| # | Gravité | Constat | Traitement |
|---|---|---|---|
| F1 | critique | L'agent écrit dans son dossier, donc dans le `.git` du clone : `core.fsmonitor`, filtres, `core.worktree`, `insteadOf`, `gpg.program`, `alternates`… faisaient exécuter du code, écrire et lire hors des droits par les trois scripts (treize variantes rejouées). | ✅ Les données git sortent du dossier : `~/.local/state/talixio-audit/<empreinte du chemin>.git`, jamais dans un dossier donné aux agents (refusé sinon). `repo-git` et `repo-map` n'interrogent que ce dépôt-là, au commit extrait ; `blame` lit les objets. Rejoué : un `.git/config` posé dans le clone n'a plus d'effet. |
| F2 | critique (dès qu'un jeton existe) | Le jeton était offert à tout hôte que l'agent nomme. | ✅ `AUDIT_READ_URL` obligatoire avec le jeton : il n'est offert qu'à ce préfixe d'adresse (vérifié par le script, puis par git avec `credential.<url>.helper`), et n'existe que pour la commande réseau. |
| F3 | haut | `fetch-repo` reprenait tout dépôt existant sous `<dossier>/<nom>`, lien compris. | ✅ Seul un clone fait par `fetch-repo` (son dépôt à part existe, même adresse) est mis à jour ; sinon refus ; liens refusés. |
| F4 | moyen | `timeout` sortait git du groupe que le programme arrête. | ✅ `timeout --foreground`, 110 s ; un clone inachevé est retiré. |
| F5 | moyen | Ni mémoire ni taille bornées (une recherche montait à 11 Go). | ✅ en partie : mémoire bornée (2 à 4 Gio), fichiers de plus de 2 Mo comptés sans être lus, débit minimal, objets vérifiés. ❌ pas de quota sur la taille totale d'un clone. |
| F6 | bas | Un dépôt hostile faisait échouer `repo-map` (noms de fichiers, JSON inattendu). | ✅ listes en `-z`, structures vérifiées. |
| F7 | bas | Un fichier `HEAD` à la racine cassait `search` et `authors`. | ✅ `--` après la révision. |
| F8 | bas | Hôtes internes joignables (adresses en chiffres). | ✅ en partie : un nom avec une lettre et un point est exigé. Liste d'hôtes permis : avec les secrets (décision 44). |
| F9 | info | Motif dans `find`, réponse coupée sans le dire, clone tué à moitié. | ✅ |

Trouvé sain : premier clone d'un arbre hostile (rien ne s'exécute), liens de l'arbre non
suivis, redirections refusées, jeton absent des lignes de commande et des fichiers, validation
des adresses, noms, révisions et chemins. Non essayé : vrai serveur https hostile, systèmes de
fichiers insensibles à la casse, clone qui remplit le disque.

### Quinzième passe (2026-11-22) : l'écran des paquets (décision 41)

Revue indépendante, essayée dans un terminal sur des paquets hostiles. Garde du dossier en root,
nettoyage des erreurs et confirmation de base trouvés corrects. Deux constats hauts, quatre
moyens, six bas.

| Constat | Gravité | Traitement |
|---|---|---|
| Une partie du texte d'un paquet ne pouvait pas être atteinte à l'écran (défilement borné sur les lignes d'avant repli) : on installait ce qu'on n'avait pas pu lire. | haut | ✅ défilement borné sur les lignes affichées, d'une page moins une ligne ; l'écran dit « lu : n lignes sur m » puis « lu jusqu'au bout » (testé : tout le texte est atteignable à trois tailles). |
| Les caractères larges faisaient déborder une ligne, que la suivante recouvrait : texte masqué. | haut | ✅ tout ce qui s'affiche passe par `shown` : une colonne par caractère ; caractères larges, invisibles, de commande ou d'autres écritures deviennent « ? » (testé). Limite : un paquet écrit dans une autre écriture que latine se lit avec `pack show`, pas à l'écran. |
| Avec `--from`, le paquet était relu à l'installation : un tiers pouvait le changer entre la lecture et le « o ». | moyen | ✅ c'est le paquet lu et affiché qui est installé ; la marque se fonde sur son contenu, pas sur ce que la liste annonce. |
| Confirmation sans « o » délibéré : texte collé, touche tapée d'avance, Alt-o. | moyen | ✅ collage ignoré, file vidée une fois la question à l'écran, touches avec modificateur refusées (essayé : Alt-o ne confirme pas). |
| « ✓ installé » affiché à tort quand la vérification des paquets installés échouait ; compte rendu de l'action écrasé. | moyen | ✅ marque « ? » (inconnu), compte rendu gardé ; un paquet abîmé peut être retiré de l'écran (testé). |
| `clean` laissait passer des caractères invisibles (« étiquettes » U+E0000, sélecteurs, usage privé, U+00AD…) : un paquet pouvait porter des consignes que l'exploitant ne voit pas mais que l'agent reçoit. | moyen | ✅ ajoutés à `clean` (`src/lib.rs`) : un paquet qui en contient est refusé par `pack`, et ils sont retirés partout où un texte est nettoyé. |
| Fausses lignes fabriquées par des espaces insécables ; question coupée par un long chemin ; chemin non nettoyé ; avertissement « non signée » masqué par l'écran. | bas | ✅ espaces normalisés, question avant le chemin, tout passe par `shown`, la nature de la source est en tête d'écran. |
| Terminal non rendu après une panique. | bas | ✅ crochet de panique. Sur SIGTERM ou SIGHUP : ⬜ noté (`reset` le rend). |
| L'écran relit le dossier `--from` à chaque déplacement ; il se fige pendant un téléchargement. | information | ⬜ noté. |

### Quatorzième passe (2026-11-22) : le dépôt de paquets signé (décision 40)

Revue indépendante, essayée avec des dépôts en dossier. Signature, empreintes, ordre des contrôles
et traversée de chemin trouvés corrects. Un constat haut, trois moyens, sept bas.

| Constat | Gravité | Traitement |
|---|---|---|
| Avec `--key`, un dossier dont l'index avait été retiré était lu comme une source locale non signée, sans un mot (démontré). | haut | ✅ `--depot` et `--from` séparés ; `--key` exige `--depot` ; une source locale s'annonce « NON signée » (testé). |
| Un ancien index, toujours bien signé, remplaçait un paquet plus récent ; la date n'était ni montrée ni employée. | moyen | ✅ date affichée, futur refusé, retour en arrière refusé sauf `--allow-older` (testé). Gel et première installation : limites notées. |
| Séquences d'échappement dans le terminal par l'erreur d'analyse d'un `pack.toml` ou d'un index. | moyen | ✅ erreurs nettoyées, et toute erreur de la ligne de commande l'est à la sortie (testé). |
| `pack show --file` imprimait le fichier brut. | moyen | ✅ nettoyé. |
| Clé publique d'ordre faible acceptée : tout le monde sait signer pour elle (démontré). | bas | ✅ refusée (testé). |
| `https://` sans hôte : un nom de fichier devenait l'hôte. | bas | ✅ adresse analysée, hôte exigé, chemins ajoutés par segments (testé). |
| Tube nommé à la place d'un fichier du dépôt : lecture sans fin ; liens suivis. | bas | ✅ fichiers ordinaires seulement. |
| `keygen` laissait un fichier vide en cas d'échec ; droits posés après l'écriture. | bas | ✅ fermé avant l'écriture, retiré en cas d'échec. |
| `publish` publiait une clé privée rangée dans un paquet. | bas | ✅ refus (testé). |
| Serveur lent : jusqu'à une heure. | bas | ✅ cinq minutes en tout. |
| Noms réservés de Windows, point final, doublons à la casse près. | information | ✅ refusés. |
| `publish --out` suit un lien et n'est pas atomique. | bas | ⬜ noté : n'écrivez un dépôt que dans un dossier à vous. |

### Treizième passe (2026-11-22) : le compte dédié (décision 38)

Revue indépendante, essayée en conteneur (Debian 13, sans systemd). Un constat haut, trois moyens,
cinq bas, trois d'information.

| Constat | Gravité | Traitement |
|---|---|---|
| La vérification de la configuration lancée sous le compte (`check`) héritait de l'environnement, du terminal et des fichiers ouverts de root ; le maître, de même compte, pouvait la tracer (démontré : variable de root et `/etc/shadow` lus, terminal de root atteint). | haut | ✅ `check_as_account` : environnement vidé, entrée fermée, sorties dans un fichier à root relu puis nettoyé, nouvelle session, descripteurs fermés, 30 secondes au plus. Son verdict reste indicatif (le compte peut le fausser), sans gravité : la configuration est celle de root. Correction non rejouée avec l'outil de la revue. |
| Un compte `talixio-agent` préexistant était accepté tel quel (groupes docker ou sudo, shell, groupe partagé). | moyen | ✅ refusé s'il a un shell, un autre groupe que le sien, ou un groupe partagé (essayé). |
| Le contenu de `/opt/talixio` et `/etc/talixio` n'était pas vérifié : un dossier préexistant trop ouvert était corrigé en silence, des fichiers d'un tiers acceptés. | moyen | ✅ tout y est à root, sans lien, fermé en écriture aux autres, sinon refus (essayé) ; plus de correction silencieuse. |
| Installation non atomique : configuration remplacée avant un contrôle qui pouvait échouer ; le compte pouvait bloquer une réinstallation (`chmod 777` de son dossier). | moyen | ✅ contrôles avant toute écriture ; root remet le dossier d'état en 0700 (essayé). |
| `talixio.toml` remplacé par un lien : root lisait la cible et la rendait lisible au compte. | bas | ✅ lien refusé (essayé). |
| `pack install` / `remove` en root dans un dossier tenu par un autre compte : écritures et suppressions détournables par lien. | bas | ✅ en root, le dossier et ses ancêtres doivent être à root seul (essayé). |
| Configuration avec marque d'ordre des octets : refus obscur. | bas | ✅ marque retirée. |
| Dossier personnel du compte inscriptible par le maître (`~/.ssh`). | information | ✅ compte créé sans dossier personnel (`/nonexistent`). |
| Ajouter le compte au groupe `docker` annule la séparation. | information | ✅ dit à l'installation ; les cibles `docker` ne sont pas pour ce mode. |
| Le fichier d'essai est lisible par le compte pendant la vérification ; `pack install --from` en root lit par chemin un dossier source qu'un tiers pourrait tenir. | bas | ⬜ notés. Ne donnez à `--from`, en root, qu'un dossier à vous. |
| Durcissements de l'unité à évaluer (`PrivateTmp`, `ProtectHome`, `ProtectSystem=strict`). | information | ⬜ à faire avec un vrai systemd, pour ne pas casser le cloisonnement des agents. |

### Douzième passe (2026-11-22) : les paquets (décision 37)

Revue indépendante, avec essais. Un modèle, par ses seuls outils, ne peut ni s'ajouter une
commande ni élargir une commande de paquet. Un constat haut : la garde du dossier se contournait.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| P1 | Haute | La garde « le maître ne peut pas écrire ses paquets » ne regardait que les droits d'écriture : un dossier au compte du maître passait après un `chmod a-w`, et un dossier parent inscriptible permettait de remplacer le paquet entier, empreintes comprises. | ✅ Refus si le dossier, un fichier ou un dossier au-dessus, jusqu'à la racine, appartient au compte du maître ou lui est inscriptible, sauf montage en lecture seule. |
| P2 | Moyenne | Le contrôle répondait pour le compte réel sans ses capacités, et toute erreur valait « protégé ». | ✅ Droits effectifs ; seul un refus net du système vaut protection. |
| P3 | Moyenne | Sur une cible, l'agent pouvait fournir lui-même l'empreinte (le plafond n'en portait pas). | ✅ L'empreinte vient toujours du parent, jamais de la demande ; le plafond d'une cible reçoit celle du paquet au chargement. |
| P4 | Moyenne | `pack show` et les autres affichaient le manifeste tel quel (séquences de terminal), sans les consignes des rôles. | ✅ Champs d'une ligne, bornés, sans caractère de commande, refusés sinon ; consignes affichées. |
| P5 | Moyenne | Descriptions et arguments du manifeste entraient tels quels dans les consignes du maître. | ✅ Mêmes contrôles, à l'analyse du manifeste. |
| P6 | Basse à moyenne | Un rôle de paquet au nom courant détournait les créations d'agents de ce nom. | ✅ Un rôle installé s'appelle toujours « paquet/rôle » ; le résultat de `spawn_agent` dit ce qui a été donné. |
| P7 | Basse | Les fichiers voisins d'un script (liste de sites) ne sont revérifiés qu'au démarrage du maître ; vérification puis lancement par le chemin. | 📌 Limite : tient tant que la garde P1 tient. Empreinte du paquet entier chez l'agent : à faire. |
| P8 | Basse | Une règle de cible sous le dossier des paquets survivait au retrait du paquet ; chemins différents entre maître et image : pas d'empreinte. | ✅ Une telle règle doit être une commande installée, sinon le maître ne démarre pas. 📌 Les paquets doivent être au même chemin chez le maître et dans l'image. |
| P9 | Basse | Une règle écrite à la main sur un programme de paquet passait devant celle du paquet, sans empreinte. | ✅ Refusée au chargement. |
| P10 | Basse | Sous Windows, le contrôle ne voulait rien dire. | ✅ Dit comme tel : pas de protection vérifiée, `packs_unprotected` à poser en connaissance de cause. |
| P11 | Basse | `--from` prenait un paquet par le nom de son manifeste ; `remove` supprimait tout dossier portant un `pack.lock` ; installation interrompue. | ✅ Dossier et manifeste de même nom ; seuls les fichiers du paquet sont retirés ; installation à côté puis mise en place d'un coup. |
| P12 | Basse | `sha256` ni validé ni borné dans les droits déclarés. | ✅ 64 chiffres hexadécimaux, compté, nettoyé. |
| P13 | Basse | `tools.sh` : chemin relatif pris pour un volume, dossier temporaire laissé. | ✅ |
| — | Information | Un paquet installé exécute du code sous le compte du maître : « jamais d'arguments libres » ne borne que les scripts honnêtes. `pack.lock` vit dans le dossier qu'il décrit : il détecte l'accident, la garde P1 fait le reste. | 📌 D'où la signature, à faire avec le service de téléchargement. |

### Onzième passe (2026-11-22) : le maître en conteneur et ses conteneurs voisins (décision 36)

Revue indépendante, sur un vrai Docker. Rien ne permet à un agent d'ajouter une option à
`docker run` ni d'atteindre le socket, et le conteneur d'un agent garde toutes les protections de
la décision 19. Aucun constat haut ; deux moyens.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| V1 | Moyenne | « Jamais le volume entier » n'était pas tenu : `subpath` absent ou valant « . » montait tout le volume (clés du maître comprises) ; un lien posé par un conteneur qui écrit le dossier parent était suivi par Docker. | ✅ `subpath` obligatoire, chaque partie vérifiée (ni vide, ni commençant par un point) ; deux montages emboîtés du même volume sont refusés quand le parent est en écriture. |
| V2 | Moyenne | Le groupe qui ouvre le socket passe à tout ce que le maître lance : agents à côté de lui, commandes permises, `claude`. Une règle de commande trop large donne alors la machine, plus seulement le conteneur. | 📌 Risque accepté élargi et écrit (décision 36, limite 9). À terme : le socket tenu par un process à part, ou le maître dans une machine virtuelle. |
| V3 | Basse | Relancer le maître laissait tourner les conteneurs d'agents de l'ancien. | ✅ `tools.sh run` les retire d'abord. |
| V4 | Basse | `stop` oubliait un conteneur d'agent hors du réseau du maître ; `purge` disait « Effacé. » quand le volume restait. | ✅ Recherche par réseau et par volume ; `purge` dit ce qui reste. 📌 `network` doit valoir `<nom>-net`. |
| V5 | Basse | Une cible pouvait monter le socket Docker (`host`), ou monter par-dessus `/talixio-agent` et `/state`. | ✅ Refusés au chargement. |
| V6 | Basse | Avec `agent_in_image`, l'agent peut être d'une autre version que le maître si l'image n'est pas reconstruite. | 📌 Dit dans le README ; version dans la poignée de main : à faire. |
| V7 | Information | Les chemins interdits du socket ne couvrent pas un Docker sans droits d'administrateur. | 📌 Noté ; ce mode n'est pas essayé. |

### Dixième passe (2026-11-22) : le navigateur des agents (`lire-page`, image, filtre d'appels système)

Revue indépendante, avec un banc d'essai (serveur local, pages piégées). Deux constats hauts,
vérifiés en les jouant : le contrôle des sites ne valait que pour le premier saut. Corrigés à la
racine par un mandataire interne au script, seule sortie du navigateur.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| M1 | Haute | Les redirections 30x ne repassaient pas par le contrôle : un site de la liste qui redirige menait à n'importe quel site, et à tout service http joignable depuis la machine (métadonnées, réseau privé, ports locaux). | ✅ Tout le trafic de Chromium sort par un mandataire tenu par le script : `CONNECT nom:443` seulement, vers un nom que le script a approuvé (site de la liste, ou sous-ressource vue par le contrôle des requêtes), à l'adresse publique qu'il a lui-même résolue ; cette machine comprise (`<-loopback>`). Une redirection vers un site hors liste ne part donc pas, et le texte n'est rendu que si la page d'arrivée est sur un site de la liste. Contre-vérifié par le relecteur sur son banc ; le dernier resserrement (noms approuvés) a été fait après, d'après son reste, et essayé sur les vraies pages seulement. |
| M2 | Haute | Les tâches de fond (Worker, SharedWorker) échappaient au contrôle : WebSocket et http vers la machine. | ✅ Même mandataire (rien n'en sort) ; Worker, SharedWorker, WebSocket, WebTransport, EventSource retirés des pages. |
| M3 | Moyenne | WebRTC sortait en UDP et révélait l'adresse locale (un drapeau faisait l'inverse de ce qu'il fallait). | ✅ Drapeau retiré, politique « rien hors mandataire », `RTCPeerConnection` retiré des pages. |
| M4 | Moyenne | Chromium figé à une version de plus d'un an ; ni empreinte ni verrou des dépendances. | ✅ Version courante du pilote. 📌 À monter à chaque publication ; verrou et empreinte de l'image de base restent à faire. |
| M5 | Moyenne | Le filtre ouvrait `clone`, `unshare`, `setns`, `chroot` à tout le conteneur du maître. | ✅ Le navigateur n'est plus dans le conteneur du maître : seul le conteneur jetable de l'agent reçoit ce filtre, sans `setns`. 📌 Créer des espaces de noms reste une surface noyau de plus, dans ce conteneur-là. |
| M6 | Moyenne | Un nom public qui change d'adresse entre le contrôle et la connexion. | ✅ Le mandataire se connecte à l'adresse qu'il a contrôlée. |
| M7 | Basse | Une fenêtre ouverte par la page faisait planter le script. | ✅ Cas rattrapé ; `window.open` retiré. |
| M8 | Basse | La page d'erreur de Chromium rendue comme contenu, avec une adresse choisie par la page. | ✅ Hors d'un site de la liste, rien n'est rendu. |
| M9 | Basse | Caractères invisibles laissés dans la sortie (C1, « étiquettes », séparateurs) ; `lire-web` ne filtrait rien. | ✅ Retirés dans les deux scripts. |
| M10 | Basse | Les scripts tiers d'une page de la liste peuvent envoyer ce qu'ils voient (l'adresse lue) à tout nom public. | 📌 Limite, par nature d'un navigateur : l'agent qui lit le web n'a que ses relevés, ni clé ni catalogue. |
| M11 | Info | `navigateur.conf` vaut exécution de code si le dossier des scripts est inscriptible par un agent. | 📌 Le dossier est monté en lecture seule dans le conteneur ; à tenir hors de portée ailleurs. |

### Neuvième passe (2026-11-22) : tâches planifiées, `make_dir`, `list_provider_models`, `catalog check`, exemple « catalogue »

Revue indépendante de la v0.14.0. Aucun constat haut : aucun outil d'agent ne touche aux tâches,
les routes sont derrière le jeton de l'interface, `make_dir` repasse par les contrôles d'écriture
à chaque niveau, la clé d'un fournisseur ne sort pas de `list_provider_models`.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| L1 | Moyenne | `catalog check` ne disait rien d'un fournisseur connu dont l'adresse ou les hôtes changent : un agent pouvait proposer un catalogue qui envoie une clé ailleurs, avec un contrôle « valide ». | ✅ Tout changement de `endpoint`, `hosts`, `apis`, `keys_url`, OAuth ou `keyless` est dit en tête (« ATTENTION ») ; fournisseurs ajoutés montrés avec leur adresse ; modèles modifiés dits champ par champ. Le catalogue n'est de toute façon jamais chargé à chaud : c'est une personne qui le copie au dépôt. |
| L2 | Moyenne | Le rendu Markdown du dialogue pouvait boucler sans fin sur une ligne qu'aucun bloc ne prenait (titre indenté) : onglet figé par une réponse du modèle. | ✅ Le rendu avance toujours d'une ligne ; titres indentés reconnus. |
| L3 | Moyenne | `lire-web` laissait passer les plages de curl (`[1-3]`) : plusieurs adresses en un appel. | ✅ `--globoff`, crochets refusés. |
| L4 | Basse | `lire-web` : champs de `-w` décalés par un type de contenu à espace, pages jamais nettoyées. | ✅ Champs séparés par tabulation, lus sur la dernière ligne ; scripts, styles et commentaires retirés. |
| L5 | Basse | La sortie de `catalog check` reprenait des chaînes du fichier candidat sans les nettoyer. | ✅ Chaque élément nettoyé et borné à 200 caractères ; erreurs bornées. |
| L6 | Basse | Un lancement réécrivait toute la tâche : une modification simultanée était perdue, une tâche supprimée revenait ; plafond de 32 compté puis écrit en deux temps. | ✅ Un lancement n'écrit que ses deux dates, et rien si la tâche n'existe plus ; création comptée et écrite d'un seul geste. |
| L7 | Basse | Une modification sans `enabled` ni `tz_offset_min` réactivait la tâche et remettait son fuseau à UTC. | ✅ Un champ absent garde sa valeur. |
| L8 | Basse | `lire-web` : la taille gardée dépendait de curl seul ; l'adresse résolue n'est pas contrôlée. | ✅ Coupe à 3 Mo quoi que fasse curl. 📌 Limite : pas de contrôle de l'adresse résolue ; la liste des sites est tenue par l'exploitant, et ne doit porter que des sites publics. |
| L9 | Basse | Une redirection était rendue avec sa cible, texte choisi par le site. | ✅ La cible n'est dite que si elle reste dans la liste des sites. |
| L10 | Basse | `catalog check` : comparaisons quadratiques, pas de borne de taille. | ✅ Tables d'index, 1 Mo au plus. |
| L11 | Basse | `list_provider_models` rend du texte choisi par le fournisseur. | 📌 Limite : champs choisis, nettoyés et bornés (500 lignes, 80 000 octets), rendus comme résultat d'outil, donc comme une donnée ; le fournisseur est déjà celui à qui le maître confie sa clé. |
| L12 | Info | `make_dir` : chemin vérifié après le premier regard sur le disque ; un dossier créé puis refusé restait. | ✅ Chemin vérifié d'abord ; le dossier refusé est retiré. |
| L13 | Info | Une tâche planifiée survit au changement du jeton de l'interface. | 📌 Limite notée : qui a eu le jeton a pu laisser une consigne ; la page « Tâches » les montre toutes, à relire après un changement de jeton. |
| L14 | Info | `TALIXIO_TOOLS` avec « : » dans le chemin changeait le montage ; l'exemple exige l'image `claude` sans le dire. | ✅ Chemin refusé ; dit dans l'exemple. |

### Première passe (2026-11-20) : constats et traitement

Audit complet du code, des connexions et du cloisonnement. Conclusion de l'auditeur : l'invariant
« un enfant n'a jamais plus de droits que son parent » ne tenait pas. Chaque constat vérifié a
été corrigé et rejoué en test (`tests/security.rs`, tests de `policy.rs`).

| Constat | Gravité | Traitement |
|---|---|---|
| Les règles de commande ne confinaient rien (`git log --output=…`, configuration de git) | critique | Un argument libre n'est jamais une option ; chemins vérifiés (`{read}`, `{write}`) ; programme en chemin absolu, hors de tout dossier inscriptible ; dossier d'exécution fixé ; configuration git de la machine ignorée. Limite 1 documentée. |
| Un lien symbolique élargissait les droits accordés à un enfant | élevée | Dossiers figés sur leur chemin réel ; un dossier devenu lien n'ouvre plus rien. |
| Écriture hors des dossiers par un lien cassé | élevée | Lien refusé en bout de chemin, ouverture sans suivre de lien. |
| Fenêtre entre vérification et ouverture d'un fichier ; liens physiques | moyenne | Fichier revérifié une fois ouvert ; écriture refusée sur un fichier à plusieurs noms. |
| Secrets lisibles : environnement du maître, jeton de l'API dans un dossier accordé | élevée | Mémoire et environnement du process fermés ; clé en fichier 0600 ; dossier d'état en 0700 et interdit aux outils ; jeton existant vérifié avant réemploi. |
| L'enfant envoyait son jeton à qui répondait | élevée | Authentification mutuelle par défi-réponse ; le secret ne circule plus. Arrêt propre sur SIGTERM et SIGHUP. |
| Un compte rendu sortait de sa balise et imitait le système | élevée | Balise à marqueur secret, un bloc par message, comptes rendus bornés et refusés hors mission. |
| Un compte rendu énorme bloquait le parent pour de bon | élevée | Tailles bornées ; un tour en échec est retiré de la conversation. |
| Budgets contournables par des appels simultanés ; pas de budget pour le maître | moyenne | Réservation avant chaque appel, 16 appels simultanés au plus par enfant, budget du maître appliqué à toute la grappe. |
| Un enfant revendiquait des agents d'une autre branche (arrêts détournés, journal falsifié) | moyenne | Arbre borné, identifiants uniques entre branches, journal signé par le parent, consommation comptée par le parent, caractères de contrôle retirés. |
| Un arbre énorme faisait tomber le parent | moyenne | 2000 agents et 32 niveaux au plus, trames de 1 Mio hors appels de modèle. |
| Connexions non identifiées occupant le parent | moyenne | 8 présentations simultanées, 10 s au plus, navigateurs refusés. |
| Des process survivaient à l'agent | moyenne | Groupe de process par commande, tué à la fin, au délai, et à l'extinction de l'agent. |
| Sortie de commande lue en entier en mémoire | moyenne | Lecture bornée à 64 Kio par sortie. |
| Un ordre visait un ancien enfant arrêté du même nom | faible | L'enfant en vie passe d'abord. |
| Texte d'un inconnu recopié dans le journal | faible | Rien n'est journalisé avant l'authentification. |
| Erreurs du fournisseur relayées telles quelles aux enfants | faible | Message neutre ; le détail reste au journal du maître. |

Reste de cette passe, reporté à l'étape 2 avec le lien distant : détecter un correspondant qui
envoie une trame au compte-gouttes pour paraître vivant ; séparer l'écoute du lien de celle de l'API.

### Deuxième passe (2026-11-20) : déploiement, TLS, notes de version

Revue indépendante, à la lecture, du code de déploiement et du TLS. Dix constats.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| 1 | Haute | Les fichiers de clés n'étaient interdits qu'aux outils du maître : un enfant local qui recevait le dossier pouvait les lire. | ✅ Les interdits descendent de parent en enfant sur une même machine ; le dossier `.ssh` du compte est interdit d'office ; un fichier de clé déclaré mais introuvable arrête le démarrage. Rejoué dans `tests/security.rs`. |
| 2 | Haute | Une cible SSH qui ne lit pas, ou répond sans fin, bloquait le maître ou épuisait sa mémoire ; sa réponse était recopiée telle quelle au modèle. | ✅ Envoi et lectures menés ensemble sous un seul délai, sorties bornées, réponse nettoyée et tronquée. |
| 3 | Moyenne | Un agent déployé par SSH qui n'obéissait plus n'était que désinstallé, pas tué. | ✅ Son numéro de process est noté au lancement ; la désinstallation le tue, lui et son groupe. Rejoué dans `tests/deploy.rs`. |
| 4 | Moyenne | Docker : sans `user`, l'agent tournait sous le compte de l'image, souvent root. | ✅ `user` obligatoire, numérique, jamais 0. |
| 5 | Moyenne | Dossier distant : ni propriétaire ni droits vérifiés ; `//` et `/tmp` acceptés. | ✅ Le dossier doit appartenir au compte, ne pas être un lien, passe en 0700 ; `/tmp`, `//` et `/` final refusés ; fichiers créés fermés aux autres. |
| 6 | Basse | Le journal local d'un enfant n'est pas borné : un enfant peut remplir le disque du maître. | ✅ Rotation par le parent, à la taille fixée par le maître (décision 24). |
| 7 | Basse | À l'extinction, une cible injoignable privait les suivantes de nettoyage. | ✅ Désinstallations en parallèle, un délai par cible. |
| 8 | Basse | Un enfant déployé ne pouvait pas recevoir le droit de créer des enfants si le maître n'avait pas `local`. | ✅ Sur une cible, `local` désigne la machine de l'enfant. |
| 9 | Basse | Arrêt pendant un lancement : l'exécutable restait sur la cible. | ✅ Revérifié après le lancement ; un dépôt interrompu est nettoyé. Restent : le journal distant d'un enfant mort au démarrage n'est pas rapatrié ; les bases des petits-enfants nés sur la cible ne sont pas retirées. |
| 10 | Basse | Certificat du maître écrit en deux temps : un arrêt entre les deux empêchait tout redémarrage. | ✅ Une paire incomplète est refaite. |

Aussi : `ssh` est lancé sans aucun fichier de réglages (`-F /dev/null`). Examiné sans rien
trouver : injection vers `ssh`, `docker` ou le shell distant ; chemins de la désinstallation ;
plafond d'une cible ; secret du lien ; TLS (1.3 seul, signature vérifiée, empreinte comparée en
temps constant) ; moniteur ; API.

### Troisième passe (2026-11-21) : interface web, `/api/models`, `/api/roles`

Revue indépendante, à la lecture, de l'interface (v0.7.0), des deux routes et du répertoire des
rôles. Aucun constat critique. Dix constats, tous traités en v0.7.1.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| E1 | Haute | Le répertoire des rôles était réécrit agent par agent, dans la tâche du réseau, à chaque arbre reçu : un enfant qui renvoie sans cesse un gros arbre bloquait le maître et remplissait sa base (droits déclarés sans borne de taille). | ✅ Droits déclarés bornés (16 Kio par agent, sinon l'arbre est refusé) ; écriture à part du réseau, au plus toutes les 2 s par branche, en une transaction, et seulement si quelque chose a changé. Rejoué dans `tests/security.rs` et `store::tests`. |
| M1 | Moyenne | Une branche pouvait réécrire la fiche d'un agent d'une autre branche, et chasser par le nombre les fiches des autres. | ✅ Chaque fiche appartient à la branche qui l'a créée ; purge par branche d'abord, et les fiches portant des consignes partent en dernier. |
| M2 | Moyenne | Les droits et le modèle affichés pour un petit-enfant sont ceux que sa branche déclare : l'interface les montrait comme des faits. | ✅ Chaque parent compare ce qu'un descendant déclare à ce que son propre parent déclare pouvoir accorder ; l'écart est marqué (`unverified`) et affiché « déclaration incohérente ». Un descendant ne peut plus porter le nom du maître ni d'un de ses enfants directs. Reste déclaré, sans preuve : tokens, état et hôte des niveaux ≥ 2 (limite 5). |
| M3 | Moyenne | Un genre d'événement inventé par un enfant (`constructor`, `__proto__`) faisait tomber l'écran Journal. | ✅ Genres hors liste ramenés à `autre` par le maître ; côté page, tables lues sans propriétés héritées, et un écran qui échoue ne vide plus la page. |
| F1 | Basse | `/api/roles` rendait tout le répertoire à chaque lecture. | ✅ 500 fiches au plus. |
| F2 | Basse | Tout agent écrivait un répertoire des rôles dans sa propre base, que personne ne lit. | ✅ Réservé au maître ; consignes nettoyées et bornées. |
| F3 | Basse | Les marques invisibles et de retournement du sens de lecture passaient le nettoyage : un nom pouvait en imiter un autre. | ✅ Retirées par `clean`, appliqué aussi aux droits déclarés. |
| F4 | Basse | Outils de construction rangés parmi les dépendances de la page ; scripts d'installation exécutés en intégration continue. | ✅ `devDependencies` ; `npm ci --ignore-scripts`. |
| F5 | Basse | Réponses de l'API sans consigne de cache. | ✅ `Cache-Control: no-store` et `nosniff` sur toute réponse. |
| — | Basse | Hors périmètre : une erreur de connexion à un fournisseur citait l'adresse appelée, donc une clé si elle y figurait en paramètre. | ✅ Adresse retirée des messages d'erreur. |

Examiné sans rien trouver : injection de HTML ou de script dans la page (tout passe par React,
aucun `dangerouslySetInnerHTML`, CSP sans `unsafe-inline`) ; fuite de clés par `/api/models` ;
accès sans jeton ; rangement du jeton dans le navigateur.

Catalogue des fournisseurs (v0.8.0) : pas de nouvelle route ni d'écriture ; des données fixes,
embarquées, ajoutées à `/api/models` (sous jeton). Relu par l'auteur, sans revue indépendante :
le rattachement d'un modèle à un fournisseur compare le nom de machine entier (ou un sous-domaine
exact), testé contre les noms qui n'en ont que la fin ; le filtre passé dans l'adresse de la page
(`#modeles?f=…`) n'est que comparé à des identifiants. Se connecter et activer depuis la page
ouvrirait une vraie surface (saisie d'une clé, changement des droits du maître) : à décider et à
faire revoir avant de coder.

Limite assumée du signalement M2 : un parent sous Windows ne sait pas juger des chemins POSIX
(et inversement) ; la descendance d'une autre famille de système est alors marquée, à tort.

### Quatrième passe (2026-11-21) : modèles de service et lecture d'images

Revue indépendante du message `service_request`, des sept outils et des connecteurs. Aucun
constat critique ; deux défauts réels, reproduits par exécution, puis rejoués en test
(`tests/services.rs`).

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| G1 | Haute | Un appel qui échouait après être parti chez le fournisseur (réponse trop grosse, image rendue par adresse, délai) n'était pas compté : un enfant au quota de 1 pouvait faire dépenser sans borne. | ✅ Tout appel parti est compté, abouti ou non ; seul un refus avant envoi est gratuit. L'information (`spent`) suit la réponse sur le lien, à chaque niveau. |
| G2 | Moyenne | Le maître suivait les redirections d'un fournisseur : requête rejouée vers une adresse interne, dont la réponse finissait dans un fichier de l'agent ; la clé `xi-api-key` suivait. | ✅ Aucune redirection suivie, pour tous les modèles (texte compris) ; un 3xx est une erreur. |
| G3 | Basse | `speak_text` écrivait n'importe quelle réponse comme un son. | ✅ Type annoncé et premiers octets vérifiés. |
| G4 | Basse | `transcribe_audio` envoyait n'importe quel fichier lisible (8 Mio) au fournisseur. | ✅ Seul un son reconnu part, vérifié chez l'agent et chez le maître. |
| G5 | Basse | Images jointes par un enfant à une demande de texte : ni nombre, ni taille, ni format, ni modèle `vision` exigés. | ✅ Revérifié à chaque niveau. |
| G6 | Basse | Un appel de service pouvait attendre sans fin si le lien tombait au mauvais moment. | ✅ Inscription puis vérification du lien ; attente bornée ; compté, car il a pu aboutir. |
| G7 | Basse | Comptes divergents entre niveaux si le lien tombait pendant un appel. | ✅ Réglé par G1 et G6. |
| G8 | Basse | `spawn_agent` acceptait de confier d'autres modèles de conversation « en plus ». | ✅ Refusé : seuls des modèles de service ou `vision`. |
| G9 | Information | Une réponse de plongements de 8 Mio est analysée d'un bloc (mémoire) ; le texte rendu par un fournisseur entre dans le résultat d'outil sans balise, comme pour `read_file` ; somme de tokens sans saturation. | 🟡 Somme saturée. Le reste est noté : borné par le nombre d'appels simultanés, et couvert par la limite 3 (injection par le sens). |

### Cinquième passe (2026-11-21) : connexion aux fournisseurs depuis l'interface

Revue indépendante, à la lecture, des six routes de connexion et d'activation, du rangement des
clés, de l'OAuth et des droits du maître modifiés à chaud. Aucun constat critique ni haut : ni
fuite de clé, ni clé envoyée ailleurs qu'à l'adresse du catalogue, ni traversée de chemin, ni
droit en plus pour un enfant. Deux défauts moyens, traités et rejoués dans `tests/connect.rs`.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| H1 | Moyenne | Le nombre d'appels donné à l'activation remplaçait celui de la configuration, pour toute la nature, et restait après la désactivation : avec le seul jeton, on portait à un million les appels d'un modèle branché sur la clé de l'administrateur, ou on les coupait. | ✅ Un nombre fixé par la configuration ne se change pas d'ici. Les appels donnés d'ici partent avec le dernier modèle de leur nature activé d'ici, et ne reviennent au démarrage que pour un modèle repris. Test. |
| H2 | Moyenne | Un alias activé d'ici puis repris dans la configuration restait proposé à « Désactiver », qui retirait alors le modèle de la configuration jusqu'au redémarrage (le modèle du maître compris). | ✅ Le maître tient la liste de ce qu'il a réellement activé d'ici : elle seule se retire. La configuration gagne et l'activation en double est oubliée. Test. |
| H3 | Basse | OAuth : le retour `?code=` n'est lié à la demande que par PKCE, sans `state`. Un lien forgé ouvert pendant une autorisation en cours la fait échouer ; il ne connecterait le maître au compte d'un autre que si le fournisseur acceptait un code sans vérifier le défi. | 🟡 La marque de la page expire maintenant en dix minutes, comme chez le maître. Pas de `state` : le comportement d'OpenRouter sur une adresse de retour portant déjà une requête n'a pas pu être essayé. Limite 16. |
| H4 | Basse | Course de quelques microsecondes entre la création d'un enfant et une désactivation : l'enfant pouvait naître avec un alias retiré, puis s'en servir si l'alias était réactivé vers un autre modèle. | ✅ À chaque appel d'un enfant, le parent revérifie qu'il détient encore le modèle. |
| H5 | Basse | Une clé remplacée ne valait qu'au redémarrage pour les modèles déjà activés ; un fournisseur sorti du catalogue ne se déconnectait plus. | ✅ Les connecteurs sont refaits avec la nouvelle clé ; la déconnexion vaut pour tout fournisseur connecté d'ici. |
| H6 | Basse | `catalog_file` n'était pas contrôlé : identifiant servant de nom de fichier, adresses en clair, liens quelconques. | ✅ Identifiants en minuscules, chiffres et tirets ; adresses où part une clé en HTTPS ou sur la machine ; liens en HTTPS. Test, y compris sur le catalogue embarqué. |
| H7 | Information | Des erreurs de disque rendues par l'API citaient des chemins du dossier d'état ; une clé devenue illisible bloquait le démarrage ; un échec d'écriture laissait des appels accordés. | ✅ Message générique, détail sur la sortie d'erreur du maître ; modèle laissé de côté avec une note ; rien n'est accordé avant l'écriture. |
| H8 | Information | Quatre routes lisent le corps (2 Mo au plus) avant de vérifier le jeton, comme `/api/messages`. Le fournisseur « local » pointe sur un port de la machine : un process local qui l'occupe se ferait passer pour le serveur de modèles. | Accepté, noté : limite 17. |

Non vérifié par la revue : exécution sous Windows, comportement réel d'OpenRouter, effet d'un
proxy du système sur les appels du maître.

### Sixième passe (2026-11-21) : service, image Docker, publication et installation

Revue indépendante, à la lecture, avec un essai sous `systemd-analyze`. Aucun constat critique
exploitable sans erreur ou complicité de l'administrateur.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| I1 | Moyenne | Un chemin finissant par `\` joignait deux lignes de l'unité systemd : avec `--env-file`, la ligne `User=` était avalée et le maître tournait en root, sans message. | ✅ `\` refusé dans tout chemin hors Windows ; `User=` écrit en premier, avant toute ligne portant un chemin. Tests. |
| I2 | Moyenne | Le jeton d'exemple de la commande Docker était accepté tel quel : recopié puis exposé, il ouvrait le maître à qui a lu le README. | ✅ Un jeton donné mais faible ou recopié de l'exemple arrête le démarrage ; la documentation tire le jeton au hasard. Essayé. |
| I3 | Moyenne à basse | Installée en root, l'unité du système pointait vers des chemins qu'un autre compte pouvait remplacer (fichier d'environnement relu par root, exécutable, configuration). | ✅ Propriétaires et droits vérifiés sur chaque chemin et ses parents ; compte d'uid 0 refusé. Essayé. |
| I4 | Basse à moyenne | La publication à la main pouvait partir de n'importe quelle branche et devenir « la dernière version » ; une étiquette existante pouvait être reprise avec d'autres exécutables. | ✅ Seulement depuis une étiquette ou la branche principale ; refus si l'étiquette existe. 🟡 Protection des étiquettes et approbation d'un environnement : réglages du dépôt, à faire par son propriétaire. |
| I5 | Basse | `.dockerignore` excluait une liste : une clé ou une configuration posée dans le dossier entrait dans l'étage de construction. | ✅ Liste d'inclusion : seuls les fichiers que la compilation lit. |
| I6 | Basse | Actions et image de base désignées par étiquette mobile ; jeton laissé au dépôt cloné pendant la compilation. | 🟡 Jeton retiré du clone (`persist-credentials: false`). Épinglage par empreinte : à faire. |
| I7 | Basse | Durcissement systemd possible sans gêner les enfants. | 🟡 Ajouté à l'unité du système (capacités, noyau, horloge, groupes de contrôle). Unité du compte : seulement ce qui ne dépend pas des espaces de noms. Non essayé sur un service réel. |
| I8 | Basse | `--user` ne refusait que le mot « root » ; sans `HOME`, l'unité du compte s'écrivait dans le dossier courant ; `install.sh` lançait l'exécutable installé pour afficher sa version. | ✅ Uid vérifié ; dossier personnel absolu exigé ; plus aucun lancement. |

### Septième passe (2026-11-21) : le maître reçoit son modèle depuis l'interface

Revue indépendante, à la lecture. Aucun constat haut : la route ne donne au maître ni droit en
plus, ni modèle de service, et ne contourne pas un `model` fixé par la configuration ; un
enfant n'a aucune voie vers le modèle du maître ; un maître sans modèle n'ouvre rien de plus.

| N° | Gravité | Constat | Traitement |
|---|---|---|---|
| J1 | Moyenne | Le don d'office (« le premier modèle activé devient celui du maître ») valait aussi pour un maître qui avait perdu son modèle : sa conversation partait chez un autre fournisseur sans geste. | ✅ D'office seulement si le maître n'a jamais eu de modèle depuis son démarrage. Test. |
| J2 | Moyenne à basse | « Donner au maître » ne disait pas que la conversation en cours change de fournisseur. | ✅ Confirmation dans la page, ligne au journal, limite 18. |
| J3 | Moyenne à basse | Un modèle du fournisseur local, que tout programme de la machine peut imiter, pouvait devenir d'office le modèle du maître. | ✅ Jamais d'office pour un fournisseur local ; limite 17 complétée. |
| J4 | Basse | Un alias donné au maître puis repris par la configuration (autre fournisseur) était suivi en silence au redémarrage ; `master` survivait à la déconnexion d'un fournisseur dont le modèle n'était plus actif. | ✅ `master` effacé dans les deux cas. |
| J5 | Basse | Un agent permanent créé sans `model` suivait le modèle du maître à chaque redémarrage. | ✅ Le modèle résolu est écrit dans la demande gardée. |
| J6 | Basse | Un alias de la configuration hors du format des alias de l'interface ne pouvait pas être donné au maître ; `[models.""]` était accepté. | ✅ Seule l'appartenance aux droits compte ; alias vide refusé au chargement. |

Non vérifié par la revue : un fil mêlant les blocs d'outils de deux fournisseurs (essayé
seulement entre deux modèles du même faux fournisseur).

Non vérifié par la revue de la sixième passe : tout Windows (guillemets de `schtasks`, création de la tâche sans
élévation), `launchctl`, la construction de l'image, l'exécution du flux de publication.

