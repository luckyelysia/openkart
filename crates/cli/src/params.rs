//! Resolve explicit command-line keywords before opening the desktop window.
use super::{
    config::RunRequest, search::keyword_matches, Appearance, AssetEntry, AssetKind, Catalog,
    EquipmentItem, EquipmentSlot, RaceEquipmentSelection, RacePack, Region, RunArgs,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

fn can_prompt(args: &RunArgs, ci: bool, terminal: bool) -> bool {
    terminal && !args.one_shot && !ci && !args.headless && args.screenshot.is_none()
}

pub(super) enum Prepared {
    Data(Option<(RacePack, Catalog)>),
    Collection(openkart_content::Collection),
}

fn parameter_session(
    config: &Path,
    root: &Path,
    region: Region,
    args: &RunArgs,
) -> Session<io::StdinLock<'static>> {
    let interactive = can_prompt(
        args,
        std::env::var_os("CI").is_some(),
        io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal(),
    );
    start(config, root, region, interactive)
}

// Only use inherited IDs when no later source can replace the selection.
// The pack still checks all three literals and falls back to full discovery.
pub(super) fn config_selectors<'a>(
    request: &'a RunRequest,
    args: &RunArgs,
    resolved: &super::ResolvedConfig,
    profile: Option<&super::Profile>,
) -> Option<[&'a str; 3]> {
    if args.story.is_some()
        || args.race_equipment.is_some()
        || args.menu_equipment.is_some()
        || profile.is_some()
        || resolved.loadout.is_some()
    {
        return None;
    }
    Some([
        request.track.as_deref()?,
        request.kart.as_deref()?,
        request.character.as_deref()?,
    ])
}

