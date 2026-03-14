use std::borrow::Cow;

pub(crate) fn normalize_markdown_local_links(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    let mut normalized = String::new();
    let mut last_copied = 0;
    let mut index = 0;
    let mut line_start = true;
    let mut fenced_code_block: Option<(u8, usize)> = None;

    while index < bytes.len() {
        if let Some((marker, fence_len)) = fenced_code_block {
            if line_start && fence_closes(bytes, index, marker, fence_len) {
                index = line_end_index(bytes, index);
                fenced_code_block = None;
                line_start = true;
                continue;
            }
            line_start = bytes[index] == b'\n';
            index += 1;
            continue;
        }

        if line_start && let Some((marker, fence_len)) = fence_opens(bytes, index) {
            fenced_code_block = Some((marker, fence_len));
            index = line_end_index(bytes, index);
            line_start = true;
            continue;
        }

        if bytes[index] == b'`' {
            index = skip_inline_code_span(bytes, index);
            line_start = index > 0 && bytes[index - 1] == b'\n';
            continue;
        }

        if bytes[index] == b'['
            && let Some((end, replacement)) = normalize_candidate_local_link(input, index)
        {
            normalized.push_str(&input[last_copied..index]);
            normalized.push_str(&replacement);
            last_copied = end;
            index = end;
            line_start = false;
            continue;
        }

        line_start = bytes[index] == b'\n';
        index += 1;
    }

    if last_copied == 0 {
        Cow::Borrowed(input)
    } else {
        normalized.push_str(&input[last_copied..]);
        Cow::Owned(normalized)
    }
}

pub(crate) fn is_local_path_like_link(dest_url: &str) -> bool {
    dest_url.starts_with("file://")
        || dest_url.starts_with('/')
        || dest_url.starts_with("~/")
        || dest_url.starts_with("./")
        || dest_url.starts_with("../")
        || dest_url.starts_with("\\\\")
        || matches!(
            dest_url.as_bytes(),
            [drive, b':', separator, ..]
                if drive.is_ascii_alphabetic() && matches!(separator, b'/' | b'\\')
        )
}

pub(crate) fn decode_local_link_space_escapes(path_text: &str) -> Cow<'_, str> {
    let bytes = path_text.as_bytes();
    let mut decoded = String::new();
    let mut last_copied = 0;
    let mut index = 0;

    while index + 2 < bytes.len() {
        if bytes[index] == b'%' && bytes[index + 1] == b'2' && bytes[index + 2] == b'0' {
            decoded.push_str(&path_text[last_copied..index]);
            decoded.push(' ');
            last_copied = index + 3;
            index += 3;
            continue;
        }
        index += 1;
    }

    if last_copied == 0 {
        Cow::Borrowed(path_text)
    } else {
        decoded.push_str(&path_text[last_copied..]);
        Cow::Owned(decoded)
    }
}

fn normalize_candidate_local_link(input: &str, start: usize) -> Option<(usize, String)> {
    let bytes = input.as_bytes();
    let label_end = scan_link_label_end(bytes, start)?;
    if bytes.get(label_end + 1) != Some(&b'(') {
        return None;
    }

    let content_start = label_end + 2;
    let content_end = scan_link_destination_end(bytes, content_start)?;
    let content = &input[content_start..content_end];
    let normalized_content = normalize_link_content(content)?;

    let mut replacement = String::with_capacity(content_end + 1 - start + 2);
    replacement.push_str(&input[start..content_start]);
    replacement.push_str(&normalized_content);
    replacement.push(')');
    Some((content_end + 1, replacement))
}

fn normalize_link_content(content: &str) -> Option<String> {
    let core_start = content.find(|c: char| !c.is_whitespace())?;
    let core_end = content
        .char_indices()
        .rev()
        .find_map(|(index, ch)| (!ch.is_whitespace()).then_some(index + ch.len_utf8()))?;
    let leading = &content[..core_start];
    let core = &content[core_start..core_end];
    let trailing = &content[core_end..];

    if core.starts_with('<') {
        return None;
    }

    let (destination, suffix) = split_link_destination_and_suffix(core);
    if !destination.contains(' ') || !is_local_path_like_link(destination) {
        return None;
    }

    let mut normalized = String::with_capacity(content.len() + 2);
    normalized.push_str(leading);
    normalized.push('<');
    normalized.push_str(destination);
    normalized.push('>');
    normalized.push_str(suffix);
    normalized.push_str(trailing);
    Some(normalized)
}

