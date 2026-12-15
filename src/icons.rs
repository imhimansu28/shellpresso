//! App controls use fixed-grid vectors rather than font glyphs. Kept inline so
//! installed bundles never depend on external icon fonts or loose asset paths.
use gpui::{Styled, Svg, px, rgb, svg};

#[derive(Clone, Copy)]
pub enum Icon {
    Sidebar,
    Plus,
    Terminal,
    History,
    Settings,
    Folder,
    Close,
    Copy,
    More,
    Refresh,
    Search,
    Command,
    Minus,
    Play,
    Pause,
    Previous,
    Next,
    Bell,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Check,
    Circle,
    Square,
    Edit,
    Pin,
    Git,
    Split,
    Layers,
}

/// Wraps path data in the shared 24px stroke frame at compile time, so
/// rendering an icon never formats a fresh SVG document.
macro_rules! icon {
    ($paths:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $paths,
            "</svg>"
        )
    };
}

impl Icon {
    fn data(self) -> &'static str {
        match self {
            Self::Sidebar => icon!(
                r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16M5.8 8h.4m-.4 4h.4m-.4 4h.4"/>"#
            ),
            Self::Refresh => icon!(
                r#"<path d="M20 4v6h-6M4 20v-6h6M5 9a7 7 0 0 1 12-4l3 5M4 14l3 5a7 7 0 0 0 12-4"/>"#
            ),
            Self::ChevronRight => icon!(r#"<path d="m9 5 7 7-7 7"/>"#),
            Self::ChevronDown => icon!(r#"<path d="m5 9 7 7 7-7"/>"#),
            Self::ChevronUp => icon!(r#"<path d="m19 15-7-7-7 7"/>"#),
            Self::Edit => icon!(r#"<path d="m15 5 4 4M4 20l4-1L20 7a2.8 2.8 0 0 0-4-4L4 15Z"/>"#),
            Self::Circle => icon!(r#"<circle cx="12" cy="12" r="8"/>"#),
            Self::Square => icon!(r#"<rect x="4" y="4" width="16" height="16" rx="2"/>"#),
            Self::Check => icon!(r#"<path d="m5 12 4 4L19 6"/>"#),
            Self::Search => icon!(r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 5 5"/>"#),
            Self::Command => icon!(
                r#"<path d="M9 7V5a2 2 0 1 0-2 2h10a2 2 0 1 0-2-2v14a2 2 0 1 0 2-2H7a2 2 0 1 0 2 2V7Z"/>"#
            ),
            Self::Minus => icon!(r#"<path d="M5 12h14"/>"#),
            Self::Play => icon!(r#"<path d="m8 4 12 8-12 8Z"/>"#),
            Self::Pause => icon!(r#"<path d="M8 4v16M16 4v16"/>"#),
            Self::Previous => icon!(r#"<path d="M5 5v14m14-14-11 7 11 7Z"/>"#),
            Self::Next => icon!(r#"<path d="M19 5v14M5 5l11 7-11 7Z"/>"#),
            Self::Bell => {
                icon!(r#"<path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9M10 21h4"/>"#)
            }
            Self::Plus => icon!(r#"<path d="M12 5v14M5 12h14"/>"#),
            Self::Terminal => icon!(
                r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3m6 0h4"/>"#
            ),
            Self::History => icon!(r#"<path d="M3 10a9 9 0 1 1 .8 6M3 4v6h6m3-4v6l4 2"/>"#),
            Self::Settings => icon!(
                r#"<path d="M4 7h7m6 0h3M4 17h3m6 0h7"/><circle cx="14" cy="7" r="3"/><circle cx="10" cy="17" r="3"/>"#
            ),
            Self::Folder => icon!(
                r#"<path d="M3 7V5a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V7Z"/>"#
            ),
            Self::Close => icon!(r#"<path d="m6 6 12 12M6 18 18 6"/>"#),
            Self::Copy => icon!(
                r#"<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M5 16H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v1"/>"#
            ),
            Self::More => icon!(
                r#"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"#
            ),
            Self::Pin => icon!(r#"<path d="M12 17v5M9 4h6l1 6 3 3v2H5v-2l3-3 1-6Z"/>"#),
            Self::Git => icon!(
                r#"<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="8" r="2.5"/><circle cx="6" cy="18" r="2.5"/><path d="M6 8.5v7M18 10.5c0 4-12 2-12 5"/>"#
            ),
            Self::Split => {
                icon!(r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>"#)
            }
            Self::Layers => icon!(
                r#"<path d="m12 3 9 4.5-9 4.5-9-4.5L12 3Z"/><path d="m3 12 9 4.5 9-4.5"/><path d="m3 16.5 9 4.5 9-4.5"/>"#
            ),
        }
    }

    pub fn view(self) -> Svg {
        svg()
            .data(self.data().as_bytes())
            .size(px(18.))
            .flex_shrink_0()
    }
}

/// Official green artwork, compiled into the app. A black backing preserves
/// Spotify's green colourway and contrast independently of the terminal theme.
pub fn spotify_brand(full: bool) -> Svg {
    let data: &[u8] = if full {
        include_bytes!("../assets/spotify/logo-green.svg")
    } else {
        include_bytes!("../assets/spotify/icon-green.svg")
    };
    let (width, height) = if full {
        (100., 100. * 225.25 / 823.46)
    } else {
        (20., 20. * 225.25 / 236.05)
    };
    svg()
        .data(data)
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .bg(rgb(0x000000))
        .rounded(px(if full { 3. } else { 10. }))
        // GPUI draws SVGs as alpha masks, so explicitly retain the asset's green.
        .text_color(rgb(0x1ed760))
}
