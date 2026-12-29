use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dbus::arg::{PropMap, RefArg, Variant};
use dbus::channel::{BusType, Channel};
use dbus::message::MessageType;
use dbus::Message;
use serde_json::{json, Map, Value};

const REGLE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";
// the answer carries the number Plasma gave, needed to show it again in full screen
const REGLE_REPONSE: &str = "type='method_return',sender='org.freedesktop.Notifications'";
const REGLE_CLIC: &str = "type='signal',interface='org.freedesktop.Notifications',member='ActionInvoked'";
const SERVEUR: &str = "org.freedesktop.Notifications";
const CHEMIN: &str = "/org/freedesktop/Notifications";
const COPIE: &str = "x-glime-copie";
// its .desktop and its « ShowPopupsInDndMode » in plasmanotifyrc come from installer-notifs.sh
const APPLI: &str = "helium-plein-ecran";
const COTE_MAX: usize = 128;
const COPIE_MAX: u64 = 1 << 20;
const INVISIBLES: [char; 13] = [
    '\u{200b}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{feff}',
];

fn dossier() -> PathBuf {
    let base = match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"),
    };
    base.join("notifs")
}

fn dossier_mois() -> PathBuf {
    dossier().join("journal")
}

fn fichier_mois(mois: &str) -> PathBuf {
    dossier_mois().join(format!("{mois}.jsonl"))
}

fn heure_locale(t: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm
}

fn mois_de(t: i64) -> String {
    let tm = heure_locale(t);
    format!("{:04}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1)
}

fn liste_mois() -> Vec<String> {
    let mut mois: Vec<String> = fs::read_to_string(dossier_mois().join("mois"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| l.len() == 7)
        .collect();
    mois.sort();
    mois.dedup();
    mois
}

fn ecrire_atomique(chemin: &Path, contenu: &[u8]) -> io::Result<()> {
    let tmp = chemin.with_extension("tmp");
    fs::write(&tmp, contenu)?;
    fs::rename(tmp, chemin)
}

fn noter_mois(mois: &str) -> io::Result<()> {
    let mut liste = liste_mois();
    if liste.iter().any(|m| m == mois) {
        return Ok(());
    }
    liste.push(mois.to_string());
    liste.sort();
    ecrire_atomique(&dossier_mois().join("mois"), (liste.join("\n") + "\n").as_bytes())
}

fn ajouter(entree: &Value, t: i64) -> io::Result<()> {
    let mois = mois_de(t);
    let chemin = fichier_mois(&mois);
    if !chemin.exists() {
        noter_mois(&mois)?;
    }
    let mut f = OpenOptions::new().create(true).append(true).open(&chemin)?;
    writeln!(f, "{entree}")
}

fn propre(s: &str) -> String {
    s.chars().filter(|c| !INVISIBLES.contains(c)).collect()
}

fn ecouter() -> Result<(), Box<dyn Error>> {
    let images = dossier().join("images");
    fs::create_dir_all(&images)?;
    fs::create_dir_all(dossier_mois())?;
    let canal = Channel::get_private(BusType::Session)?;
    let appel = Message::new_method_call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.Monitoring",
        "BecomeMonitor",
    )?
    .append2(vec![REGLE, REGLE_REPONSE, REGLE_CLIC], 0u32);
    canal.send_with_reply_and_block(appel, Duration::from_secs(5))?;

    let mut attente: Option<(u32, Option<String>, Notif)> = None;
    let mut sortie: Option<Channel> = None;
    let mut copies: HashSet<u32> = HashSet::new();
    loop {
        if canal.read_write(None).is_err() || !canal.is_connected() {
            return Err("bus de session perdu".into());
        }
        while let Some(msg) = canal.pop_message() {
            if msg.msg_type() == MessageType::Signal {
                // Helium gets the same signal and leaves the video for the conversation
                if matches!(msg.get2::<u32, String>(), (Some(id), Some(a)) if a == "default" && copies.contains(&id)) && en_plein_ecran() {
                    if let Some(Err(e)) = sortie.as_ref().map(pause) {
                        eprintln!("notifs : pause : {e}");
                    }
                }
                continue;
            }
            if msg.msg_type() == MessageType::MethodReturn {
                let destinataire = msg.destination().map(|d| d.to_string());
                if attente.as_ref().is_some_and(|(n, qui, _)| msg.get_reply_serial() == Some(*n) && *qui == destinataire) {
                    if let (Some((_, _, notif)), Some(id)) = (attente.take(), msg.get1::<u32>()) {
                        // Plasma drops the notifications of a connection that closes: this one stays open
                        if sortie.is_none() {
                            sortie = Some(Channel::get_private(BusType::Session)?);
                        }
                        if let Some(Err(e)) = sortie.as_ref().map(|c| montrer(c, notif, id)) {
                            eprintln!("notifs : plein écran : {e}");
                            sortie = None;
                        } else {
                            copies.insert(id);
                        }
                    }
                }
                continue;
            }
            let Some(n) = Notif::lire(&msg) else { continue };
            if let Some((entree, t)) = decrire(&n, &images) {
                ajouter(&entree, t)?;
            }
            if en_plein_ecran() && a_montrer(&n) {
                attente = msg.get_serial().map(|s| (s, msg.sender().map(|e| e.to_string()), n));
            }
        }
    }
}

struct Notif {
    app: String,
    remplace: u32,
    icone: String,
    titre: String,
    texte: String,
    actions: Vec<String>,
    indices: PropMap,
    duree: i32,
}

impl Notif {
    fn lire(msg: &Message) -> Option<Notif> {
        if msg.member().as_deref() != Some("Notify") {
            return None;
        }
        let mut it = msg.iter_init();
        let n = Notif {
            app: it.read().ok()?,
            remplace: it.read().ok()?,
            icone: it.read().ok()?,
            titre: it.read().ok()?,
            texte: it.read().ok()?,
            actions: it.read().unwrap_or_default(),
            indices: it.read().unwrap_or_default(),
            duree: it.read().unwrap_or(-1),
        };
        (!n.indices.contains_key(COPIE)).then_some(n)
    }

    fn chaine(&self, cle: &str) -> Option<&str> {
        self.indices.get(cle).and_then(|v| v.0.as_str()).filter(|s| !s.is_empty())
    }
}

// The bell widget creates it while a full screen window is the only reason Plasma stays quiet.
fn temoin_plein_ecran() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("notifs-plein-ecran"))
}