fn split_link_destination_and_suffix(core: &str) -> (&str, &str) {
    let mut split = None;
    for (index, ch) in core.char_indices() {
        if !ch.is_whitespace() {
            continue;
        }

        let suffix = &core[index..];
        let trimmed_suffix = suffix.trim_start_matches(char::is_whitespace);
        if is_quoted_markdown_title(trimmed_suffix) {
            split = Some((core[..index].trim_end_matches(char::is_whitespace), suffix));
        }
    }

    split.unwrap_or((core, ""))
}

fn is_quoted_markdown_title(input: &str) -> bool {
    input.len() >= 2
        && ((input.starts_with('"') && input.ends_with('"'))
            || (input.starts_with('\'') && input.ends_with('\'')))
}

fn scan_link_label_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            b'`' => index = skip_inline_code_span(bytes, index),
            b'[' => {
                depth += 1;
                index += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

fn scan_link_destination_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut index = start;
    let mut angle_bracket_depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            b'<' => {
                angle_bracket_depth += 1;
                index += 1;
            }
            b'>' => {
                angle_bracket_depth = angle_bracket_depth.saturating_sub(1);
                index += 1;
            }
            b'(' if angle_bracket_depth == 0 => {
                depth += 1;
                index += 1;
            }
            b')' if angle_bracket_depth == 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

fn skip_inline_code_span(bytes: &[u8], start: usize) -> usize {
    let tick_len = run_length(bytes, start, b'`');
    let mut index = start + tick_len;
    while index < bytes.len() {
        if bytes[index] == b'`' && run_length(bytes, index, b'`') == tick_len {
            return index + tick_len;
        }
        index += 1;
    }
    bytes.len()
}

fn fence_opens(bytes: &[u8], start: usize) -> Option<(u8, usize)> {
    let mut index = start;
    let mut leading_spaces = 0;
    while index < bytes.len() && bytes[index] == b' ' && leading_spaces < 3 {
        index += 1;
        leading_spaces += 1;
    }

    let marker = *bytes.get(index)?;
    if marker != b'`' && marker != b'~' {
        return None;
    }

    let fence_len = run_length(bytes, index, marker);
    (fence_len >= 3).then_some((marker, fence_len))
}

fn fence_closes(bytes: &[u8], start: usize, marker: u8, fence_len: usize) -> bool {
    let mut index = start;
    let mut leading_spaces = 0;
    while index < bytes.len() && bytes[index] == b' ' && leading_spaces < 3 {
        index += 1;
        leading_spaces += 1;
    }

    bytes.get(index).copied() == Some(marker) && run_length(bytes, index, marker) >= fence_len
}

fn line_end_index(bytes: &[u8], start: usize) -> usize {
    let mut index = start;
    while index < bytes.len() {
        index += 1;
        if bytes[index - 1] == b'\n' {
            return index;
        }
    }
    bytes.len()
}

fn run_length(bytes: &[u8], start: usize, byte: u8) -> usize {
    bytes[start..]
        .iter()
        .take_while(|candidate| **candidate == byte)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn normalizes_raw_space_absolute_local_links() {
        let input = "[example.ts](/Volumes/Windows 11/My App/src/example.ts)";
        let expected = "[example.ts](</Volumes/Windows 11/My App/src/example.ts>)";
        assert_eq!(
            normalize_markdown_local_links(input),
            Cow::Borrowed(expected)
        );
    }

    #[test]
    fn normalizes_raw_space_local_links_with_titles() {
        let input = "[example.ts](/Volumes/Windows 11/My App/src/example.ts \"Title\")";
        let expected = "[example.ts](</Volumes/Windows 11/My App/src/example.ts> \"Title\")";
        assert_eq!(
            normalize_markdown_local_links(input),
            Cow::Borrowed(expected)
        );
    }

    #[test]
    fn leaves_inline_code_unchanged() {
        let input = "`[example.ts](/Volumes/Windows 11/My App/src/example.ts)`";
        assert_eq!(normalize_markdown_local_links(input), Cow::Borrowed(input));
    }

    #[test]
    fn leaves_fenced_code_unchanged() {
        let input = "```md\n[example.ts](/Volumes/Windows 11/My App/src/example.ts)\n```\n";
        assert_eq!(normalize_markdown_local_links(input), Cow::Borrowed(input));
    }

    #[test]
    fn leaves_non_local_links_unchanged() {
        let input = "[docs](https://example.com/has spaces)";
        assert_eq!(normalize_markdown_local_links(input), Cow::Borrowed(input));
    }

    #[test]
    fn decodes_percent_encoded_spaces() {
        assert_eq!(
            decode_local_link_space_escapes("/Volumes/Windows%2011/My%20App/src/example.ts"),
            Cow::Borrowed("/Volumes/Windows 11/My App/src/example.ts"),
        );
    }
}
