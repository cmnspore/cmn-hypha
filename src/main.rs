use std::process::ExitCode;

use hypha::cli;

fn main() -> ExitCode {
    let prepared = match cli::main_cli().prepare(std::env::args_os()) {
        Ok(prepared) => prepared,
        Err(exit) => return exit,
    };
    let mut emitter = prepared.emitter();
    cli::execute(prepared.command, &mut emitter)
}
