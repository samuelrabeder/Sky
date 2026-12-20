//! Helper process that extracts text from a file read from standard input.
//! Usage: `sky-extract pdf < file.pdf`. See `sky_memory::Extractor`.

fn main() {
    std::process::exit(sky_memory::extract_helper_main(std::env::args().skip(1)));
}
