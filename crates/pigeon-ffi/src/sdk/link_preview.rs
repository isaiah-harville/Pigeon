// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::event;

/// A preview of a link in a message, as the sender's app built it. The SDK
/// never fetches the link; show this as it is.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub site_name: String,
    pub description: String,
}

impl From<event::LinkPreview> for LinkPreview {
    fn from(preview: event::LinkPreview) -> Self {
        Self {
            url: preview.url,
            title: preview.title,
            site_name: preview.site_name,
            description: preview.description,
        }
    }
}
