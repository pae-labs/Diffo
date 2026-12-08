use std::io::{self, BufRead, Write};

#[allow(dead_code)]
#[path = "upstream/experiments/rust/src/strings.rs"]
mod upstream;

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut frame = String::new();
    loop {
        frame.clear();
        if input.read_line(&mut frame)? == 0 {
            return Ok(());
        }
        let frame = frame.strip_suffix('\n').expect("unterminated input frame");
        if let Some(text) = frame.strip_prefix('e') {
            writeln!(output, "+{text}")?;
        } else if let Some(text) = frame.strip_prefix('r') {
            match upstream::validate_and_process(text) {
                Some(text) => writeln!(output, "+{text}")?,
                None => writeln!(output, "-")?,
            }
        } else {
            panic!("unknown input frame");
        }
        output.flush()?;
    }
}
