//! The output paths of a book target and the copies of its assets.

use super::*;
use crate::Result;
use crate::subcommands::output_record::Journal;

struct FileKey {
    path: String,
    #[cfg(unix)]
    identity: Option<(u64, u64)>,
}

impl FileKey {
    fn resolved(path: &Path) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            path: path_key(path),
            #[cfg(unix)]
            identity: std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino())),
        }
    }
}

pub(super) fn path_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        windows_key(&path.to_string_lossy())
    }
    #[cfg(not(windows))]
    weavon::os_path::encode(path.as_os_str()).to_lowercase()
}

#[cfg(any(windows, test))]
fn windows_key(path: &str) -> String {
    let path = path.replace('/', r"\").to_lowercase();
    if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{unc}");
    }
    if let Some(drive) = path.strip_prefix(r"\\?\")
        && matches!(drive.as_bytes(), [b'a'..=b'z', b':', b'\\', ..])
    {
        return drive.to_owned();
    }
    path
}

/// Completion state of a shared asset copy.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AssetCopyState {
    InProgress,
    Succeeded,
    Failed(String),
}

/// Coordinates workers that reference the same copied asset destination.
pub(super) struct AssetCopyTracker {
    state: Mutex<AssetCopyState>,
    condvar: Condvar,
}

impl AssetCopyTracker {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(AssetCopyState::InProgress),
            condvar: Condvar::new(),
        }
    }

    pub(super) fn finish(&self, result: std::result::Result<(), String>) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = match result {
            Ok(()) => AssetCopyState::Succeeded,
            Err(msg) => AssetCopyState::Failed(msg),
        };
        self.condvar.notify_all();
    }

    #[cold]
    #[inline(never)]
    pub(super) fn wait(&self) -> std::result::Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match &*guard {
                AssetCopyState::InProgress => {
                    guard = self
                        .condvar
                        .wait(guard)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                AssetCopyState::Succeeded => return Ok(()),
                AssetCopyState::Failed(msg) => return Err(msg.clone()),
            }
        }
    }
}

/// Ensures waiting workers wake up with an error if the copying worker unwinds.
pub(super) struct AssetCopyGuard {
    tracker: Arc<AssetCopyTracker>,
    completed: bool,
}

impl AssetCopyGuard {
    pub(super) fn new(tracker: Arc<AssetCopyTracker>) -> Self {
        Self {
            tracker,
            completed: false,
        }
    }

    pub(super) fn finish(mut self, result: std::result::Result<(), String>) {
        self.completed = true;
        self.tracker.finish(result);
    }
}

impl Drop for AssetCopyGuard {
    fn drop(&mut self) {
        if !self.completed {
            self.tracker.finish(Err(
                cold!("asset copy interrupted before completion").to_owned()
            ));
        }
    }
}

/// Outcome of reserving a copied asset destination in [`OutputPlanner`].
pub(super) enum AssetReservation {
    /// Caller owns this destination and should write the asset bytes and complete the tracker.
    Write(Arc<AssetCopyTracker>),
    /// Identical source file was already reserved for this destination; wait for completion.
    Wait(Arc<AssetCopyTracker>),
}

#[derive(Default)]
struct FileIndex {
    paths: HashMap<String, usize>,
    #[cfg(unix)]
    ids: HashMap<(u64, u64), usize>,
}

impl FileIndex {
    fn get(&self, key: &FileKey) -> Option<usize> {
        if let Some(&index) = self.paths.get(&key.path) {
            return Some(index);
        }
        #[cfg(unix)]
        if let Some(id) = key.identity {
            return self.ids.get(&id).copied();
        }
        None
    }

    fn insert(&mut self, key: FileKey, index: usize) {
        self.paths.entry(key.path).or_insert(index);
        #[cfg(unix)]
        if let Some(id) = key.identity {
            self.ids.entry(id).or_insert(index);
        }
    }
}

enum Destination {
    Document(String),
    Asset(PathBuf, Arc<AssetCopyTracker>),
}

impl std::fmt::Display for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Document(role) => f.write_str(role),
            Self::Asset(path, _) => write!(f, "copied asset '{}'", path.display()),
        }
    }
}

