//! The command-line tools (moved from the GTK app in Step 13f-4):
//! `designapp sample <file.pdf> [pages]`, `sample-text <file.pdf>`,
//! `info <file.pdf>`, `extract <file.pdf>`, `fonts`, `help`. Anything else
//! opens the window (`designapp [file.pdf]`, also `designapp window [file.pdf]`).

use document::file::{open_checked_from_path, save_to_path};
use document::load::{extract_json, ContentStatus};
use document::model::{for_each_object, Document};
use std::path::Path;
use std::process::ExitCode;

/// What the command line asks for.
pub enum Wanted {
    /// A command ran; the app ends with this result.
    Done(ExitCode),
    /// Open the window (with this file, if any).
    Window(Option<String>),
}

fn saved(result: Result<(), document::file::SaveError>, path: &str, note: &str) -> ExitCode {
    match result {
        Ok(()) => {
            println!("Saved {path}{note}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

pub fn run(args: &[String]) -> Wanted {
    let done = Wanted::Done;
    match args {
        [] => Wanted::Window(None),
        [cmd] if cmd == "window" => Wanted::Window(None),
        [cmd, path] if cmd == "window" => Wanted::Window(Some(path.clone())),
        [cmd, path] if cmd == "sample-text" => done(saved(save_to_path(&document::text::sample_document(), Path::new(path)), path, "")),
        [cmd, path] if cmd == "sample" => done(saved(save_to_path(&Document::sample(), Path::new(path)), path, "")),
        [cmd, path, count] if cmd == "sample" => match count.parse::<usize>() {
            Ok(n) if (1..=500).contains(&n) => done(saved(save_to_path(&Document::sample_pages(n), Path::new(path)), path, &format!(" ({n} pages)"))),
            _ => {
                eprintln!("The page count must be a whole number from 1 to 500.");
                done(ExitCode::FAILURE)
            }
        },
        [cmd, path, picture] if cmd == "sample-image" => done(sample_image(path, picture)),
        [cmd, path] if cmd == "info" => done(info(path)),
        [cmd, path] if cmd == "extract" => done(extract(path)),
        [cmd] if cmd == "fonts" => {
            list_fonts();
            done(ExitCode::SUCCESS)
        }
        [cmd] if matches!(cmd.as_str(), "help" | "--help" | "-h") => {
            help();
            done(ExitCode::SUCCESS)
        }
        [path] if !path.starts_with('-') => Wanted::Window(Some(path.clone())),
        _ => {
            help();
            done(ExitCode::FAILURE)
        }
    }
}

fn help() {
    println!("DesignApp (early development)");
    println!("Usage:");
    println!("  designapp [file.pdf]                  open the window (a new document if no file;");
    println!("                                        a file from outside the library is copied into it)");
    println!("  designapp sample <file.pdf> [pages]   write a sample document");
    println!("  designapp sample-text <file.pdf>      write a sample poster with text");
    println!("  designapp sample-image <file.pdf> <picture>  write a page showing a picture in every mode");
    println!("  designapp info <file.pdf>             open a file and show a summary");
    println!("  designapp extract <file.pdf>          print the embedded editable data (JSON)");
    println!("  designapp fonts                       list the fonts the app can use");
}

/// A test page: one picture as Fill, Fit, Crop and Tile in rectangles, and
/// as Fill in an ellipse with an outline.
fn sample_image(path: &str, picture: &str) -> ExitCode {
    use document::model::{Color, ImageMode, Object, ObjectKind, Stroke};
    use document::units::Length;
    let imported = match std::fs::read(picture).map_err(|e| e.to_string()).and_then(|b| document::image::import(&b)) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("Could not read {picture}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut doc = Document::sample_pages(1);
    doc.pages[0].objects.clear();
    let file_name = std::path::Path::new(picture).file_name().map(|n| n.to_string_lossy().to_string());
    doc.remember_import(&imported, file_name.as_deref());
    let template = editor::images::placed(&mut doc, 0, imported.data, imported.ppi, None, None);
    let ObjectKind::Rect(base) = &template.kind else { return ExitCode::FAILURE };
    let modes = [(ImageMode::Fill, 15.0, 15.0), (ImageMode::Fit, 110.0, 15.0), (ImageMode::Crop, 15.0, 110.0), (ImageMode::Tile, 110.0, 110.0)];
    for (mode, x, y) in modes {
        let mut b = base.clone();
        b.x = Length::from_mm(x);
        b.y = Length::from_mm(y);
        b.width = Length::from_mm(85.0);
        b.height = Length::from_mm(60.0);
        b.style.fill = Some(Color { r: 230, g: 230, b: 240 });
        let fill = b.style.image.as_mut().unwrap();
        fill.mode = mode;
        if mode == ImageMode::Crop {
            fill.crop = Some([-250_000, -250_000, 1_500_000, 1_500_000]);
        }
        if mode == ImageMode::Tile {
            fill.tile_width = Some(Length::from_mm(20.0));
        }
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Rect(b)));
    }
    let mut e = base.clone();
    e.x = Length::from_mm(50.0);
    e.y = Length::from_mm(200.0);
    e.width = Length::from_mm(110.0);
    e.height = Length::from_mm(80.0);
    e.style.stroke = Some(Stroke { color: Color { r: 0, g: 0, b: 0 }, width: Length::from_mm(1.0), join: Default::default(), ..Default::default() });
    let id = doc.new_id();
    doc.pages[0].objects.push(Object::new(id, ObjectKind::Ellipse(e)));
    saved(save_to_path(&doc, Path::new(path)), path, "")
}

fn info(path: &str) -> ExitCode {
    match open_checked_from_path(Path::new(path)) {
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
                ContentStatus::Unchanged => println!("  Editable data: present; pages unchanged since DesignApp saved them"),
                ContentStatus::ChangedOutside => println!("  Editable data: present; pages were CHANGED by another program after DesignApp saved them"),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn extract(path: &str) -> ExitCode {
    match std::fs::read(path) {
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
    }
}

/// `designapp fonts`: every font family the app finds (built in and
/// installed), with its styles, and a note where embedding is limited.
fn list_fonts() {
    use document::fonts::Embedding;
    use editor::font_library::{system_font_dirs, FontLibrary};
    let started = std::time::Instant::now();
    let library = FontLibrary::scan(&system_font_dirs());
    let families = library.families();
    for family in &families {
        let mut styles: Vec<String> = library
            .faces_of(family)
            .map(|f| {
                let mut s = f.info.style.clone();
                if f.info.variable {
                    s.push_str(&format!(" (variable {:.0}-{:.0})", f.info.weight.0, f.info.weight.1));
                }
                match f.info.embedding {
                    Embedding::Restricted => s.push_str(" [may NOT be embedded]"),
                    Embedding::PreviewAndPrint => s.push_str(" [embed for viewing/printing only]"),
                    _ => {}
                }
                s
            })
            .collect();
        styles.sort();
        styles.dedup();
        println!("{family}: {}", styles.join(", "));
    }
    println!("{} families, {} faces, found in {:.2} s", families.len(), library.faces.len(), started.elapsed().as_secs_f64());
}
