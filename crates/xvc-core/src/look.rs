use floem::context::PaintCx;
use floem::kurbo::{ParamCurve, PathSeg, Shape, Stroke};
use floem::prelude::*;
use floem::style::{BoxShadow, Style};
use floem::taffy::Overflow;
use floem::text::FontWeight;
use floem::views::Canvas;

use crate::fonts::INTERFACE;
use crate::palette::{Palette, palette};

/// Around the panes and between them.
pub const GAP: f64 = 8.0;
/// The row of tabs, or the header of a pane without any.
pub const STRIP: f64 = 40.0;
/// How far something is pulled before it comes along. A press is seldom quite still.
pub const PULL: f64 = 6.0;
/// The corners of a pane.
const ROUND: f64 = 12.0;

/// The cross that closes a tab or the window.
pub const CLOSE_ICON: &str = include_str!("../assets/icons/x.svg");
pub const CHECK_ICON: &str = include_str!("../assets/icons/check.svg");
pub const CHEVRON_DOWN_ICON: &str = include_str!("../assets/icons/chevron-down.svg");
pub const CHEVRON_RIGHT_ICON: &str = include_str!("../assets/icons/chevron-right.svg");
pub const CHEVRON_UP_ICON: &str = include_str!("../assets/icons/chevron-up.svg");
pub const COPY_ICON: &str = include_str!("../assets/icons/copy.svg");
pub const FILE_PLUS_ICON: &str = include_str!("../assets/icons/file-plus.svg");
pub const FOLDER_ICON: &str = include_str!("../assets/icons/folder.svg");
pub const FOLDER_OPEN_ICON: &str = include_str!("../assets/icons/folder-open.svg");
pub const FOLDER_PLUS_ICON: &str = include_str!("../assets/icons/folder-plus.svg");
pub const HISTORY_ICON: &str = include_str!("../assets/icons/history.svg");
pub const MINUS_ICON: &str = include_str!("../assets/icons/minus.svg");
pub const PANEL_BOTTOM_ICON: &str = include_str!("../assets/icons/panel-bottom.svg");
pub const PANEL_LEFT_ICON: &str = include_str!("../assets/icons/panel-left.svg");
pub const PLUS_ICON: &str = include_str!("../assets/icons/plus.svg");
pub const REFRESH_CW_ICON: &str = include_str!("../assets/icons/refresh-cw.svg");
pub const SQUARE_ICON: &str = include_str!("../assets/icons/square.svg");
pub const TRIANGLE_ALERT_ICON: &str = include_str!("../assets/icons/triangle-alert.svg");

/// With room for its [`outline`].
pub fn pane(fill: Color) -> Style {
    Style::new().background(fill).padding(1.0).border_radius(ROUND).min_width(0.0).min_height(0.0)
}

/// The line around a pane. A border looks the same, but takes the graphics card through all that is inside of it as
/// well, each time the window is drawn. So this is its sides and its corners, one by one.
pub fn outline(color: impl Fn() -> Color + 'static) -> impl IntoView {
    let paint = move |cx: &mut PaintCx, _| {
        let (color, line) = (color(), Stroke::new(1.0));
        let around = cx.layout_rect_local.inset(-0.5).to_rounded_rect(ROUND - 0.5);
        for part in around.path_segments(0.01) {
            match part {
                // A corner has round ends, which are half as long as the line is wide.
                PathSeg::Line(side) if side.length() > 1.0 => {
                    let end = 0.5 / side.length();
                    cx.stroke(&side.subsegment(end..1.0 - end), color, &line);
                }
                PathSeg::Line(_) => {}
                corner => cx.stroke(&corner, color, &line),
            }
        }
    };
    Canvas::new(paint).style(|s| s.absolute().inset(0.0).pointer_events_none())
}

/// Floats above the panes, over its shadow.
pub fn raised() -> Style {
    let c = palette();
    let shadow = BoxShadow::new().color(c.shadow).blur_radius(20.0).spread(-6.0).top_offset(6.0).bottom_offset(-6.0);
    let s = Style::new().background(c.raised).border(1.0).border_color(c.border).border_radius(10.0);
    s.apply_box_shadows(vec![shadow])
}

/// Shows where the keyboard is once it is used to get around.
pub fn focus_ring() -> Style {
    let color = palette().focus;
    Style::new().focus_visible(move |s| s.outline(2.0).outline_color(color))
}

pub fn semibold() -> Style {
    Style::new().font_weight(FontWeight::SEMI_BOLD)
}

/// Text that gives way when there is no room for it.
pub fn shortened() -> Style {
    Style::new().min_width(0.0).text_ellipsis()
}

/// An icon in a square of this size.
pub fn icon(
    svg: impl Fn() -> &'static str + 'static,
    size: f64,
    color: impl Fn(&Palette) -> Color + 'static,
) -> impl IntoView {
    Svg::new(svg).style(move |s| {
        // The picture itself is 24 wide, and a list would scroll to all of it.
        let s = s.size(size, size).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden);
        s.color(color(palette()))
    })
}

pub fn tip<T: Into<String>>(view: impl IntoView + 'static, text: impl Fn() -> T + 'static) -> floem::views::Tooltip {
    Tooltip::new(view, move || {
        Label::new(text().into()).style(|s| {
            let c = palette();
            s.background(c.tooltip)
                .color(c.on_tooltip)
                .font_family(INTERFACE.to_owned())
                .font_size(12.0)
                .font_weight(FontWeight::MEDIUM)
                .padding_horiz(8.0)
                .padding_vert(5.0)
                .border_radius(7.0)
        })
    })
}

/// Children that come and go end with what they depend on here, and not after it.
pub fn scoped(stack: Stack) -> Stack {
    stack.view_id().set_scope(Scope::current());
    stack
}
