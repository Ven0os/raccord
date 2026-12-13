#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Raccord: native video editor. UI and engine are separate modules.

mod app;
mod audio;
mod compose;
mod config;
mod export;
mod inspector;
mod i18n;
mod lien;
mod library;
mod mask;
mod media;
mod model;
mod preview;
mod theme;
mod timeline;
mod recorder;
mod subtitles;
mod title;
mod ui_types;
mod update;

fn main() -> eframe::Result {
    // Started by an AI app (Claude Desktop, Claude Code…): MCP server on stdin/stdout, no window.
    if std::env::args().skip(1).any(|a| a == "--mcp") {
        lien::serve_stdio();
        return Ok(());
    }
    app::run()
}