/// Shared build output planner that reserves all inputs, document outputs,
/// generated index files (`search.json`, `llms.txt`, `llms-full.txt`), and
/// copied local assets so parallel workers never overwrite one another.
#[derive(Default)]
pub(super) struct OutputPlanner {
    book_mode: bool,
    input_index: FileIndex,
    inputs: Vec<(String, PathBuf)>,
    output_index: FileIndex,
    outputs: Vec<Destination>,
}

impl OutputPlanner {
    fn for_book() -> Self {
        Self {
            book_mode: true,
            ..Self::default()
        }
    }

    pub(super) fn register_input(&mut self, role: String, path: &Path) {
        let resolved = resolve_real_path(path).unwrap_or_else(|_| path.to_path_buf());
        let key = FileKey::resolved(&resolved);
        self.input_index.insert(key, self.inputs.len());
        self.inputs.push((role, resolved));
    }

    #[cold]
    #[inline(never)]
    pub(super) fn register_output(
        &mut self,
        role: String,
        path: &Path,
        approved_root: &Path,
        label: &str,
    ) -> Result<PathBuf> {
        let resolved = ensure_within_root(approved_root, path, label, &path.to_string_lossy())?;
        if resolved == approved_root {
            return Err(opt_err!(
                "weavon build: {} '{}' cannot overwrite output-dir itself",
                display: role,
                path.display()
            ));
        }
        let key = FileKey::resolved(&resolved);
        if let Some(index) = self.input_index.get(&key) {
            let (in_role, in_path) = self.inputs.at(index);
            return Err(opt_err!(
                "weavon build: {} '{}' would overwrite {} '{}'",
                display: role,
                resolved.display(),
                in_role,
                in_path.display()
            ));
        }
        if let Some(index) = self.output_index.get(&key) {
            let prev = self.outputs.at(index);
            let guidance = if self.book_mode {
                cold!("Rename a target or set distinct `output-file` values in weavon.yaml.")
            } else {
                cold!(
                    "Rename an input file, or pass explicit input paths or a glob (for example: weavon build '*.md')."
                )
            };
            return Err(opt_err!(
                "weavon build: colliding outputs — {} and {} both write to '{}'. {}",
                display: prev,
                role,
                resolved.display(),
                guidance
            ));
        }
        self.output_index.insert(key, self.outputs.len());
        self.outputs.push(Destination::Document(role));
        Ok(resolved)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn reserve_asset(
        &mut self,
        dest: &Path,
        real_src: &Path,
        approved_root: &Path,
    ) -> Result<AssetReservation> {
        let resolved =
            ensure_within_root(approved_root, dest, "copied asset", &dest.to_string_lossy())?;
        if resolved == approved_root {
            return Err(opt_err!(
                "weavon build: copied asset '{}' cannot overwrite output-dir itself",
                display: dest.display()
            ));
        }
        let key = FileKey::resolved(&resolved);
        if let Some(index) = self.input_index.get(&key) {
            let (in_role, in_path) = self.inputs.at(index);
            return Err(opt_err!(
                "weavon build: copied asset '{}' would overwrite {} '{}'",
                display: resolved.display(),
                in_role,
                in_path.display()
            ));
        }
        if let Some(index) = self.output_index.paths.get(&key.path).copied() {
            let prev = self.outputs.at(index);
            let Destination::Asset(prev_src, tracker) = prev else {
                return Err(opt_err!(
                    "weavon build: copied asset '{}' collides with {}.",
                    display: resolved.display(),
                    prev
                ));
            };
            if prev_src == real_src {
                return Ok(AssetReservation::Wait(Arc::clone(tracker)));
            }
            return Err(opt_err!(
                "weavon build: colliding assets, '{}' and '{}' both copy to '{}'.",
                display: prev_src.display(),
                real_src.display(),
                resolved.display()
            ));
        }
        let tracker = Arc::new(AssetCopyTracker::new());
        self.output_index.paths.insert(key.path, self.outputs.len());
        self.outputs.push(Destination::Asset(
            real_src.to_path_buf(),
            Arc::clone(&tracker),
        ));
        Ok(AssetReservation::Write(tracker))
    }
}

/// Computes and validates all target output paths and HTML search index paths
/// for containment inside `approved_output_root` and zero collisions BEFORE
/// any worker spawns.
#[cold]
#[inline(never)]
pub(super) fn plan_target_outputs(
    output_dir: &str,
    approved_output_root: &Path,
    config: &ResolvedConfig,
    targets: &[TargetConfig],
    chapters: &[String],
    input_paths: &[PathBuf],
) -> Result<(Vec<TargetPlan>, OutputPlanner, Vec<PathBuf>)> {
    let is_multi_chapter = chapters.len() > 1;
    let html_search_count = targets
        .iter()
        .filter(|t| {
            is_html_target(&t.format) && t.search.or(config.search).unwrap_or(is_multi_chapter)
        })
        .count();

    let mut plans = Vec::with_capacity(targets.len());
    // The paths as the user names them: a link at an output path stays a link.
    let mut named_outputs = Vec::with_capacity(targets.len());
    let mut planner = OutputPlanner::for_book();
    for path in input_paths {
        planner.register_input("an input file".to_owned(), path);
    }

    let folder = weavon::os_path::decode(output_dir);
    for target in targets {
        let dest = if let Some(custom) = &target.output_file {
            if custom.is_empty()
                || Path::new(custom).is_absolute()
                || custom.starts_with('/')
                || custom.starts_with('\\')
            {
                return Err(opt_err!(
                    "weavon build: target '{}' output-file '{}' must be a relative path inside output-dir",
                    target.format,
                    custom
                ));
            }
            folder.join(custom)
        } else {
            weavon::os_path::decode(&target_output_path(output_dir, config, target, chapters))
                .into_owned()
        };

        let resolved_out = planner.register_output(
            weavon_data::concat3("target '", &target.format, "' output"),
            &dest,
            approved_output_root,
            &weavon_data::concat3("target '", &target.format, "' output-file"),
        )?;
        named_outputs.push(dest.clone());

        let enable_search = is_html_target(&target.format)
            && target.search.or(config.search).unwrap_or(is_multi_chapter);
        let (search_path, search_fetch_name) = if enable_search {
            let fetch_name = if html_search_count <= 1 {
                "search.json".to_owned()
            } else {
                let stem = resolved_out
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("index");
                weavon_data::concat2(stem, ".search.json")
            };
            let search_dest = dest
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(&folder)
                .join(&fetch_name);
            let resolved_search = planner.register_output(
                say!("target '{}' search index", (target.format)),
                &search_dest,
                approved_output_root,
                &say!("target '{}' search index", (target.format)),
            )?;
            named_outputs.push(search_dest);
            (Some(resolved_search), Some(fetch_name))
        } else {
            (None, None)
        };

        plans.push(TargetPlan {
            target: target.clone(),
            output_path: resolved_out,
            search_path,
            search_fetch_name,
        });
    }
    Ok((plans, planner, named_outputs))
}

/// Cleans previous planned target outputs when `--clean` is passed in book mode.
///
/// Only removes planned target output files and search indexes (never wiping
/// unrelated user files, symlinks, or source images that live in `output-dir`).
#[cold]
#[inline(never)]
pub(super) fn clean_book_outputs(input_paths: &[PathBuf], plans: &[TargetPlan]) -> Result<()> {
    let input_set: HashSet<String> = input_paths.iter().map(|p| path_key(p)).collect();
    for plan in plans {
        for path in std::iter::once(&plan.output_path).chain(plan.search_path.iter()) {
            if input_set.contains(&path_key(path)) {
                continue;
            }
            match std::fs::symlink_metadata(path) {
                Ok(meta) if !meta.is_dir() => {
                    if let Err(error) = std::fs::remove_file(path)
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        return Err(crate::io_error(
                            &path.to_string_lossy(),
                            "removeFile",
                            &error,
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn target_output_path(
    output_dir: &str,
    config: &ResolvedConfig,
    target: &TargetConfig,
    chapters: &[String],
) -> String {
    if let Some(custom) = &target.output_file {
        return join(output_dir, custom);
    }
    if matches!(
        FormatId::from_name(target.format.as_str()),
        Some(FormatId::Html | FormatId::Html5 | FormatId::Html4)
    ) {
        return join(output_dir, "index.html");
    }
    let stem = if let Some(out) = &config.output_file {
        file_stem(out)
    } else if chapters.len() == 1 {
        file_stem(&chapters[0])
    } else {
        "book"
    };
    let ext = output_extension(&target.format);
    join(output_dir, &weavon_data::concat3(stem, ".", ext))
}

/// Loads the output record of the book, checks and prunes it for the
/// planned outputs, and starts the journal of the build.
#[cold]
#[inline(never)]
pub(super) fn begin_book_record(
    cli: &BookCli,
    plans: &[TargetPlan],
    named_book_outputs: &[PathBuf],
    input_paths: &[PathBuf],
    approved_output_root: &Path,
) -> Result<(OutputRecord, Journal)> {
    let planned_book_outputs: Vec<PathBuf> = plans
        .iter()
        .flat_map(|p| std::iter::once(p.output_path.clone()).chain(p.search_path.clone()))
        .collect_vec();
    let mut record = OutputRecord::load(approved_output_root);
    record.check_planned(named_book_outputs, input_paths, cli.force)?;

    if cli.clean {
        note(cold!(
            "[WARNING] weavon build: '--clean' is deprecated; use '--clean-output' to delete build outputs or '--clean-markup' to clean markup."
        ));
    }
    let clean_output = cli.clean || cli.clean_output;
    record.prune(&planned_book_outputs, prune_rule(clean_output))?;
    if clean_output {
        clean_book_outputs(input_paths, plans)?;
    }
    let journal = record.begin(&planned_book_outputs)?;
    Ok((record, journal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_and_network_aliases_share_a_key() {
        assert_eq!(
            windows_key(r"\\?\C:\Book\A.HTML"),
            windows_key("c:/book/a.html")
        );
        assert_eq!(
            windows_key(r"\\?\UNC\Host\Share\Book\A.HTML"),
            windows_key("//host/share/book/a.html")
        );
        assert_ne!(
            windows_key(r"\\host\share\a"),
            windows_key(r"C:\host\share\a")
        );
    }

    #[test]
    fn a_large_plan_keeps_target_order_and_reports_the_first_collision() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join("weavon-planned-paths");
        let inputs: Vec<_> = (0..1024).map(|n| root.join(format!("{n}.md"))).collect();
        let targets: Vec<_> = (0..1024)
            .rev()
            .map(|n| TargetConfig {
                format: "html".into(),
                output_file: Some(format!("{n}.html")),
                ..Default::default()
            })
            .collect();
        let (plans, mut planner, names) = plan_target_outputs(
            root.to_str().unwrap(),
            &root,
            &ResolvedConfig::default(),
            &targets,
            &[],
            &inputs,
        )
        .unwrap();
        let expected: Vec<_> = (0..1024)
            .rev()
            .map(|n| root.join(format!("{n}.html")))
            .collect();
        assert_eq!(names, expected);
        assert!(plans.iter().map(|plan| &plan.output_path).eq(&expected));
        let path = root.join("0.HTML");
        let error = planner
            .register_output("last".into(), &path, &root, "output")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "weavon build: colliding outputs — target 'html' output and last both write to '{}'. Rename a target or set distinct `output-file` values in weavon.yaml.",
                path.display()
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_keep_the_first_input_and_output_roles() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("weavon-links-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let original = root.join("one");
        let alias = root.join("two");
        std::fs::write(&original, b"data").unwrap();
        std::fs::hard_link(&original, &alias).unwrap();
        let mut inputs = OutputPlanner::default();
        inputs.register_input("first".into(), &original);
        inputs.register_input("second".into(), &original);
        let error = inputs
            .register_output("out".into(), &alias, &root, "output")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "weavon build: out '{}' would overwrite first '{}'",
                alias.display(),
                original.display()
            )
        );
        let mut outputs = OutputPlanner::for_book();
        outputs
            .register_output("first".into(), &original, &root, "output")
            .unwrap();
        let error = outputs
            .register_output("other".into(), &alias, &root, "output")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "weavon build: colliding outputs — first and other both write to '{}'. Rename a target or set distinct `output-file` values in weavon.yaml.",
                alias.display()
            )
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
