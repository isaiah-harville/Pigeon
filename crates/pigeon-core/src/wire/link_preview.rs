// SPDX-License-Identifier: MPL-2.0

use super::{
    MAX_LINK_PREVIEW_DESCRIPTION_BYTES, MAX_LINK_PREVIEW_TEXT_BYTES, MAX_LINK_PREVIEW_URL_BYTES,
    check_bytes, proto,
};
use crate::Error;

/// Checks a sender-built preview against the text it rides with. Its URL must
/// be an http or https link that the text shows, so a card never points
/// somewhere the reader cannot see. Its image, if any, is an image attachment
/// of the same message.
pub(crate) fn validate_link_preview(
    preview: &proto::LinkPreview,
    text: &str,
    attachments: &[proto::AttachmentPointer],
) -> Result<(), Error> {
    check_bytes(
        preview.url.len(),
        MAX_LINK_PREVIEW_URL_BYTES,
        "link preview url",
    )?;
    check_bytes(
        preview.title.len(),
        MAX_LINK_PREVIEW_TEXT_BYTES,
        "link preview title",
    )?;
    check_bytes(
        preview.site_name.len(),
        MAX_LINK_PREVIEW_TEXT_BYTES,
        "link preview site name",
    )?;
    check_bytes(
        preview.description.len(),
        MAX_LINK_PREVIEW_DESCRIPTION_BYTES,
        "link preview description",
    )?;
    if let Some(index) = preview.image_attachment_index {
        let image = usize::try_from(index)
            .ok()
            .and_then(|index| attachments.get(index))
            .ok_or(Error::MalformedBundle)?;
        if !image.media_type.starts_with("image/") {
            return Err(Error::MalformedBundle);
        }
    }
    let rest = strip_web_scheme(&preview.url).ok_or(Error::MalformedBundle)?;
    if rest.is_empty()
        || preview
            .url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        || !(text.contains(preview.url.as_str()) || text.contains(rest))
    {
        return Err(Error::MalformedBundle);
    }
    Ok(())
}

fn strip_web_scheme(url: &str) -> Option<&str> {
    ["https://", "http://"].iter().find_map(|scheme| {
        url.get(..scheme.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(scheme))
            .map(|_| &url[scheme.len()..])
    })
}
