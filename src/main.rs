use std::process::ExitCode;

fn main() -> ExitCode {
    match yl_ime_wayland::Ime::connect().and_then(|ime| ime.run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("yl-ime: {e}");
            ExitCode::FAILURE
        }
    }
}
