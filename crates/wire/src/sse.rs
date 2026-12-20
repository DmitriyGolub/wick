use std::io::BufRead;

/// Reads server-sent events and hands each `data` payload to `on_data`.
/// Stops when `on_data` returns false, on `[DONE]`, or at the end of the stream. Returns true
/// when `[DONE]` arrived.
pub fn read_events<R: BufRead>(
    reader: R,
    mut on_data: impl FnMut(&str) -> bool,
) -> std::io::Result<bool> {
    let mut data = String::new();
    for line in reader.lines() {
        let line = line?;
        if line.is_empty() {
            if data == DONE {
                return Ok(true);
            }
            if !flush(&mut data, &mut on_data) {
                return Ok(false);
            }
            continue;
        }
        if let Some(value) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    let done = data == DONE;
    flush(&mut data, &mut on_data);
    Ok(done)
}

const DONE: &str = "[DONE]";

fn flush(data: &mut String, on_data: &mut impl FnMut(&str) -> bool) -> bool {
    if data.is_empty() {
        return true;
    }
    let keep_going = data != DONE && on_data(data);
    data.clear();
    keep_going
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(input: &str) -> Vec<String> {
        let mut events = Vec::new();
        read_events(input.as_bytes(), |data| {
            events.push(data.to_owned());
            true
        })
        .unwrap();
        events
    }

    #[test]
    fn joins_multiline_data_and_skips_comments() {
        let input = ": ping\n\ndata: {\"a\":\ndata: 1}\n\nevent: x\ndata: two\n\n";
        assert_eq!(collect(input), ["{\"a\":\n1}", "two"]);
    }

    #[test]
    fn stops_at_done_and_reads_unterminated_tail() {
        assert_eq!(
            collect("data: one\n\ndata: [DONE]\n\ndata: late\n\n"),
            ["one"]
        );
        assert_eq!(collect("data: tail"), ["tail"]);
    }
}