fn en_plein_ecran() -> bool {
    temoin_plein_ecran().is_some_and(|f| f.exists())
}

fn plein_ecran(oui: bool) -> Result<(), Box<dyn Error>> {
    let f = temoin_plein_ecran().ok_or("XDG_RUNTIME_DIR absent")?;
    if oui {
        fs::write(f, "")?;
    } else if f.exists() {
        fs::remove_file(f)?;
    }
    Ok(())
}

// ~/.config/notifs/plein-ecran, one per line: a site, then the name to find in the title ("web.whatsapp.com Alice").
fn a_montrer(n: &Notif) -> bool {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    };
    let regles = fs::read_to_string(base.join("notifs/plein-ecran")).unwrap_or_default();
    concerne(&regles, n.chaine("x-kde-origin-name").unwrap_or(""), &n.titre)
}

fn concerne(regles: &str, origine: &str, titre: &str) -> bool {
    let mots = |s: &str| -> Vec<String> {
        propre(s).to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|m| !m.is_empty()).map(String::from).collect()
    };
    let titre = mots(titre);
    regles.lines().filter_map(|l| l.trim().split_once(char::is_whitespace)).any(|(site, nom)| {
        let nom = mots(nom);
        site == origine && !nom.is_empty() && titre.windows(nom.len()).any(|m| m == nom)
    })
}