pub(super) fn prepare(
    resolved: &super::ResolvedConfig,
    client: &Path,
    request: &mut RunRequest,
    args: &mut RunArgs,
    profile: Option<&super::Profile>,
) -> Result<Prepared, String> {
    let mut prepared = if let Some(root) = &args.content {
        Prepared::Collection(openkart_content::Collection::open(root).map_err(|e| e.to_string())?)
    } else {
        let search = args.appearance.needs_search();
        if args.track.is_none() && args.kart.is_none() && args.character.is_none() && !search {
            return Ok(Prepared::Data(None));
        }
        let pair = match (
            args.track.as_deref(),
            args.kart.as_deref(),
            args.character.as_deref(),
        ) {
            _ if search => RacePack::discover(client, request.region, &mut |_| {}),
            // Comparing the selected model to a profile's pinned kart needs both catalog rows.
            (Some(track), Some(kart), Some(character)) if profile.is_none() => {
                RacePack::discover_for_race(
                    client,
                    request.region,
                    Some([track, kart, character]),
                    &mut |_| {},
                )
            }
            _ if args.kart_item_id.is_some() => {
                RacePack::discover(client, request.region, &mut |_| {})
            }
            _ => RacePack::discover_with_defaults(
                client,
                request.region,
                config_selectors(request, args, resolved, profile),
                &mut |_| {},
            ),
        }
        .map_err(|err| crate::config::pack_error(client, err))?;
        Prepared::Data(Some(pair))
    };
    let mut session = parameter_session(&resolved.config_path, client, request.region, args);
    session.isolated = args.one_shot;
    for (kind, flag, raw, target) in [
        (AssetKind::Track, "track", &args.track, &mut request.track),
        (AssetKind::Kart, "kart", &args.kart, &mut request.kart),
        (
            AssetKind::Character,
            "character",
            &args.character,
            &mut request.character,
        ),
    ] {
        let Some(raw) = raw else { continue };
        let catalog = match &prepared {
            Prepared::Collection(source) => {
                use openkart_content::Kind;
                let kind = match kind {
                    AssetKind::Track => Kind::Track,
                    AssetKind::Kart => Kind::Kart,
                    AssetKind::Character => Kind::Character,
                };
                let entries = super::content::entries(source, kind, request.region);
                let mut exact = entries.iter().filter(|e| {
                    e.id.eq_ignore_ascii_case(raw)
                        || e.id.split_once('/').is_some_and(|(_, short)| short == raw)
                });
                // Literal short IDs stay non-interactive when unique. Resolve
                // ambiguous short IDs against only those candidates.
                if let Some(first) = exact.next() {
                    let mut hits = vec![first.clone()];
                    hits.extend(exact.cloned());
                    *target = if hits.len() == 1 {
                        Some(first.id.clone())
                    } else {
                        session.resolve(flag, raw, &hits, None)?
                    };
                } else if let Some(id) = session.resolve(flag, raw, &entries, None)? {
                    *target = Some(id);
                }
                continue;
            }
            Prepared::Data(Some((_, catalog))) => catalog,
            Prepared::Data(None) => unreachable!(),
        };
        let (query, suffix) = if kind == AssetKind::Track {
            raw.trim()
                .split_once(':')
                .map_or((raw.as_str(), None), |(q, v)| (q, Some(v)))
        } else {
            (raw.as_str(), None)
        };
        let entries = catalog.entries(kind);
        // Keep pack-specific exact aliases and track model validation in the runtime.
        let exact = catalog.resolve(kind, query);
        if let Some(id) = session.resolve(flag, query, entries, exact.as_deref().ok())? {
            let selector = suffix.map_or_else(|| id.clone(), |v| format!("{id}:{v}"));
            let resolved = catalog.resolve(kind, &selector)?;
            if suffix.is_some() {
                session
                    .resolved
                    .insert(format!("--{flag}"), resolved.clone());
            }
            *target = Some(resolved);
        } else {
            catalog.resolve(kind, raw)?;
        }
    }
    if let Prepared::Data(Some((pack, catalog))) = &mut prepared {
        // Only narrow multi-category searches when the vehicle is known here.
        // A mission or per-race equipment can still replace the profile kart.
        let grade = if args.appearance.needs_search()
            && (args.kart.is_some() || (args.story.is_none() && args.race_equipment.is_none()))
        {
            let row = args
                .kart_item_id
                .or_else(|| super::default_kart_row(resolved, profile))
                .filter(|_| args.kart.is_none());
            let items = pack.equipment_catalog()?;
            let rows = items.items(EquipmentSlot::Kart)?;
            // An item ID replaces the inherited model, which may be stale.
            let kart = match (row, request.kart.as_deref()) {
                (None, Some(query)) => Some(catalog.resolve(AssetKind::Kart, query)?),
                _ => None,
            };
            let grades = rows
                .iter()
                .filter(|r| match row {
                    Some(id) => r.id == id,
                    None => kart
                        .as_ref()
                        .is_some_and(|k| r.internal.as_ref() == Some(k)),
                })
                .map(|r| (r.id, r.row.attr("engineGrade")));
            match kart_grade(grades)? {
                KartGrade::Unique(grade) => Some(grade),
                KartGrade::Missing | KartGrade::Ambiguous => None,
            }
        } else {
            None
        };
        session.resolve_appearance(pack, &mut args.appearance, grade)?;
    }
    if args.screenshot.is_none() && !session.isolated {
        session.finish_and_print(args.bypass_param_confirm, std::env::args_os(), io::stderr())?;
    }
    Ok(prepared)
}

#[derive(Debug, PartialEq, Eq)]
enum KartGrade {
    Missing,
    Unique(u16),
    Ambiguous,
}

fn kart_grade<'a>(
    rows: impl IntoIterator<Item = (u16, Option<&'a str>)>,
) -> Result<KartGrade, String> {
    let mut grades = rows.into_iter().map(|(id, raw)| {
        raw.map(|value| value.trim().parse::<u16>())
            .transpose()
            .map_err(|_| format!("invalid engineGrade for kart item {id}"))
    });
    let first = grades.next().transpose()?.flatten();
    let mut result = first.map_or(KartGrade::Missing, KartGrade::Unique);
    // A missing grade cannot confirm another row's grade. Keep validating
    // after a disagreement so a later corrupt row is still reported.
    for grade in grades {
        if grade? != first {
            result = KartGrade::Ambiguous;
        }
    }
    Ok(result)
}

fn start(
    config: &Path,
    client: &Path,
    region: Region,
    interactive: bool,
) -> Session<io::StdinLock<'static>> {
    let mut path = config.as_os_str().to_owned();
    path.push(".params.json");
    Session {
        input: io::stdin().lock(),
        interactive,
        path: path.into(),
        isolated: false,
        scope: format!(
            "{:?} {:?}",
            client.canonicalize().as_deref().unwrap_or(client),
            region
        ),
        pending: BTreeMap::new(),
        resolved: Mapping::new(),
    }
}

