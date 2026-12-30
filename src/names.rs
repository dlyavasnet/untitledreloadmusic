//! A track's artists, each of them a link of its own.

use crate::{
    theme::fg,
    views::{line, width_of},
};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

/// The names in a credit like «A, B feat. C».
pub fn split(credit: &str) -> Vec<&str> {
    let mut names = vec![credit];
    for mark in [", ", " feat. ", " ft. ", " & "] {
        names = names.iter().flat_map(|n| n.split(mark)).collect();
    }
    names.into_iter().map(str::trim).filter(|n| !n.is_empty()).collect()
}

/// Draws `credit` from `left_center`; returns the name that was clicked and the
/// width taken. `id` tells apart the rows of one list.
pub fn links(
    ui: &mut Ui,
    left_center: Pos2,
    credit: &str,
    font: FontId,
    color: Color32,
    width: f32,
    id: impl std::hash::Hash + Copy + std::fmt::Debug,
) -> (Option<String>, f32) {
    let mut clicked = None;
    let mut x = left_center.x;
    let end = left_center.x + width;
    for (i, name) in split(credit).into_iter().enumerate() {
        if i > 0 {
            x = line(ui.painter(), pos2(x, left_center.y), ", ", font.clone(), color, end - x) + x;
        }
        if end - x < 12.0 {
            break;
        }
        let wide = width_of(ui.painter(), name, font.clone(), 0.0).min(end - x);
        let rect = Rect::from_min_size(pos2(x, left_center.y - 8.0), vec2(wide, 16.0));
        let res = ui.interact(rect, ui.scope_id().with((id, "name", i)), Sense::click());
        let hovered = res.hovered();
        line(ui.painter(), pos2(x, left_center.y), name, font.clone(), if hovered { fg() } else { color }, end - x);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().hline(rect.x_range(), left_center.y + 7.0, Stroke::new(1.0, fg()));
        }
        if res.clicked() {
            clicked = Some(name.to_string());
        }
        x += wide;
    }
    (clicked, x - left_center.x)
}

#[cfg(test)]
mod tests {
    #[test]
    fn credits_are_split() {
        assert_eq!(super::split("babypills, урал гайсин feat. x & y"), ["babypills", "урал гайсин", "x", "y"]);
        assert_eq!(super::split("AC/DC"), ["AC/DC"]);
    }
}
