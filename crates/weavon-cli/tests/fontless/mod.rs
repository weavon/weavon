use std::process::Command;

use weavon_testkit::folder::Folder;

pub(super) struct TempDir(pub(super) Folder);

impl TempDir {
    pub(super) fn new(name: &str) -> Self {
        Self(Folder::new(&format!("check-fallback-{name}")).with("pandoc"))
    }

    pub(super) fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("PANDOC_USER_DATA_DIR")
            .env_remove("PANDOC_DATA_DIRS")
            .env_remove("APPDATA")
            .env("HOME", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .args(args);
        if !args.contains(&"--sandbox") {
            command.env("WEAVON_NO_SYSTEM_FONTS", "1");
        }
        // Other subcommands read the default data folder under XDG_DATA_HOME.
        if args
            .first()
            .is_some_and(|arg| *arg == "check" || arg.starts_with('-'))
        {
            command.arg("--data-dir").arg(self.0.join("pandoc"));
        }
        command
    }
}
