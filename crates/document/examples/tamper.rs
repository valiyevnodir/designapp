//! Developer tool: simulates another program that keeps DesignApp's embedded data
//! but changes what a page shows (it draws a red square instead).
//! Usage: cargo run -p document --example tamper -- in.pdf out.pdf

use lopdf::{dictionary, Document, Object, Stream};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: tamper <in.pdf> <out.pdf>");
        return;
    };
    let mut pdf = Document::load(input).expect("cannot read the input file");
    let page_id = *pdf.get_pages().values().next().expect("the file has no pages");
    let content_id = pdf
        .get_dictionary(page_id)
        .expect("page not found")
        .get(b"Contents")
        .expect("page has no content")
        .as_reference()
        .expect("content is not a reference");
    pdf.objects.insert(
        content_id,
        Object::Stream(Stream::new(
            dictionary! {},
            b"1 0 0 rg\n50 50 100 100 re\nf\n".to_vec(),
        )),
    );
    pdf.save(output).expect("cannot write the output file");
    println!("Wrote {output}");
}