impl Appearance {
    pub(super) fn slots(&mut self) -> [(EquipmentSlot, &'static str, &mut Option<String>); 7] {
        use EquipmentSlot::*;
        [
            (SkidMark, "skid-mark", &mut self.skid_mark),
            (Exhaust, "exhaust", &mut self.exhaust),
            (TailLight, "tail-light", &mut self.tail_light),
            (Wrap, "wrap", &mut self.wrap),
            (Color, "color", &mut self.color),
            (Plate, "plate", &mut self.plate),
            (Decal, "decal", &mut self.decal),
        ]
    }

    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    fn needs_search(&mut self) -> bool {
        self.slots()
            .iter()
            .any(|(_, _, q)| q.as_ref().is_some_and(|q| q.trim().parse::<u16>().is_err()))
    }

    // A run can defer grade selection to the runtime. Persist concrete IDs
    // only after matching the selected kart's category in the editor.
    pub(super) fn selection(&self, grade: Option<u16>) -> RaceEquipmentSelection {
        let item = |q: &Option<String>| {
            q.as_ref().map(|s| {
                if grade.is_some() {
                    if let Ok(id) = s.rsplit(':').next().unwrap().trim().parse() {
                        return EquipmentItem::Id(id);
                    }
                }
                EquipmentItem::Name(s.clone())
            })
        };
        let mut e = RaceEquipmentSelection {
            skid_mark_id: item(&self.skid_mark),
            parts_booster_effect12_id: item(&self.exhaust),
            color_id: item(&self.color),
            plate_id: item(&self.plate),
            decal_id: item(&self.decal),
            ..Default::default()
        };
        // Qualified selectors already specify the category. Preserve that
        // information in the check report and share, even without a grade.
        let modern = |slot: EquipmentSlot, value: &Option<String>| {
            grade == Some(9)
                || (grade.is_none()
                    && value
                        .as_deref()
                        .and_then(|s| s.trim().split_once(':'))
                        .is_some_and(|(tag, _)| tag.eq_ignore_ascii_case(slot.categories()[1].0)))
        };
        if modern(EquipmentSlot::TailLight, &self.tail_light) {
            e.parts_tail_lamp12_id = item(&self.tail_light);
        } else {
            e.parts_tail_lamp_id = item(&self.tail_light);
        }
        if modern(EquipmentSlot::Wrap, &self.wrap) {
            e.parts_coating12_id = item(&self.wrap);
        } else {
            e.parts_coating_id = item(&self.wrap);
        }
        e
    }

    pub(super) fn catalog(
        pack: &mut RacePack,
        grade: Option<u16>,
    ) -> Result<serde_json::Value, String> {
        let equipment = pack.equipment_catalog()?;
        let mut view = serde_json::json!({});
        for (slot, flag, _) in Self::default().slots() {
            view[flag] = equipment
                .items(slot)?
                .into_iter()
                .filter(|r| compatible(r.grade, Some(grade.unwrap_or_default())))
                .map(|r| serde_json::json!({"id":r.key(slot),"name":r.title.or(r.internal)}))
                .collect();
        }
        Ok(view)
    }
}

pub(super) fn compatible(category: u8, grade: Option<u16>) -> bool {
    category == 0 || grade.is_none_or(|g| g == u16::from(category))
}

impl<R: BufRead> Session<R> {
    fn resolve_appearance(
        &mut self,
        pack: &mut RacePack,
        args: &mut Appearance,
        grade: Option<u16>,
    ) -> Result<(), String> {
        for (slot, flag, target) in args.slots() {
            let Some(query) = target.as_deref() else {
                continue;
            };
            if query.trim().parse::<u16>().is_ok() {
                continue;
            }
            let equipment = pack.equipment_catalog()?;
            let items = equipment.items(slot)?;
            let normalized = query.trim().to_lowercase();
            let entries: Vec<_> = items
                .into_iter()
                .filter(|r| compatible(r.grade, grade))
                .map(|item| {
                    // Internal names remain valid even when list shows a localized title.
                    let id = item.key(slot);
                    let name = if item
                        .internal
                        .as_ref()
                        .is_some_and(|n| n.to_lowercase() == normalized)
                    {
                        item.internal
                    } else {
                        item.title.or(item.internal)
                    };
                    AssetEntry {
                        id,
                        name,
                        aliases: Vec::new(),
                    }
                })
                .collect();
            // A qualified key is an exact category request, never fuzzy-match
            // it to a different generation with a similar key.
            if query.trim().split_once(':').is_some_and(|(tag, _)| {
                slot.categories()
                    .iter()
                    .any(|(name, _, _)| tag.eq_ignore_ascii_case(name))
            }) && !entries
                .iter()
                .any(|e| e.id.eq_ignore_ascii_case(query.trim()))
            {
                return Err(format!("unknown or incompatible --{flag} key {query:?}"));
            }
            if let Some(id) = self.resolve(flag, query, &entries, None)? {
                *target = Some(id);
            } else if !entries
                .iter()
                .any(|e| e.id.eq_ignore_ascii_case(query.trim()))
            {
                return Err(format!("no --{flag} item matched {query:?}"));
            }
        }

        Ok(())
    }
}

fn mappings(path: &Path) -> Result<Mapping, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Mapping::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn lock_mappings(path: &Path) -> io::Result<fs::File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // The mapping is replaced on each save. Keep the sidecar in place so
    // waiting and newly arriving writers always lock the same file.
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_added_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn persist_mappings(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

type Mapping = BTreeMap<String, String>;

struct Session<R> {
    input: R,
    interactive: bool,
    path: PathBuf,
    isolated: bool,
    scope: String,
    pending: Mapping,
    resolved: Mapping,
}

pub(super) fn confirmation(value: &str, default: bool) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "" => Some(default),
        "y" | "yes" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

impl<R: BufRead> Session<R> {
    fn read(&mut self, prompt: &str) -> Result<String, String> {
        eprint!("{prompt} ");
        io::stderr().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        if self.input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("input closed; run cancelled".into());
        }
        Ok(line.trim().to_lowercase())
    }

    fn confirm(&mut self, prompt: &str, default: bool) -> Result<bool, String> {
        loop {
            if let Some(answer) = confirmation(&self.read(prompt)?, default) {
                return Ok(answer);
            }
            eprintln!("Enter y or n.");
        }
    }

    fn resolve(
        &mut self,
        flag: &str,
        raw: &str,
        entries: &[AssetEntry],
        alias: Option<&str>,
    ) -> Result<Option<String>, String> {
        let query = raw.trim();
        if query.is_empty() || entries.iter().any(|e| e.id.eq_ignore_ascii_case(query)) {
            return Ok(None);
        }
        let mut hits: Vec<_> = entries
            .iter()
            .filter(|e| e.names().any(|n| n.eq_ignore_ascii_case(query)))
            .collect();
        if hits.is_empty() {
            if let Some(id) = alias {
                hits.extend(entries.iter().filter(|e| e.id == id));
            } else {
                hits = keyword_matches(entries, query);
            }
        }
        let selected = match hits.as_slice() {
            [] => return Ok(None),
            [one] => *one,
            _ => {
                let key = format!("{} --{flag} {}", self.scope, query.to_lowercase());
                let saved = if self.isolated {
                    Mapping::new()
                } else {
                    mappings(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?
                };
                if let Some(hit) = hits.iter().find(|e| saved.get(&key) == Some(&e.id)) {
                    *hit
                } else {
                    eprintln!("--{flag} {query:?}:");
                    for (i, hit) in hits.iter().enumerate() {
                        eprintln!(
                            "  {}. {}  {}",
                            i + 1,
                            hit.id,
                            hit.name.as_deref().unwrap_or("")
                        );
                    }
                    if !self.interactive {
                        return Err(format!("ambiguous --{flag} {query:?}; pass an exact ID"));
                    }
                    let chosen = loop {
                        let answer = self.read("Choose a number (q to cancel):")?;
                        if answer == "q" {
                            return Err("run cancelled".into());
                        }
                        if let Ok(n) = answer.parse::<usize>() {
                            if (1..=hits.len()).contains(&n) {
                                break hits[n - 1];
                            }
                        }
                    };
                    if self.confirm("Remember this choice? [y/N]", false)? {
                        self.pending.insert(key, chosen.id.clone());
                    }
                    chosen
                }
            }
        };
        if !self.isolated {
            self.resolved
                .insert(format!("--{flag}"), selected.id.clone());
            eprintln!(
                "--{flag} {query:?} -> {}  {}",
                selected.id,
                selected.name.as_deref().unwrap_or("")
            );
        }
        Ok(Some(selected.id.clone()))
    }

    fn finish_and_print(
        &mut self,
        bypass: bool,
        argv: impl IntoIterator<Item = OsString>,
        mut output: impl Write,
    ) -> Result<(), String> {
        self.finish(bypass)?;
        if !self.resolved.is_empty() {
            let command = rerun_command(argv, &self.resolved);
            writeln!(output, "Run again:\n{command}").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn finish(&mut self, bypass: bool) -> Result<(), String> {
        if !self.resolved.is_empty()
            && self.interactive
            && !bypass
            && !self.confirm("Use these parameters? [Y/n]", true)?
        {
            return Err("run cancelled".into());
        }
        self.save_pending(persist_mappings)
    }

    fn save_pending(
        &mut self,
        persist: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
    ) -> Result<(), String> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let save_error = |e: io::Error| format!("cannot save {}: {e}", self.path.display());
        let _lock = lock_mappings(&self.path).map_err(save_error)?;
        let mut map = mappings(&self.path)?;
        for (key, id) in &self.pending {
            map.insert(key.clone(), id.clone());
        }
        let bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
        persist(&self.path, &bytes).map_err(save_error)?;
        self.pending.clear();
        Ok(())
    }
}

pub(super) fn story_command(
    argv: impl IntoIterator<Item = OsString>,
    client: &Path,
    mission: &str,
) -> String {
    let mut args: Vec<_> = argv.into_iter().collect();
    if !args
        .iter()
        .any(|a| a == "--client" || a.to_string_lossy().starts_with("--client="))
    {
        args.extend(["--client".into(), client.as_os_str().to_owned()]);
    }
    rerun_command(args, &Mapping::from([("--story".into(), mission.into())]))
}

// Preserve portable options and remove inherited, process-specific endpoints.
fn rerun_command(argv: impl IntoIterator<Item = OsString>, resolved: &Mapping) -> String {
    let mut argv = argv.into_iter();
    let mut words = Vec::new();
    if let Some(program) = argv.next() {
        words.push(quote(&program.to_string_lossy()));
    }
    while let Some(arg) = argv.next() {
        let arg = arg.to_string_lossy();
        if matches!(arg.split('=').next(), Some("--events-v1" | "--preview-v1")) {
            if !arg.contains('=') {
                argv.next();
            }
            continue;
        }
        if let Some(id) = resolved.get(arg.as_ref()) {
            argv.next();
            words.push(arg.into_owned());
            words.push(quote(id));
        } else if let Some((flag, id)) = arg
            .split_once('=')
            .and_then(|(flag, _)| resolved.get(flag).map(|id| (flag, id)))
        {
            words.push(quote(&format!("{flag}={id}")));
        } else {
            words.push(quote(&arg));
        }
    }
    let mut command = words.join(" ");
    if words.iter().any(|w| w == "session") {
        command.push_str("  # recreate session endpoints before launching");
    }
    if cfg!(windows) {
        format!("& {command}")
    } else {
        command
    }
}

pub(crate) fn quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./:-=".contains(&c))
    {
        return word.to_owned();
    }
    if cfg!(windows) {
        // PowerShell also interprets typographic apostrophes as delimiters.
        let mut quoted = String::from("'");
        for c in word.chars() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                quoted.push(c);
            }
            quoted.push(c);
        }
        quoted.push('\'');
        quoted
    } else {
        // Close the POSIX quoted segment, escape the apostrophe, then reopen.
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Command};
    use clap::Parser;

