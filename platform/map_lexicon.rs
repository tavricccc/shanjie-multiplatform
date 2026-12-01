use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

fn write_image(source: &Path, staged: &Path) -> Result<(), String> {
    let image = core::lexbin::build_image(source)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staged)
        .map_err(|error| error.to_string())?;
    file.write_all(&image).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [source, staged] = args.as_slice() else {
        eprintln!("Usage: map-lexicon DATA_DIR NEW_STAGE_FILE");
        std::process::exit(2);
    };
    if let Err(error) = write_image(Path::new(source), Path::new(staged)) {
        eprintln!("Cannot build lexicon-core.sjlx: {error}");
        std::process::exit(1);
    }
}
