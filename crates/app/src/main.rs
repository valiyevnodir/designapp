mod gtk_gui;

use document::file::{open_from_path, save_to_path};
use document::model::Document;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd.as_str() == "sample" => {
            match save_to_path(&Document::sample(), Path::new(path)) {
                Ok(()) => {
                    println!("Saved {path}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        [cmd, path] if cmd.as_str() == "info" => match open_from_path(Path::new(path)) {
            Ok(doc) => {
                println!("{path}: {} page(s)", doc.pages.len());
                for (i, page) in doc.pages.iter().enumerate() {
                    println!(
                        "  Page {}: {:.1} x {:.1} mm, {} object(s)",
                        i + 1,
                        page.width.to_mm(),
                        page.height.to_mm(),
                        page.objects.len()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        [cmd] if cmd.as_str() == "window" => run_window(Document::sample(), None),
        [cmd, path] if cmd.as_str() == "window" => match open_from_path(Path::new(path)) {
            Ok(doc) => run_window(doc, Some(PathBuf::from(path))),
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            println!("DesignApp (early development)");
            println!("Usage:");
            println!("  designapp sample <file.pdf>   write a sample document");
            println!("  designapp info <file.pdf>     open a file and show a summary");
            println!("  designapp window [file.pdf]   open a window (sample document if no file)");
            ExitCode::SUCCESS
        }
    }
}

fn run_window(doc: Document, path: Option<PathBuf>) -> ExitCode {
    gtk_gui::run(doc, path);
    ExitCode::SUCCESS
}
