// Keep the aliases small. Cargo and wheel installers put all commands in the same directory.
use std::{env, io, process::Command};

fn main() -> io::Result<()> {
    let path =
        env::current_exe()?.with_file_name(format!("promptvault{}", env::consts::EXE_SUFFIX));
    let mut command = Command::new(path);
    if env!("CARGO_BIN_NAME").ends_with("-sync") {
        command.arg("sync");
    }
    command.args(env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        std::process::exit(command.status()?.code().unwrap_or(1))
    }
}