// Same notification, same number, but from an application that Plasma lets through while it stays quiet.
// A second one would be refused as a duplicate, and its clicks would not reach the sender.
fn montrer(canal: &Channel, mut n: Notif, id: u32) -> Result<(), Box<dyn Error>> {
    let appeler = |m: Message| canal.send_with_reply_and_block(m, Duration::from_secs(5));
    let muet = Message::new_method_call(SERVEUR, CHEMIN, "org.freedesktop.DBus.Properties", "Get")?.append2(SERVEUR, "Inhibited");
    if appeler(muet)?.get1::<Variant<bool>>().is_none_or(|v| !v.0) {
        return Ok(());
    }
    n.indices.insert("desktop-entry".into(), Variant(Box::new(APPLI.to_string())));
    n.indices.insert(COPIE.into(), Variant(Box::new(true)));
    appeler(
        Message::new_method_call(SERVEUR, CHEMIN, SERVEUR, "Notify")?
            .append3(n.app, id, n.icone)
            // Plasma refuses the same title and text twice within a second: an invisible character tells them apart
            .append3(n.titre + "\u{200b}", n.texte, n.actions)
            .append2(n.indices, n.duree),
    )?;
    Ok(())
}

// Pause, never PlayPause: a video already paused stays that way.
fn pause(canal: &Channel) -> Result<(), Box<dyn Error>> {
    let noms = Message::new_method_call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames")?;
    let noms = canal.send_with_reply_and_block(noms, Duration::from_secs(5))?.read1::<Vec<String>>()?;
    for lecteur in noms.iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.chromium.")) {
        let ordre = Message::new_method_call(lecteur, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player", "Pause")?;
        canal.send(ordre).map_err(|_| "message refusé par le bus")?;
    }
    canal.flush();
    Ok(())
}

fn decrire(n: &Notif, images: &Path) -> Option<(Value, i64)> {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let mut e = Map::new();
    e.insert("t".into(), json!(t));
    e.insert("app".into(), json!(propre(&n.app)));
    e.insert("titre".into(), json!(propre(&n.titre)));
    e.insert("texte".into(), json!(propre(&n.texte)));
    if !n.icone.is_empty() {
        let copie = copier(&n.icone, images);
        e.insert("icone".into(), json!(copie.unwrap_or_else(|| n.icone.clone())));
    }
    if n.remplace != 0 {
        e.insert("remplace".into(), json!(n.remplace));
    }
    if let Some(d) = n.chaine("desktop-entry") {
        e.insert("desktop".into(), json!(d));
    }
    // site of a browser notification ("web.example.com"), so the bell can go back to its tab
    if let Some(o) = n.chaine("x-kde-origin-name") {
        e.insert("origine".into(), json!(propre(o)));
    }
    let brute = ["image-data", "image_data", "icon_data"].iter().find_map(|k| n.indices.get(*k));
    let image = match brute {
        Some(v) => ecrire_png(&v.0, images),
        None => n
            .chaine("image-path")
            .or_else(|| n.chaine("image_path"))
            .map(|i| copier(i, images).unwrap_or_else(|| i.to_string())),
    };
    if let Some(i) = image {
        e.insert("image".into(), json!(i));
    }
    if let Some(u) = n.indices.get("urgency").and_then(|v| v.0.as_u64()) {
        e.insert("urgence".into(), json!(u));
    }
    Some((Value::Object(e), t))
}