    fn session<'a>(input: &'a str, name: &str) -> Session<&'a [u8]> {
        Session {
            input: input.as_bytes(),
            interactive: true,
            isolated: false,
            path: std::env::temp_dir().join(format!("openkart-{}-{name}.json", std::process::id())),
            scope: "test".into(),
            pending: Mapping::new(),
            resolved: Mapping::new(),
        }
    }

    fn rows() -> Vec<AssetEntry> {
        [("sky", "森林"), ("sky2", "森林小径")]
            .into_iter()
            .map(|(id, name)| AssetEntry {
                aliases: Vec::new(),
                id: id.into(),
                name: Some(name.into()),
            })
            .collect()
    }

    #[test]
    fn only_consistent_kart_rows_narrow_appearance_search() {
        assert_eq!(kart_grade([]), Ok(KartGrade::Missing));
        assert_eq!(kart_grade([(1, None)]), Ok(KartGrade::Missing));
        let valid = (1, Some("9"));
        assert_eq!(
            kart_grade([valid, (2, Some("9"))]),
            Ok(KartGrade::Unique(9))
        );
        for other in [(2, None), (2, Some("8"))] {
            assert_eq!(kart_grade([valid, other]), Ok(KartGrade::Ambiguous));
            assert_eq!(kart_grade([other, valid]), Ok(KartGrade::Ambiguous));
        }
    }

    #[test]
    fn corrupt_engine_grade_never_leaves_a_unique_match() {
        let valid = (1, Some("9"));
        let corrupt = (2, Some("bad"));
        for rows in [
            vec![valid, corrupt],
            vec![corrupt, valid],
            vec![valid, (3, Some("8")), corrupt],
        ] {
            assert_eq!(
                kart_grade(rows).unwrap_err(),
                "invalid engineGrade for kart item 2"
            );
        }
    }

    #[test]
    fn appearance_keywords_use_the_same_confirmation_and_grade_filter() {
        let mut s = session("y\n", "appearance");
        let choices = [AssetEntry {
            aliases: Vec::new(),
            id: "test:42".into(),
            name: Some("测试占位甲".into()),
        }];
        assert_eq!(
            s.resolve("wrap", "试占", &choices, None)
                .unwrap()
                .as_deref(),
            Some("test:42")
        );
        s.finish(false).unwrap();
        assert!(compatible(0, Some(9)));
        assert!(!compatible(8, Some(9)));
        assert!(compatible(8, Some(8)));
    }

    #[test]
    fn rerun_only_after_successful_search_and_confirmation() {
        for (query, input, bypass, printed, ok) in [
            ("SKY", "", false, false, true),
            ("小径", "n\n", false, false, false),
            ("小径", "y\n", false, true, true),
            ("小径", "", true, true, true),
        ] {
            let mut s = session(input, "rerun");
            let mut output = Vec::new();
            s.resolve("track", query, &rows(), None).unwrap();
            let argv = ["openkart", "--track", query, "--laps", "2"].map(OsString::from);
            assert_eq!(s.finish_and_print(bypass, argv, &mut output).is_ok(), ok);
            let text = String::from_utf8(output).unwrap();
            if printed {
                assert!(text.ends_with("openkart --track sky2 --laps 2\n"));
            } else {
                assert!(text.is_empty());
            }
        }
    }

    #[test]
    fn session_rerun_strips_both_endpoint_forms() {
        for args in [
            vec![
                "openkart",
                "session",
                "--events-v1",
                "12345",
                "--preview-v1=private-service",
            ],
            vec![
                "openkart",
                "session",
                "--events-v1=12345",
                "--preview-v1",
                "private-service",
            ],
        ] {
            let hint = rerun_command(args.into_iter().map(OsString::from), &Mapping::new());
            assert!(!hint.contains("12345") && !hint.contains("private-service"));
            assert!(hint.contains("recreate session endpoints"));
        }
    }

    #[test]
    fn story_command_preserves_options_and_selects_one_mission() {
        for flags in [vec!["--story", "play"], vec!["--story=play"]] {
            let args = ["openkart", "run", "--headless"]
                .into_iter()
                .chain(flags)
                .map(OsString::from);
            let cmd = story_command(args, Path::new("my data"), "chapter1:8");
            assert!(cmd.ends_with(" --client 'my data'"));
            assert!(cmd.contains("openkart run --headless --story"));
            assert!(cmd.contains("chapter1:8"));
            assert!(!cmd.contains("play"));
        }
    }

    #[test]
    fn rerun_preserves_global_options_and_quotes_shell_arguments() {
        let argv = [
            "openkart",
            "--config",
            "rider's config",
            "run",
            "--client",
            "my data",
            "--track=road",
            "--kart",
            "exact",
            "--wrap",
            "blue",
            "--controls",
            "$(echo $HOME);*",
            "--headless",
            "--ticks",
            "10",
        ];
        let resolved = Mapping::from([
            ("--track".into(), "sky:model".into()),
            ("--wrap".into(), "coat:2".into()),
        ]);
        let command = rerun_command(argv.map(OsString::from), &resolved);
        let prefix = if cfg!(windows) {
            "& openkart --config 'rider''s config'"
        } else {
            "openkart --config 'rider'\\''s config'"
        };
        assert_eq!(command, format!("{prefix} run --client 'my data' --track=sky:model --kart exact --wrap coat:2 --controls '$(echo $HOME);*' --headless --ticks 10"));
    }

    #[test]
    fn bypass_defaults_off_and_parses_on_both_entry_points() {
        assert!(
            !Cli::try_parse_from(["openkart", "--track", "sky"])
                .unwrap()
                .run
                .bypass_param_confirm
        );
        for args in [
            vec!["openkart", "run", "--bypass-param-confirm"],
            vec!["openkart", "--bypass-param-confirm"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            let run = match cli.command {
                Some(Command::Run { args, .. }) => args,
                _ => cli.run,
            };
            assert!(run.bypass_param_confirm);
        }
    }

    #[test]
    fn exact_id_needs_no_input_and_full_name_beats_substrings() {
        let mut s = session("", "exact");
        assert_eq!(s.resolve("track", "SKY", &rows(), None).unwrap(), None);
        s.finish(false).unwrap();
        assert_eq!(
            s.resolve("track", "森林", &rows(), None)
                .unwrap()
                .as_deref(),
            Some("sky")
        );
    }

    #[test]
    fn unique_keyword_confirms_once_and_handles_eof_cancel_and_bypass() {
        for (input, bypass, ok) in [
            ("\n", false, true),
            ("n\n", false, false),
            ("", false, false),
            ("", true, true),
        ] {
            let mut s = session(input, "unique");
            for flag in ["track", "wrap"] {
                assert_eq!(
                    s.resolve(flag, "小径", &rows(), None).unwrap().as_deref(),
                    Some("sky2")
                );
            }
            assert_eq!(s.finish(bypass).is_ok(), ok);
        }
    }

    #[test]
    fn choose_save_reuse_and_reject_stale_or_unrelated_mappings() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session("0\n3\n2\ny\n", "saved");
        s.path = dir.path().join("config.params.json");
        assert_eq!(
            s.resolve("track", "森", &rows(), None).unwrap().as_deref(),
            Some("sky2")
        );
        s.finish(true).unwrap();
        let mut next = session("", "saved");
        next.path = s.path;
        next.interactive = false;
        assert_eq!(
            next.resolve("track", "森", &rows(), None)
                .unwrap()
                .as_deref(),
            Some("sky2")
        );
        next.isolated = true;
        assert!(next.resolve("track", "森", &rows(), None).is_err());
        next.isolated = false;
        assert!(next.resolve("kart", "森", &rows(), None).is_err());
        let mut changed = rows();
        changed[1].id = "other".into();
        assert!(next.resolve("track", "森", &changed, None).is_err());
        next.scope = "other".into();
        assert!(next.resolve("track", "森", &rows(), None).is_err());
    }

    #[test]
    fn at15_concurrent_saves_merge_both_choices_with_existing_mappings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.params.json");
        fs::write(&path, br#"{"old":"kept"}"#).unwrap();
        let sessions = [("track", "1\ny\n"), ("kart", "2\ny\n")].map(|(flag, input)| {
            let mut s = session(input, flag);
            s.path = path.clone();
            s.resolve(flag, "森", &rows(), None).unwrap();
            s
        });
        let ready = std::sync::Barrier::new(sessions.len());
        std::thread::scope(|scope| {
            for mut s in sessions {
                let ready = &ready;
                scope.spawn(move || {
                    ready.wait();
                    s.finish(true).unwrap();
                });
            }
        });
        assert_eq!(
            mappings(&path).unwrap(),
            Mapping::from([
                ("old".into(), "kept".into()),
                ("test --track 森".into(), "sky".into()),
                ("test --kart 森".into(), "sky2".into()),
            ])
        );
    }

    #[test]
    fn at15_failed_persist_keeps_choices_for_retry_and_removes_tempfile() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session("2\ny\n", "retry");
        s.path = dir.path().join("config.params.json");
        s.resolve("track", "森", &rows(), None).unwrap();
        let expected = Mapping::from([("test --track 森".into(), "sky2".into())]);
        let error = s
            .save_pending(|path, bytes| {
                // A directory at the destination prevents the final rename.
                fs::create_dir(path)?;
                persist_mappings(path, bytes)
            })
            .unwrap_err();
        assert!(error.contains("cannot save"));
        fs::remove_dir(&s.path).unwrap();
        s.finish(true).unwrap();
        assert_eq!(mappings(&s.path).unwrap(), expected);
        assert!(s.pending.is_empty());
        assert!(s.path.with_added_extension("lock").is_file());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn missing_mappings_start_empty_but_corrupt_choices_are_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session("1\ny\n", "missing");
        s.path = dir.path().join("config.params.json");
        assert!(mappings(&s.path).unwrap().is_empty());
        s.resolve("track", "森", &rows(), None).unwrap();
        for corrupt in [r#"{"unfinished":"#, r#"{"test --track 森":42}"#] {
            fs::write(&s.path, corrupt).unwrap();
            let error = s.resolve("track", "森", &rows(), None).unwrap_err();
            assert!(error.contains(s.path.to_str().unwrap()));
            assert!(s.finish(true).is_err());
            assert_eq!(fs::read_to_string(&s.path).unwrap(), corrupt);
        }
    }

    #[test]
    fn declining_save_or_launch_leaves_no_mapping() {
        for input in ["1\n\ny\n", "2\ny\nn\n"] {
            let mut s = session(input, "cancel");
            s.resolve("track", "森", &rows(), None).unwrap();
            assert_eq!(s.finish(false).is_ok(), input.ends_with("y\n"));
            assert!(!s.path.exists());
        }
    }

    #[test]
    fn automation_disables_prompts_even_on_a_terminal() {
        let mut args = Cli::try_parse_from(["openkart", "--track", "森"])
            .unwrap()
            .run;
        assert!(can_prompt(&args, false, true));
        args.one_shot = true;
        assert!(!can_prompt(&args, false, true));
        args.one_shot = false;
        assert!(!can_prompt(&args, true, true));
        assert!(!can_prompt(&args, false, false));
        args.headless = true;
        assert!(!can_prompt(&args, false, true));
        args.headless = false;
        args.screenshot = Some("frame.png".into());
        assert!(!can_prompt(&args, false, true));
    }

    #[test]
    fn exact_kart_alias_beats_partial_name() {
        let mut entries = rows();
        entries[0].name = Some("标准版".into());
        entries[0].aliases.push("森林".into());
        let mut s = session("", "kart-alias");
        s.interactive = false;
        assert_eq!(
            s.resolve("kart", "森林", &entries, None)
                .unwrap()
                .as_deref(),
            Some("sky")
        );
    }

    #[test]
    fn ranked_keywords_keep_unique_hits_and_prompt_for_tied_classes() {
        let mut entries = rows();
        entries[0].name = Some("城镇 高速公路".into());
        entries[1].name = Some("城镇大高速公路".into());
        let mut s = session("1\nn\n", "ranked");
        s.interactive = false;
        for q in ["城镇高速公路", "城镇高速", "城镇 高"] {
            assert_eq!(
                s.resolve("track", q, &entries, None).unwrap().as_deref(),
                Some("sky")
            );
        }
        assert_eq!(
            s.resolve("track", "高速", &entries, Some("sky2"))
                .unwrap()
                .as_deref(),
            Some("sky2")
        );
        entries.reverse();
        assert!(s
            .resolve("track", "城高路", &entries, None)
            .unwrap_err()
            .contains("ambiguous"));
        s.interactive = true;
        assert_eq!(
            s.resolve("track", "城高路", &entries, None)
                .unwrap()
                .as_deref(),
            Some("sky")
        );
        s.finish(true).unwrap();
    }

    #[test]
    fn noninteractive_never_reads_or_guesses() {
        let mut s = session("1\ny\n", "script");
        s.interactive = false;
        assert!(s.resolve("track", "森", &rows(), None).is_err());
        assert!(s.resolve("track", "小径", &rows(), None).unwrap().is_some());
        s.finish(false).unwrap();
        assert_eq!(s.input, b"1\ny\n");
    }
}
