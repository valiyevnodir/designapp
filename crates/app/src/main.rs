mod gtk_gui;
mod pages_list;
mod panel;

use document::file::{open_checked_from_path, save_to_path};
use document::load::{extract_json, ContentStatus};
use document::model::{for_each_object, Document};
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
        [cmd, path, count] if cmd.as_str() == "sample" => match count.parse::<usize>() {
            Ok(n) if (1..=500).contains(&n) => {
                match save_to_path(&Document::sample_pages(n), Path::new(path)) {
                    Ok(()) => {
                        println!("Saved {path} ({n} pages)");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                }
            }
            _ => {
                eprintln!("The page count must be a whole number from 1 to 500.");
                ExitCode::FAILURE
            }
        },
        [cmd, path] if cmd.as_str() == "info" => match open_checked_from_path(Path::new(path)) {
            Ok(loaded) => {
                let doc = &loaded.document;
                println!("{path}: {} page(s)", doc.pages.len());
                for (i, page) in doc.pages.iter().enumerate() {
                    let mut all = 0;
                    for_each_object(&page.objects, &mut |_| all += 1);
                    println!(
                        "  Page {}: {:.1} x {:.1} mm, {} object(s), {} counting those inside groups",
                        i + 1,
                        page.width.to_mm(),
                        page.height.to_mm(),
                        page.objects.len(),
                        all
                    );
                }
                match loaded.status {
                    ContentStatus::Unchanged => println!(
                        "  Editable data: present; pages unchanged since DesignApp saved them"
                    ),
                    ContentStatus::ChangedOutside => println!(
                        "  Editable data: present; pages were CHANGED by another program after DesignApp saved them"
                    ),
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        [cmd, path] if cmd.as_str() == "extract" => match std::fs::read(path) {
            Ok(bytes) => match extract_json(&bytes) {
                Ok(json) => {
                    println!("{}", String::from_utf8_lossy(&json));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            },
            Err(e) => {
                eprintln!("Could not read the file ({e}).");
                ExitCode::FAILURE
            }
        },
        [cmd] if cmd.as_str() == "window" => run_window(None),
        [cmd, path] if cmd.as_str() == "window" => run_window(Some(PathBuf::from(path))),
        _ => {
            println!("DesignApp (early development)");
            println!("Usage:");
            println!("  designapp sample <file.pdf> [pages]   write a sample document");
            println!("  designapp info <file.pdf>      open a file and show a summary");
            println!("  designapp extract <file.pdf>   print the embedded editable data (JSON)");
            println!("  designapp window [file.pdf]    open a window (a new document if no file;");
            println!("                                 a file from outside the library is copied into it)");
            ExitCode::SUCCESS
        }
    }
}

fn run_window(path: Option<PathBuf>) -> ExitCode {
    gtk_gui::run(path);
    ExitCode::SUCCESS
}