fn empreinte(octets: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &o in octets {
        h ^= o as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn ranger(images: &Path, octets: &[u8], ext: &str) -> Option<String> {
    let cible = images.join(format!("{}.{ext}", empreinte(octets)));
    if !cible.exists() {
        ecrire_atomique(&cible, octets).ok()?;
    }
    Some(cible.to_string_lossy().into_owned())
}

fn extension_image(chemin: &str) -> Option<String> {
    let ext = Path::new(chemin).extension()?.to_str()?.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "svg", "gif", "webp", "bmp"].contains(&ext.as_str()).then_some(ext)
}

fn copier(source: &str, images: &Path) -> Option<String> {
    let chemin = source.strip_prefix("file://").unwrap_or(source).replace("%20", " ");
    if !chemin.starts_with('/') {
        return None;
    }
    let ext = extension_image(&chemin)?;
    let meta = fs::metadata(&chemin).ok()?;
    if !meta.is_file() || meta.len() > COPIE_MAX {
        return None;
    }
    ranger(images, &fs::read(&chemin).ok()?, &ext)
}

fn entier(a: &dyn RefArg) -> Option<i64> {
    a.as_i64().or_else(|| a.as_u64().map(|v| v as i64))
}

fn ecrire_png(v: &dyn RefArg, images: &Path) -> Option<String> {
    let mut champs = v.as_iter()?;
    let largeur = entier(champs.next()?)? as usize;
    let hauteur = entier(champs.next()?)? as usize;
    let pas = entier(champs.next()?)? as usize;
    let _alpha = champs.next()?;
    let bits = entier(champs.next()?)?;
    let canaux = entier(champs.next()?)? as usize;
    let octets = champs.next()?;
    let donnees: Vec<u8> = octets.as_iter()?.map(|b| entier(b).unwrap_or(0) as u8).collect();
    if bits != 8 || !(3..=4).contains(&canaux) || largeur == 0 || hauteur == 0 {
        return None;
    }
    if donnees.len() < pas * (hauteur - 1) + largeur * canaux {
        return None;
    }

    let echelle = (largeur.max(hauteur) as f32 / COTE_MAX as f32).max(1.0);
    let (l, h) = (((largeur as f32 / echelle).round() as usize).max(1), ((hauteur as f32 / echelle).round() as usize).max(1));
    let mut pixels = Vec::with_capacity(l * h * 4);
    for y in 0..h {
        let (y0, y1) = (y * hauteur / h, ((y + 1) * hauteur / h).max(y * hauteur / h + 1));
        for x in 0..l {
            let (x0, x1) = (x * largeur / l, ((x + 1) * largeur / l).max(x * largeur / l + 1));
            let mut somme = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = sy * pas + sx * canaux;
                    for c in 0..3 {
                        somme[c] += donnees[i + c] as u32;
                    }
                    somme[3] += if canaux == 4 { donnees[i + 3] as u32 } else { 255 };
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            pixels.extend(somme.iter().map(|s| (s / n) as u8));
        }
    }

    let mut png_octets = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_octets, l as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().ok()?.write_image_data(&pixels).ok()?;
    }
    ranger(images, &png_octets, "png")
}

fn lire_lignes(chemin: &Path) -> Vec<Value> {
    let Ok(f) = File::open(chemin) else { return Vec::new() };
    BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str(&l).ok())
        .collect()
}

