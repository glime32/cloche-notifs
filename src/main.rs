use std::collections::HashMap;
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dbus::arg::{PropMap, RefArg};
use dbus::channel::{BusType, Channel};
use dbus::Message;
use serde_json::{json, Map, Value};

const REGLE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";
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
    .append2(vec![REGLE], 0u32);
    canal.send_with_reply_and_block(appel, Duration::from_secs(5))?;

    loop {
        if canal.read_write(None).is_err() || !canal.is_connected() {
            return Err("bus de session perdu".into());
        }
        while let Some(msg) = canal.pop_message() {
            if let Some((entree, t)) = decrire(&msg, &images) {
                ajouter(&entree, t)?;
            }
        }
    }
}

fn decrire(msg: &Message, images: &Path) -> Option<(Value, i64)> {
    if msg.member().as_deref() != Some("Notify") {
        return None;
    }
    let mut it = msg.iter_init();
    let app: String = it.read().ok()?;
    let remplace: u32 = it.read().ok()?;
    let icone: String = it.read().ok()?;
    let titre: String = it.read().ok()?;
    let texte: String = it.read().ok()?;
    let _actions: Vec<String> = it.read().unwrap_or_default();
    let indices: PropMap = it.read().unwrap_or_default();

    let t = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let mut e = Map::new();
    e.insert("t".into(), json!(t));
    e.insert("app".into(), json!(propre(&app)));
    e.insert("titre".into(), json!(propre(&titre)));
    e.insert("texte".into(), json!(propre(&texte)));
    if !icone.is_empty() {
        let copie = copier(&icone, images);
        e.insert("icone".into(), json!(copie.unwrap_or(icone)));
    }
    if remplace != 0 {
        e.insert("remplace".into(), json!(remplace));
    }
    let chaine = |cle: &str| indices.get(cle).and_then(|v| v.0.as_str()).filter(|s| !s.is_empty());
    if let Some(d) = chaine("desktop-entry") {
        e.insert("desktop".into(), json!(d));
    }
    // site of a browser notification ("web.example.com"), so the bell can go back to its tab
    if let Some(o) = chaine("x-kde-origin-name") {
        e.insert("origine".into(), json!(propre(o)));
    }
    let brute = ["image-data", "image_data", "icon_data"].iter().find_map(|k| indices.get(*k));
    let image = match brute {
        Some(v) => ecrire_png(&v.0, images),
        None => chaine("image-path")
            .or_else(|| chaine("image_path"))
            .map(|i| copier(i, images).unwrap_or_else(|| i.to_string())),
    };
    if let Some(i) = image {
        e.insert("image".into(), json!(i));
    }
    if let Some(u) = indices.get("urgency").and_then(|v| v.0.as_u64()) {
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
    let _ = decharger();
    let (id,): (i32,) = kwin.method_call("org.kde.kwin.Scripting", "loadScript", (js.to_string_lossy().as_ref(), "cloche-fenetre"))?;
    bus.with_proxy("org.kde.KWin", format!("/Scripting/Script{id}"), Duration::from_secs(2))
        .method_call::<(), _, _, _>("org.kde.kwin.Script", "run", ())?;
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
        Some("--fenetre") => fenetre(args.get(1).map_or("", String::as_str)),
        Some("-h" | "--aide") => {
            println!("notifs              les 30 dernières notifications");
            println!("notifs 100          les 100 dernières");
            println!("notifs tout         tout l'historique");
            println!("notifs discord      seulement celles qui contiennent « discord »");
            println!("notifs --ecouter    le démon qui remplit {}", dossier_mois().display());
            println!("notifs --convertir  ancien journal → un fichier par mois, images en double fusionnées");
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
