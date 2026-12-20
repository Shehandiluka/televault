/// Classify by extension. Detection never alters the file; it only drives UI
/// grouping. Unknown types are treated as documents.
pub fn media_type_for(name: &str) -> (&'static str, Option<&'static str>) {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => ("photo", Some("image/jpeg")),
        "heic" => ("photo", Some("image/heic")),
        "heif" => ("photo", Some("image/heif")),
        "png" => ("photo", Some("image/png")),
        "gif" => ("photo", Some("image/gif")),
        "webp" => ("photo", Some("image/webp")),
        "dng" => ("photo", Some("image/x-adobe-dng")),
        "raw" | "cr2" | "nef" | "arw" => ("photo", None),
        "mp4" => ("video", Some("video/mp4")),
        "mov" => ("video", Some("video/quicktime")),
        "m4v" => ("video", Some("video/x-m4v")),
        "mkv" => ("video", Some("video/x-matroska")),
        "avi" => ("video", Some("video/x-msvideo")),
        "3gp" => ("video", Some("video/3gpp")),
        "pdf" => ("document", Some("application/pdf")),
        "docx" => (
            "document",
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        ),
        "xlsx" => (
            "document",
            Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        ),
        "txt" => ("document", Some("text/plain")),
        _ => ("document", None),
    }
}