fn convertir() -> Result<(), Box<dyn Error>> {
    let images = dossier().join("images");
    fs::create_dir_all(&images)?;
    fs::create_dir_all(dossier_mois())?;

    let mut renommees: HashMap<String, String> = HashMap::new();
    let (mut avant, mut apres) = (0, 0);
    for f in fs::read_dir(&images)?.flatten() {
        let chemin = f.path();
        let nom = chemin.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let Some(ext) = extension_image(&chemin.to_string_lossy()) else { continue };
        avant += 1;
        if nom.len() == 16 && nom.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let octets = fs::read(&chemin)?;
        let cible = ranger(&images, &octets, &ext).ok_or("image impossible à ranger")?;
        fs::remove_file(&chemin)?;
        renommees.insert(chemin.to_string_lossy().into_owned(), cible);
    }
    for f in fs::read_dir(&images)?.flatten() {
        if extension_image(&f.path().to_string_lossy()).is_some() {
            apres += 1;
        }
    }

    let ancien = dossier().join("journal.jsonl");
    let mut par_mois: HashMap<String, Vec<Value>> = HashMap::new();
    let mut sources = vec![ancien.clone()];
    sources.extend(liste_mois().iter().map(|m| fichier_mois(m)));
    let mut total = 0;
    for source in &sources {
        for mut e in lire_lignes(source) {
            for cle in ["app", "titre", "texte"] {
                if let Some(s) = e[cle].as_str() {
                    e[cle] = json!(propre(s));
                }
            }
            for cle in ["icone", "image"] {
                if let Some(nouveau) = e[cle].as_str().and_then(|s| renommees.get(s)) {
                    e[cle] = json!(nouveau);
                }
            }
            let t = e["t"].as_i64().unwrap_or(0);
            par_mois.entry(mois_de(t)).or_default().push(e);
            total += 1;
        }
    }

    let mut mois: Vec<&String> = par_mois.keys().collect();
    mois.sort();
    for m in &mois {
        let mut lignes = par_mois[*m].clone();
        lignes.sort_by_key(|e| e["t"].as_i64().unwrap_or(0));
        let texte: String = lignes.iter().map(|e| format!("{e}\n")).collect();
        ecrire_atomique(&fichier_mois(m), texte.as_bytes())?;
    }
    let index: String = mois.iter().map(|m| format!("{m}\n")).collect();
    ecrire_atomique(&dossier_mois().join("mois"), index.as_bytes())?;
    if ancien.exists() {
        fs::remove_file(&ancien)?;
    }
    println!("{total} notifications réparties sur {} mois ; images : {avant} fichiers → {apres}", mois.len());
    Ok(())
}

