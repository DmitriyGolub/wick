//! A `tools/call` result as a reply for the model: text parts joined and cut like other tool
//! output, images saved as blobs, structured content as JSON when there is no text.

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use wick_agent::ToolReply;
use wick_tools::{ToolContext, shorten};
use wick_wire::{BlobRef, ContentBlock};

const LARGEST_IMAGE_BYTES: usize = 10 * 1024 * 1024;

pub fn reply(result: &Value, context: &ToolContext, blobs: &Path) -> ToolReply {
    match result["resultType"].as_str() {
        None | Some("complete") => {}
        Some("input_required") => {
            return ToolReply::text(
                "the server asked for more input (elicitation), which wick does not support",
                true,
            );
        }
        Some(other) => {
            return ToolReply::text(format!("the server sent a result of type {other}"), true);
        }
    }
    let mut parts = Vec::new();
    let mut images = Vec::new();
    let mut has_text = false;
    for item in result["content"].as_array().into_iter().flatten() {
        if let Some(text) = item["text"].as_str().filter(|_| item["type"] == "text") {
            has_text = true;
            parts.push(text.to_owned());
        } else {
            parts.push(describe(item, blobs, &mut images));
        }
    }
    if let Some(structured) = result.get("structuredContent").filter(|_| !has_text) {
        parts.push(serde_json::to_string_pretty(structured).unwrap_or_default());
    }
    let text = parts.join("\n");
    let text = if text.trim().is_empty() && images.is_empty() {
        "(the tool returned nothing)".to_owned()
    } else {
        shorten(&text, context.limits.mcp_output_chars, "mcp", context)
    };
    ToolReply {
        text,
        is_error: result["isError"].as_bool().unwrap_or(false),
        images,
    }
}

/// Content that is not plain text: images are kept for the model, the rest is named.
fn describe(item: &Value, blobs: &Path, images: &mut Vec<ContentBlock>) -> String {
    let media_type = item["mimeType"]
        .as_str()
        .unwrap_or("application/octet-stream");
    match item["type"].as_str().unwrap_or_default() {
        "image" => match save_image(item["data"].as_str().unwrap_or_default(), media_type, blobs) {
            Ok(data) => {
                images.push(ContentBlock::Image {
                    media_type: media_type.to_owned(),
                    data,
                });
                format!("[image {media_type}]")
            }
            Err(reason) => format!("[image {media_type} not shown: {reason}]"),
        },
        "audio" => format!("[audio {media_type} not shown]"),
        "resource_link" => format!(
            "[resource {}: {}]",
            item["name"].as_str().unwrap_or_default(),
            item["uri"].as_str().unwrap_or_default()
        ),
        "resource" => {
            let resource = &item["resource"];
            let uri = resource["uri"].as_str().unwrap_or_default();
            match resource["text"].as_str() {
                Some(text) => format!("[resource {uri}]\n{text}"),
                None => format!("[binary resource {uri} not shown]"),
            }
        }
        other => format!("[content of type {other} not shown]"),
    }
}

fn save_image(encoded: &str, media_type: &str, blobs: &Path) -> Result<BlobRef, String> {
    let compact: String = encoded.split_whitespace().collect();
    let bytes = STANDARD
        .decode(compact)
        .map_err(|_| "not valid base64".to_owned())?;
    if bytes.len() > LARGEST_IMAGE_BYTES {
        return Err(format!("{} bytes is too large", bytes.len()));
    }
    let extension = match media_type {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "bin",
    };
    let name = format!("{:016x}.{extension}", hash(&bytes));
    std::fs::create_dir_all(blobs)
        .and_then(|()| std::fs::write(blobs.join(&name), &bytes))
        .map_err(|error| format!("cannot save it: {error}"))?;
    Ok(BlobRef(name))
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |state, byte| {
        (state ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