fn sans_balises(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dans = false;
    for c in s.chars() {
        match c {
            '<' => dans = true,
            '>' if dans => dans = false,
            _ if !dans => out.push(if c == '\n' { ' ' } else { c }),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn date(t: i64) -> String {
    let maintenant = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (tm, now) = (heure_locale(t), heure_locale(maintenant));
    if tm.tm_year == now.tm_year {
        format!("{:02}/{:02} {:02}:{:02}", tm.tm_mday, tm.tm_mon + 1, tm.tm_hour, tm.tm_min)
    } else {
        format!("{:02}/{:02}/{} {:02}:{:02}", tm.tm_mday, tm.tm_mon + 1, tm.tm_year + 1900, tm.tm_hour, tm.tm_min)
    }
}

fn lire(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mois = liste_mois();
    if mois.is_empty() {
        println!("Aucune notification enregistrée pour l'instant ({}).", dossier_mois().display());
        return Ok(());
    }

    let mut combien = Some(30);
    let mut mots = Vec::new();
    for a in args {
        match a.as_str() {
            "tout" => combien = None,
            _ => match a.parse::<usize>() {
                Ok(n) => combien = Some(n),
                Err(_) => mots.push(a.to_lowercase()),
            },
        }
    }

    let entrees: Vec<Value> = mois
        .iter()
        .flat_map(|m| lire_lignes(&fichier_mois(m)))
        .filter(|e| {
            if mots.is_empty() {
                return true;
            }
            let tas = ["app", "titre", "texte", "desktop"]
                .iter()
                .filter_map(|k| e[*k].as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            mots.iter().all(|m| tas.contains(m.as_str()))
        })
        .collect();

    let debut = combien.map_or(0, |n| entrees.len().saturating_sub(n));
    let mut sortie = io::stdout().lock();
    for e in &entrees[debut..] {
        let app = e["app"].as_str().filter(|s| !s.is_empty()).or(e["desktop"].as_str()).unwrap_or("?");
        let titre = sans_balises(e["titre"].as_str().unwrap_or(""));
        let texte = sans_balises(e["texte"].as_str().unwrap_or(""));
        let ok = writeln!(sortie, "{}  {}  {}", date(e["t"].as_i64().unwrap_or(0)), app, titre.trim()).is_ok()
            && (texte.trim().is_empty() || writeln!(sortie, "              {}", texte.trim()).is_ok());
        if !ok {
            break;
        }
    }
    Ok(())
}

// "✓ Réparer Bot CoC" → "Réparer Bot CoC": the status sign in front is not part of the name
fn nom_claude(titre: &str) -> String {
    let lettre = |m: &str| m.chars().any(char::is_alphanumeric);
    let mut mots: Vec<&str> = titre.split_whitespace().collect();
    if mots.first().is_some_and(|m| !lettre(m)) {
        mots.remove(0);
    }
    if mots.last().is_some_and(|m| !lettre(m)) {
        mots.pop();
    }
    mots.join(" ")
}

// Raises the Claude window whose conversation is called like the notification. Those
// windows skip the taskbar, so Plasma's TasksModel never lists them: KWin does it.
fn fenetre(titre: &str) -> Result<(), Box<dyn Error>> {
    let nom = nom_claude(titre);
    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR absent")?);
    let couleur = fs::read_dir(run.join("claude-couleurs"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "titre"))
        .find(|p| fs::read_to_string(p).is_ok_and(|t| t.trim() == nom))
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .ok_or_else(|| format!("aucune fenêtre Claude ouverte ne s'appelle « {nom} »"))?;

    let js = run.join("cloche-fenetre.js");
    let appli = serde_json::to_string(&format!("claude-code-{couleur}"))?;
    fs::write(&js, format!(
        "for (const w of workspace.windowList()) if (w.desktopFileName === {appli}) {{ w.minimized = false; workspace.activeWindow = w; }}\n"
    ))?;
    let bus = dbus::blocking::Connection::new_session()?;
    let kwin = bus.with_proxy("org.kde.KWin", "/Scripting", Duration::from_secs(2));
    let decharger = || kwin.method_call::<(bool,), _, _, _>("org.kde.kwin.Scripting", "unloadScript", ("cloche-fenetre",));
    // claude-focus lui trouve un numéro libre, sinon KWin lance parfois un autre script à sa place
    let focus = PathBuf::from(std::env::var_os("HOME").ok_or("HOME absent")?).join(".local/bin/claude-focus");
    std::process::Command::new(focus).args(["--script", "cloche-fenetre"]).arg(&js).status()?;
    std::thread::sleep(Duration::from_millis(200));
    let _ = decharger();
    let _ = fs::remove_file(js);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("--ecouter") => ecouter(),
        Some("--convertir") => convertir(),
        Some("--plein-ecran") => plein_ecran(args.get(1).is_some_and(|a| a == "oui")),
        Some("--fenetre") => fenetre(args.get(1).map_or("", String::as_str)),
        Some("-h" | "--aide") => {
            println!("notifs              les 30 dernières notifications");
            println!("notifs 100          les 100 dernières");
            println!("notifs tout         tout l'historique");
            println!("notifs discord      seulement celles qui contiennent « discord »");
            println!("notifs --ecouter    le démon qui remplit {}", dossier_mois().display());
            println!("notifs --convertir  ancien journal → un fichier par mois, images en double fusionnées");
            println!("notifs --plein-ecran oui|non  dit par la cloche : seuls les noms de ~/.config/notifs/plein-ecran s'affichent");
            println!("notifs --fenetre T  met devant la fenêtre Claude de la notification « T »");
            Ok(())
        }
        _ => lire(&args),
    };
    if let Err(e) = r {
        eprintln!("notifs : {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod essais {
    use super::concerne;

    #[test]
    fn noms_en_plein_ecran() {
        let r = "messagerie.test Alice\nmessagerie.test Jean Paul\n\nseul\nautre.test \n";
        assert!(concerne(r, "messagerie.test", "Ma Alice ❤️"));
        assert!(concerne(r, "messagerie.test", "\u{2068}ALICE\u{2069}"));
        assert!(concerne(r, "messagerie.test", "Jean Paul"));
        assert!(!concerne(r, "messagerie.test", "Jean Pierre Paul"));
        assert!(!concerne(r, "messagerie.test", "Malice"));
        assert!(!concerne(r, "autre.test", "Alice"));
        assert!(!concerne(r, "", "Alice"));
        assert!(!concerne("", "messagerie.test", "Alice"));
    }
}
