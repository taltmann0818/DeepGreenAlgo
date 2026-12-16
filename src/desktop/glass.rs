//! Apple Liquid Glass design system, custom spring physics, and vector controls for Iced.

use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse;
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text as adv_text;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::border::Radius;
use iced::gradient;
use iced::time::Instant;
use iced::widget::canvas::{self, Cache, Frame, Path, Stroke};
use iced::widget::{
    button, container, pick_list, scrollable, svg, text, text_editor, text_input, toggler,
};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Event, Font, Gradient, Length,
    Pixels, Point, Radians, Rectangle, Shadow, Size, Theme, Transformation, Vector,
    alignment, font, window,
};
use std::collections::VecDeque;

pub const FONT_REGULAR: Font = Font::DEFAULT;
pub const FONT_SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};
pub const FONT_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};
pub const FONT_MONO: Font = Font::MONOSPACE;
pub const FONT_MONO_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..Font::MONOSPACE
};

pub const LOGO_SVG_BYTES: &[u8] = include_bytes!("../../ui/logo.svg");
pub const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../../ui/icon_64.rgba");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceMode {
    Auto,
    Light,
    Dark,
}

impl AppearanceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPalette {
    pub is_dark: bool,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    pub high_contrast: bool,

    pub bg_base: Color,
    pub mesh_1: Color,
    pub mesh_2: Color,
    pub mesh_3: Color,

    pub ink: Color,
    pub ink_2: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_ink: Color,
    pub accent_tint: Color,
    pub mint: Color,
    pub pos: Color,
    pub pos_bg: Color,
    pub neg: Color,
    pub neg_bg: Color,
    pub warn: Color,
    pub warn_bg: Color,
    pub blue: Color,

    pub glass_chrome: Color,
    pub glass_surface: Color,
    pub glass_sheet: Color,
    pub glass_pill: Color,
    pub glass_control: Color,
    pub glass_control_hover: Color,
    pub glass_control_press: Color,

    pub well: Color,
    pub well_hover: Color,
    pub input_bg: Color,
    pub hairline: Color,
    pub hairline_strong: Color,
    pub rim_top: Color,
    pub rim_bottom: Color,
    pub scrim: Color,
    pub focus_ring: Color,
    pub scrollbar_thumb: Color,
    pub scrollbar_thumb_hover: Color,
    pub shadow_sm: Shadow,
    pub shadow_glass: Shadow,
    pub shadow_float: Shadow,
}

impl GlassPalette {
    pub fn resolve(
        mode: AppearanceMode,
        system_dark: bool,
        reduced_motion: bool,
        reduced_transparency: bool,
        high_contrast: bool,
    ) -> Self {
        let is_dark = match mode {
            AppearanceMode::Auto => system_dark,
            AppearanceMode::Light => false,
            AppearanceMode::Dark => true,
        };
        let mut p = if is_dark { Self::dark() } else { Self::light() };
        p.reduced_motion = reduced_motion;
        p.reduced_transparency = reduced_transparency;
        p.high_contrast = high_contrast;

        if reduced_transparency {
            if is_dark {
                let solid = Color::from_rgb8(0x10, 0x20, 0x1b);
                p.glass_chrome = solid;
                p.glass_surface = solid;
                p.glass_sheet = solid;
                p.glass_pill = Color::from_rgb8(0x1c, 0x35, 0x2d);
                p.glass_control = Color::from_rgb8(0x18, 0x2e, 0x27);
                p.glass_control_hover = Color::from_rgb8(0x20, 0x3c, 0x33);
                p.input_bg = Color::from_rgb8(0x0b, 0x18, 0x14);
            } else {
                p.glass_chrome = Color::WHITE;
                p.glass_surface = Color::WHITE;
                p.glass_sheet = Color::WHITE;
                p.glass_pill = Color::WHITE;
                p.glass_control = Color::from_rgb8(0xf6, 0xfa, 0xf7);
                p.glass_control_hover = Color::WHITE;
                p.input_bg = Color::WHITE;
            }
        }
        if high_contrast {
            if is_dark {
                p.hairline = Color::from_rgba8(190, 235, 214, 0.36);
                p.hairline_strong = Color::from_rgba8(190, 235, 214, 0.56);
                p.muted = Color::from_rgb8(0xc0, 0xd9, 0xce);
            } else {
                p.hairline = Color::from_rgba8(12, 56, 42, 0.34);
                p.hairline_strong = Color::from_rgba8(12, 56, 42, 0.52);
                p.muted = Color::from_rgb8(0x1f, 0x3c, 0x33);
            }
        }
        p
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            reduced_motion: false,
            reduced_transparency: false,
            high_contrast: false,

            bg_base: Color::from_rgb8(0xe9, 0xf1, 0xec),
            mesh_1: Color::from_rgba8(145, 224, 184, 0.56),
            mesh_2: Color::from_rgba8(154, 214, 226, 0.48),
            mesh_3: Color::from_rgba8(186, 226, 198, 0.45),

            ink: Color::from_rgb8(0x0a, 0x21, 0x1a),
            ink_2: Color::from_rgb8(0x1e, 0x3d, 0x33),
            muted: Color::from_rgb8(0x39, 0x56, 0x4c),
            accent: Color::from_rgb8(0x06, 0x6e, 0x54),
            accent_hover: Color::from_rgb8(0x04, 0x54, 0x40),
            accent_ink: Color::WHITE,
            accent_tint: Color::from_rgba8(6, 110, 84, 0.12),
            mint: Color::from_rgb8(0xb2, 0xf0, 0xca),
            pos: Color::from_rgb8(0x06, 0x6d, 0x50),
            pos_bg: Color::from_rgba8(16, 168, 116, 0.13),
            neg: Color::from_rgb8(0xb8, 0x32, 0x1b),
            neg_bg: Color::from_rgba8(205, 58, 36, 0.12),
            warn: Color::from_rgb8(0x9a, 0x52, 0x06),
            warn_bg: Color::from_rgba8(226, 148, 22, 0.15),
            blue: Color::from_rgb8(0x14, 0x59, 0xa8),

            glass_chrome: Color::from_rgba8(248, 252, 249, 0.80),
            glass_surface: Color::from_rgba8(255, 255, 255, 0.72),
            glass_sheet: Color::from_rgba8(250, 253, 251, 0.92),
            glass_pill: Color::from_rgba8(255, 255, 255, 0.95),
            glass_control: Color::from_rgba8(255, 255, 255, 0.78),
            glass_control_hover: Color::from_rgba8(255, 255, 255, 0.96),
            glass_control_press: Color::from_rgba8(232, 242, 237, 0.96),

            well: Color::from_rgba8(12, 52, 39, 0.045),
            well_hover: Color::from_rgba8(12, 52, 39, 0.075),
            input_bg: Color::from_rgba8(255, 255, 255, 0.72),
            hairline: Color::from_rgba8(12, 56, 42, 0.10),
            hairline_strong: Color::from_rgba8(12, 56, 42, 0.18),
            rim_top: Color::from_rgba8(255, 255, 255, 0.92),
            rim_bottom: Color::from_rgba8(10, 48, 36, 0.08),
            scrim: Color::from_rgba8(9, 26, 21, 0.26),
            focus_ring: Color::from_rgba8(6, 110, 84, 0.34),
            scrollbar_thumb: Color::from_rgba8(12, 56, 42, 0.22),
            scrollbar_thumb_hover: Color::from_rgba8(12, 56, 42, 0.38),

            shadow_sm: Shadow {
                color: Color::from_rgba8(8, 36, 26, 0.07),
                offset: Vector::new(0.0, 2.0),
                blur_radius: 8.0,
            },
            shadow_glass: Shadow {
                color: Color::from_rgba8(10, 44, 33, 0.12),
                offset: Vector::new(0.0, 10.0),
                blur_radius: 26.0,
            },
            shadow_float: Shadow {
                color: Color::from_rgba8(8, 38, 28, 0.22),
                offset: Vector::new(0.0, 18.0),
                blur_radius: 42.0,
            },
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            reduced_motion: false,
            reduced_transparency: false,
            high_contrast: false,

            bg_base: Color::from_rgb8(0x07, 0x13, 0x0f),
            mesh_1: Color::from_rgba8(20, 118, 88, 0.42),
            mesh_2: Color::from_rgba8(24, 88, 108, 0.36),
            mesh_3: Color::from_rgba8(16, 94, 68, 0.32),

            ink: Color::from_rgb8(0xed, 0xf6, 0xf1),
            ink_2: Color::from_rgb8(0xcd, 0xe2, 0xd7),
            muted: Color::from_rgb8(0x9e, 0xb9, 0xad),
            accent: Color::from_rgb8(0x31, 0xc8, 0x8e),
            accent_hover: Color::from_rgb8(0x49, 0xda, 0x9f),
            accent_ink: Color::from_rgb8(0x04, 0x22, 0x18),
            accent_tint: Color::from_rgba8(49, 200, 142, 0.16),
            mint: Color::from_rgb8(0x8e, 0xf2, 0xc4),
            pos: Color::from_rgb8(0x3c, 0xd3, 0x99),
            pos_bg: Color::from_rgba8(49, 200, 142, 0.16),
            neg: Color::from_rgb8(0xff, 0x7e, 0x68),
            neg_bg: Color::from_rgba8(255, 112, 92, 0.16),
            warn: Color::from_rgb8(0xf4, 0xb9, 0x56),
            warn_bg: Color::from_rgba8(244, 185, 86, 0.16),
            blue: Color::from_rgb8(0x74, 0xb5, 0xff),

            glass_chrome: Color::from_rgba8(12, 26, 22, 0.78),
            glass_surface: Color::from_rgba8(18, 35, 30, 0.66),
            glass_sheet: Color::from_rgba8(15, 30, 26, 0.90),
            glass_pill: Color::from_rgba8(255, 255, 255, 0.16),
            glass_control: Color::from_rgba8(255, 255, 255, 0.09),
            glass_control_hover: Color::from_rgba8(255, 255, 255, 0.17),
            glass_control_press: Color::from_rgba8(255, 255, 255, 0.05),

            well: Color::from_rgba8(255, 255, 255, 0.055),
            well_hover: Color::from_rgba8(255, 255, 255, 0.095),
            input_bg: Color::from_rgba8(8, 19, 16, 0.64),
            hairline: Color::from_rgba8(190, 235, 214, 0.12),
            hairline_strong: Color::from_rgba8(190, 235, 214, 0.22),
            rim_top: Color::from_rgba8(255, 255, 255, 0.24),
            rim_bottom: Color::from_rgba8(0, 0, 0, 0.30),
            scrim: Color::from_rgba8(2, 8, 6, 0.58),
            focus_ring: Color::from_rgba8(49, 200, 142, 0.36),
            scrollbar_thumb: Color::from_rgba8(190, 235, 214, 0.22),
            scrollbar_thumb_hover: Color::from_rgba8(190, 235, 214, 0.38),

            shadow_sm: Shadow {
                color: Color::from_rgba8(0, 0, 0, 0.28),
                offset: Vector::new(0.0, 3.0),
                blur_radius: 10.0,
            },
            shadow_glass: Shadow {
                color: Color::from_rgba8(0, 0, 0, 0.48),
                offset: Vector::new(0.0, 14.0),
                blur_radius: 32.0,
            },
            shadow_float: Shadow {
                color: Color::from_rgba8(0, 0, 0, 0.68),
                offset: Vector::new(0.0, 20.0),
                blur_radius: 48.0,
            },
        }
    }

    pub fn iced_theme(&self) -> Theme {
        Theme::custom(
            if self.is_dark {
                "DeepGreen Liquid Glass Dark"
            } else {
                "DeepGreen Liquid Glass Light"
            },
            iced::theme::Palette {
                background: self.bg_base,
                text: self.ink,
                primary: self.accent,
                success: self.pos,
                warning: self.warn,
                danger: self.neg,
            },
        )
    }
}

/* ---------- Apple Spring & Gesture Physics (/apple-design) ---------- */

#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub response: f32,
    pub damping_ratio: f32,
    pub active: bool,
}

impl Spring {
    pub fn new(value: f32, response: f32, damping_ratio: f32) -> Self {
        Self {
            value,
            target: value,
            velocity: 0.0,
            response,
            damping_ratio,
            active: false,
        }
    }

    pub fn set_target(&mut self, target: f32, initial_velocity: Option<f32>, reduced_motion: bool) {
        self.target = target;
        if let Some(v) = initial_velocity {
            self.velocity = v;
        }
        if reduced_motion {
            self.snap(target);
        } else if (self.target - self.value).abs() > 0.0005 || self.velocity.abs() > 0.001 {
            self.active = true;
        } else {
            self.snap(target);
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
        self.active = false;
    }

    pub fn step(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        if !self.active {
            return false;
        }
        if reduced_motion {
            self.snap(self.target);
            return false;
        }
        let clamped_dt = dt_secs.clamp(0.0005, 0.032);
        let sub = 2;
        let h = clamped_dt / sub as f32;
        let omega = (2.0 * std::f32::consts::PI) / self.response.max(0.06);
        let k = omega * omega;
        let c = 2.0 * self.damping_ratio * omega;
        for _ in 0..sub {
            let accel = k * (self.target - self.value) - c * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
        let eps = if self.target.abs() <= 2.0 && self.value.abs() <= 2.0 {
            0.0015
        } else {
            0.08
        };
        let vel_eps = if self.target.abs() <= 2.0 && self.value.abs() <= 2.0 {
            0.008
        } else {
            0.35
        };
        if (self.target - self.value).abs() < eps && self.velocity.abs() < vel_eps {
            self.snap(self.target);
            return false;
        }
        true
    }
}

/// Apple exponential decay projection from Designing Fluid Interfaces (WWDC 2018).
pub fn project(velocity_px_per_sec: f32, deceleration_rate: f32) -> f32 {
    ((velocity_px_per_sec / 1000.0) * deceleration_rate) / (1.0 - deceleration_rate)
}

/// Progressive boundary resistance.
pub fn rubberband(overshoot: f32, dimension: f32, constant: f32) -> f32 {
    if dimension <= 0.0 {
        return 0.0;
    }
    (overshoot * dimension * constant) / (dimension + constant * overshoot.abs())
}

#[derive(Debug, Default)]
pub struct VelocityTracker {
    samples: VecDeque<(Point, Instant)>,
}

impl VelocityTracker {
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    pub fn push(&mut self, p: Point, now: Instant) {
        self.samples.push_back((p, now));
        while self.samples.len() > 8 {
            self.samples.pop_front();
        }
    }

    pub fn velocity(&self, now: Instant) -> Vector {
        let recent: Vec<&(Point, Instant)> = self
            .samples
            .iter()
            .filter(|(_, t)| now.saturating_duration_since(*t).as_secs_f32() <= 0.11)
            .collect();
        if recent.len() < 2 {
            return Vector::ZERO;
        }
        let first = recent.first().unwrap();
        let last = recent.last().unwrap();
        let dt = last.1.saturating_duration_since(first.1).as_secs_f32();
        if dt <= 0.002 {
            return Vector::ZERO;
        }
        Vector::new((last.0.x - first.0.x) / dt, (last.0.y - first.0.y) / dt)
    }
}

/* ---------- Ambient Static Depth Canvas ---------- */

#[derive(Debug)]
pub struct AmbientCanvas {
    pub palette: GlassPalette,
    pub cache: Cache,
}

impl AmbientCanvas {
    pub fn new(palette: GlassPalette) -> Self {
        Self {
            palette,
            cache: Cache::default(),
        }
    }
}

impl<Message> canvas::Program<Message> for AmbientCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let geom = self.cache.draw(renderer, bounds.size(), |frame: &mut Frame| {
            let w = bounds.width.max(1.0);
            let h = bounds.height.max(1.0);
            let p = &self.palette;

            frame.fill_rectangle(Point::ORIGIN, bounds.size(), p.bg_base);

            if !p.reduced_transparency {
                // Soft layered ambient washes (mimics multi-point radial mesh behind Liquid Glass)
                let draw_blob = |frame: &mut Frame, cx: f32, cy: f32, r: f32, c: Color| {
                    for step in [1.0_f32, 0.72, 0.45, 0.24] {
                        let alpha = c.a * (1.15 - step) * 0.34;
                        let circle = Path::circle(Point::new(cx, cy), r * step);
                        frame.fill(&circle, Color { a: alpha, ..c });
                    }
                };
                draw_blob(frame, w * 0.10, h * 0.08, w.max(h) * 0.46, p.mesh_1);
                draw_blob(frame, w * 0.90, h * 0.12, w.max(h) * 0.40, p.mesh_2);
                draw_blob(frame, w * 0.50, h * 0.94, w.max(h) * 0.48, p.mesh_3);

                // Subtle organic topographic depth curves
                let curve_alpha = if p.is_dark { 0.09 } else { 0.045 };
                let curve_color = Color {
                    a: curve_alpha,
                    ..p.accent
                };
                for idx in 0..5 {
                    let frac = idx as f32 / 4.0;
                    let y0 = h * (0.18 + frac * 0.17);
                    let path = Path::new(|b| {
                        b.move_to(Point::new(-20.0, y0));
                        b.bezier_curve_to(
                            Point::new(w * 0.28, y0 - 70.0 + frac * 40.0),
                            Point::new(w * 0.66, y0 + 95.0 - frac * 35.0),
                            Point::new(w + 20.0, y0 - 15.0 + frac * 25.0),
                        );
                    });
                    frame.stroke(
                        &path,
                        Stroke::default().with_width(1.25).with_color(curve_color),
                    );
                }
            }
        });
        vec![geom]
    }
}

/* ---------- Spring-Animated Liquid Glass Tab Bar ---------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabIconKind {
    Overview,
    Signals,
    Paper,
    Filings,
    Research,
    Backtest,
    Agent,
    Activity,
    Settings,
}

#[derive(Debug, Clone)]
pub struct GlassTabItem {
    pub index: usize,
    pub label: &'static str,
    pub icon: TabIconKind,
}

struct TabBarState {
    pill_x: Spring,
    pill_w: Spring,
    initialized: bool,
    last_active: usize,
    last_tick: Instant,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tab_rects: Vec<Rectangle>,
}

impl Default for TabBarState {
    fn default() -> Self {
        Self {
            pill_x: Spring::new(0.0, 0.34, 0.88),
            pill_w: Spring::new(90.0, 0.34, 0.90),
            initialized: false,
            last_active: usize::MAX,
            last_tick: Instant::now(),
            hovered: None,
            pressed: None,
            tab_rects: Vec::new(),
        }
    }
}

pub struct GlassTabBar<'a, Message> {
    items: Vec<GlassTabItem>,
    active_index: usize,
    palette: GlassPalette,
    on_select: Box<dyn Fn(usize) -> Message + 'a>,
}

impl<'a, Message> GlassTabBar<'a, Message> {
    pub fn new(
        items: Vec<GlassTabItem>,
        active_index: usize,
        palette: GlassPalette,
        on_select: impl Fn(usize) -> Message + 'a,
    ) -> Self {
        Self {
            items,
            active_index,
            palette,
            on_select: Box::new(on_select),
        }
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for GlassTabBar<'_, Message>
where
    Message: Clone,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TabBarState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TabBarState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Fixed(38.0))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        use iced::advanced::text::Paragraph as _;
        let state = tree.state.downcast_mut::<TabBarState>();
        let pad_outer = 3.0;
        let gap = 2.0;
        let mut cursor_x = pad_outer;
        let height = 38.0;
        let item_h = height - pad_outer * 2.0;
        state.tab_rects.clear();

        for item in &self.items {
            let p = <iced::Renderer as adv_text::Renderer>::Paragraph::with_text(adv_text::Text {
                content: item.label,
                bounds: Size::new(f32::INFINITY, item_h),
                size: Pixels(13.0),
                line_height: adv_text::LineHeight::default(),
                font: FONT_SEMIBOLD,
                align_x: adv_text::Alignment::Default,
                align_y: alignment::Vertical::Center,
                shaping: adv_text::Shaping::Basic,
                wrapping: adv_text::Wrapping::None,
            });
            let text_w = adv_text::Paragraph::min_width(&p).ceil();
            // Icon (14px) + gap (6px) + text + horizontal padding (24px)
            let w = (14.0 + 6.0 + text_w + 24.0).max(66.0);
            state
                .tab_rects
                .push(Rectangle::new(Point::new(cursor_x, pad_outer), Size::new(w, item_h)));
            cursor_x += w + gap;
        }
        let total_w = (cursor_x - gap + pad_outer).max(120.0);
        let size = limits.resolve(Length::Fixed(total_w), Length::Fixed(height), Size::new(total_w, height));
        layout::Node::new(size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<TabBarState>();
        let bounds = layout.bounds();

        // Sync target when active tab changes
        if let Some(pos) = self.items.iter().position(|it| it.index == self.active_index) {
            if let Some(rect) = state.tab_rects.get(pos) {
                if !state.initialized {
                    state.pill_x.snap(rect.x);
                    state.pill_w.snap(rect.width);
                    state.initialized = true;
                    state.last_active = self.active_index;
                } else if state.last_active != self.active_index {
                    state.pill_x
                        .set_target(rect.x, None, self.palette.reduced_motion);
                    state.pill_w
                        .set_target(rect.width, None, self.palette.reduced_motion);
                    state.last_active = self.active_index;
                    shell.request_redraw();
                } else if !state.pill_x.active
                    && !state.pill_w.active
                    && ((state.pill_x.value - rect.x).abs() > 0.5
                        || (state.pill_w.value - rect.width).abs() > 0.5)
                {
                    state.pill_x.snap(rect.x);
                    state.pill_w.snap(rect.width);
                }
            }
        }

        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let dt = now.saturating_duration_since(state.last_tick).as_secs_f32();
                state.last_tick = *now;
                let mx = state.pill_x.step(dt, self.palette.reduced_motion);
                let mw = state.pill_w.step(dt, self.palette.reduced_motion);
                if mx || mw {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let prev = state.hovered;
                state.hovered = cursor.position_in(bounds).and_then(|local| {
                    state
                        .tab_rects
                        .iter()
                        .position(|r| r.contains(local))
                });
                if prev != state.hovered {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered.take().is_some() || state.pressed.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(local) = cursor.position_in(bounds) {
                    if let Some(pos) = state.tab_rects.iter().position(|r| r.contains(local)) {
                        state.pressed = Some(pos);
                        shell.capture_event();
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(pressed_pos) = state.pressed.take() {
                    if let Some(local) = cursor.position_in(bounds) {
                        if state
                            .tab_rects
                            .get(pressed_pos)
                            .is_some_and(|r| r.contains(local))
                        {
                            if let Some(item) = self.items.get(pressed_pos) {
                                shell.publish((self.on_select)(item.index));
                            }
                        }
                    }
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<TabBarState>();
        if let Some(local) = cursor.position_in(layout.bounds()) {
            if state.tab_rects.iter().any(|r| r.contains(local)) {
                return mouse::Interaction::Pointer;
            }
        }
        mouse::Interaction::None
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::text::Renderer as _;

        let state = tree.state.downcast_ref::<TabBarState>();
        let bounds = layout.bounds();
        let p = &self.palette;

        // Outer glass rail well
        renderer.fill_quad(
            Quad {
                bounds,
                border: Border {
                    color: p.hairline,
                    width: 1.0,
                    radius: Radius::new(999.0),
                },
                shadow: Shadow::default(),
                snap: true,
            },
            p.well,
        );

        // Animated Liquid Glass pill
        if state.initialized && !state.tab_rects.is_empty() {
            let stretch = if p.reduced_motion {
                1.0
            } else {
                (1.0 + state.pill_x.velocity.abs() / 4200.0).min(1.045)
            };
            let w = (state.pill_w.value * stretch).max(28.0);
            let dw = (w - state.pill_w.value) * 0.5;
            let pill_bounds = Rectangle::new(
                Point::new(bounds.x + state.pill_x.value - dw, bounds.y + 3.0),
                Size::new(w, (bounds.height - 6.0).max(20.0)),
            );
            renderer.fill_quad(
                Quad {
                    bounds: pill_bounds,
                    border: Border {
                        color: if p.is_dark { p.hairline_strong } else { p.rim_top },
                        width: 1.0,
                        radius: Radius::new(999.0),
                    },
                    shadow: p.shadow_sm,
                    snap: true,
                },
                p.glass_pill,
            );
        }

        // Labels and crisp indicator dots/glyphs
        for (pos, item) in self.items.iter().enumerate() {
            let Some(local_rect) = state.tab_rects.get(pos) else {
                continue;
            };
            let abs_rect = Rectangle::new(
                Point::new(bounds.x + local_rect.x, bounds.y + local_rect.y),
                local_rect.size(),
            );
            let is_active = item.index == self.active_index;
            let is_hovered = state.hovered == Some(pos);
            let is_pressed = state.pressed == Some(pos);

            let text_color = if is_active || is_hovered { p.ink } else { p.muted };
            let scale_press: f32 = if is_pressed && !p.reduced_motion { 0.965 } else { 1.0 };

            let draw_fn = |r: &mut iced::Renderer| {
                // Crisp icon marker + label
                let icon_color = if is_active { p.accent } else { text_color };
                draw_tab_icon(r, item.icon, abs_rect, icon_color);
                let text_pos = Point::new(abs_rect.x + 12.0 + 14.0 + 6.0, abs_rect.center_y());
                r.fill_text(
                    adv_text::Text {
                        content: item.label.to_string(),
                        bounds: Size::new((abs_rect.width - 34.0).max(10.0), abs_rect.height),
                        size: Pixels(13.0),
                        line_height: adv_text::LineHeight::default(),
                        font: if is_active { FONT_SEMIBOLD } else { FONT_REGULAR },
                        align_x: adv_text::Alignment::Left,
                        align_y: alignment::Vertical::Center,
                        shaping: adv_text::Shaping::Basic,
                        wrapping: adv_text::Wrapping::None,
                    },
                    text_pos,
                    text_color,
                    *viewport,
                );
            };

            if (scale_press - 1.0).abs() > 0.001 {
                let c = abs_rect.center();
                let t = Transformation::translate(c.x, c.y)
                    * Transformation::scale(scale_press)
                    * Transformation::translate(-c.x, -c.y);
                renderer.with_transformation(t, draw_fn);
            } else {
                draw_fn(renderer);
            }
        }
    }
}

fn fill_outline(r: &mut iced::Renderer, ox: f32, oy: f32, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Color) {
    use iced::advanced::Renderer as _;
    r.fill_quad(
        Quad {
            bounds: Rectangle::new(Point::new(ox + x, oy + y), Size::new(w, h)),
            border: Border {
                color: c,
                width: 1.4,
                radius: Radius::new(rad),
            },
            shadow: Shadow::default(),
            snap: true,
        },
        Color::TRANSPARENT,
    );
}

fn fill_solid(r: &mut iced::Renderer, ox: f32, oy: f32, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Color) {
    use iced::advanced::Renderer as _;
    r.fill_quad(
        Quad {
            bounds: Rectangle::new(Point::new(ox + x, oy + y), Size::new(w, h)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius::new(rad),
            },
            shadow: Shadow::default(),
            snap: true,
        },
        c,
    );
}

fn draw_tab_icon(r: &mut iced::Renderer, kind: TabIconKind, rect: Rectangle, color: Color) {
    let ox = rect.x + 12.0;
    let oy = rect.center_y() - 6.0;
    match kind {
        TabIconKind::Overview => {
            fill_outline(r, ox, oy, 1.0, 1.0, 4.5, 4.5, 1.2, color);
            fill_outline(r, ox, oy, 6.5, 1.0, 4.5, 4.5, 1.2, color);
            fill_outline(r, ox, oy, 1.0, 6.5, 4.5, 4.5, 1.2, color);
            fill_outline(r, ox, oy, 6.5, 6.5, 4.5, 4.5, 1.2, color);
        }
        TabIconKind::Signals => {
            fill_solid(r, ox, oy, 1.0, 8.0, 2.0, 3.5, 1.0, color);
            fill_solid(r, ox, oy, 4.2, 5.2, 2.0, 6.3, 1.0, color);
            fill_solid(r, ox, oy, 7.4, 3.0, 2.0, 8.5, 1.0, color);
            fill_solid(r, ox, oy, 10.6, 1.2, 2.0, 10.3, 1.0, color);
        }
        TabIconKind::Paper => {
            fill_outline(r, ox, oy, 0.5, 2.0, 11.5, 8.5, 2.0, color);
            fill_solid(r, ox, oy, 1.2, 4.8, 10.0, 1.4, 0.5, color);
        }
        TabIconKind::Filings => {
            fill_outline(r, ox, oy, 1.5, 0.8, 9.0, 10.5, 1.5, color);
            fill_solid(r, ox, oy, 3.6, 4.2, 4.8, 1.3, 0.6, color);
            fill_solid(r, ox, oy, 3.6, 7.0, 3.5, 1.3, 0.6, color);
        }
        TabIconKind::Research => {
            fill_outline(r, ox, oy, 4.0, 1.0, 4.2, 3.5, 1.0, color);
            fill_outline(r, ox, oy, 1.5, 4.5, 9.2, 6.8, 2.2, color);
        }
        TabIconKind::Backtest => {
            fill_solid(r, ox, oy, 1.2, 7.2, 2.2, 4.0, 1.0, color);
            fill_solid(r, ox, oy, 4.4, 4.0, 2.2, 7.2, 1.0, color);
            fill_solid(r, ox, oy, 7.6, 5.6, 2.2, 5.6, 1.0, color);
            fill_solid(r, ox, oy, 10.8, 1.5, 2.2, 9.7, 1.0, color);
        }
        TabIconKind::Agent => {
            fill_outline(r, ox, oy, 1.2, 1.6, 10.0, 7.2, 2.0, color);
            fill_solid(r, ox, oy, 3.8, 4.4, 1.8, 1.8, 0.9, color);
            fill_solid(r, ox, oy, 6.8, 4.4, 1.8, 1.8, 0.9, color);
            fill_solid(r, ox, oy, 3.8, 10.2, 4.8, 1.4, 0.7, color);
        }
        TabIconKind::Activity => {
            fill_solid(r, ox, oy, 1.0, 5.5, 2.5, 1.5, 0.7, color);
            fill_solid(r, ox, oy, 4.0, 2.2, 2.0, 7.5, 1.0, color);
            fill_solid(r, ox, oy, 6.8, 3.8, 2.0, 6.2, 1.0, color);
            fill_solid(r, ox, oy, 9.4, 5.5, 2.6, 1.5, 0.7, color);
        }
        TabIconKind::Settings => {
            fill_solid(r, ox, oy, 1.0, 2.4, 10.5, 1.4, 0.7, color);
            fill_solid(r, ox, oy, 3.2, 1.4, 3.2, 3.4, 1.6, color);
            fill_solid(r, ox, oy, 1.0, 5.8, 10.5, 1.4, 0.7, color);
            fill_solid(r, ox, oy, 6.8, 4.8, 3.2, 3.4, 1.6, color);
            fill_solid(r, ox, oy, 1.0, 9.2, 10.5, 1.4, 0.7, color);
            fill_solid(r, ox, oy, 4.0, 8.2, 3.2, 3.4, 1.6, color);
        }
    }
}

impl<'a, Message> From<GlassTabBar<'a, Message>> for Element<'a, Message>
where
    Message: Clone + 'a,
{
    fn from(bar: GlassTabBar<'a, Message>) -> Self {
        Element::new(bar)
    }
}

/* ---------- Spring Motion Layer (Sheet, Modal, Toast, View Cross-Slide) ---------- */

pub struct GlassMotionLayer<'a, Message> {
    content: Element<'a, Message>,
    offset: Vector,
    scale: f32,
    clip: bool,
}

impl<'a, Message> GlassMotionLayer<'a, Message> {
    pub fn new(content: impl Into<Element<'a, Message>>) -> Self {
        Self {
            content: content.into(),
            offset: Vector::ZERO,
            scale: 1.0,
            clip: false,
        }
    }

    pub fn offset(mut self, offset: Vector) -> Self {
        self.offset = offset;
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn clip(mut self, clip: bool) -> Self {
        self.clip = clip;
        self
    }

    fn transform_for(&self, bounds: Rectangle) -> Transformation {
        let mut t = Transformation::translate(self.offset.x, self.offset.y);
        if (self.scale - 1.0).abs() > 0.0005 {
            let c = bounds.center();
            t = t
                * Transformation::translate(c.x, c.y)
                * Transformation::scale(self.scale)
                * Transformation::translate(-c.x, -c.y);
        }
        t
    }

    fn local_cursor(&self, cursor: mouse::Cursor, bounds: Rectangle) -> mouse::Cursor {
        if let Some(pos) = cursor.position() {
            let inv = self.transform_for(bounds).inverse();
            mouse::Cursor::Available(pos * inv)
        } else {
            cursor
        }
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for GlassMotionLayer<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let local_cursor = self.local_cursor(cursor, layout.bounds());
        let local_event = match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let inv = self.transform_for(layout.bounds()).inverse();
                Event::Mouse(mouse::Event::CursorMoved {
                    position: *position * inv,
                })
            }
            _ => event.clone(),
        };
        self.content.as_widget_mut().update(
            tree,
            &local_event,
            layout,
            local_cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let local_cursor = self.local_cursor(cursor, layout.bounds());
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, local_cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let bounds = layout.bounds();
        let local_cursor = self.local_cursor(cursor, bounds);
        let t = self.transform_for(bounds);
        let draw_inner = |r: &mut iced::Renderer| {
            if self.clip {
                r.with_layer(bounds, |r2| {
                    self.content.as_widget().draw(
                        tree,
                        r2,
                        theme,
                        style,
                        layout,
                        local_cursor,
                        viewport,
                    );
                });
            } else {
                self.content.as_widget().draw(
                    tree,
                    r,
                    theme,
                    style,
                    layout,
                    local_cursor,
                    viewport,
                );
            }
        };
        if (self.offset.x.abs() > 0.01)
            || (self.offset.y.abs() > 0.01)
            || (self.scale - 1.0).abs() > 0.0005
        {
            renderer.with_transformation(t, draw_inner);
        } else {
            draw_inner(renderer);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            tree,
            layout,
            renderer,
            viewport,
            translation + self.offset,
        )
    }
}

impl<'a, Message> From<GlassMotionLayer<'a, Message>> for Element<'a, Message>
where
    Message: 'a,
{
    fn from(layer: GlassMotionLayer<'a, Message>) -> Self {
        Element::new(layer)
    }
}

/* ---------- Micro-Visualizations (Meters, Progress, Equity Curve) ---------- */

#[derive(Debug, Clone)]
pub struct BipolarMeter {
    pub score: f64,
    pub palette: GlassPalette,
}

impl<Message> canvas::Program<Message> for BipolarMeter {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let track = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), Radius::new(h * 0.5));
        frame.fill(&track, self.palette.well_hover);

        let mid = w * 0.5;
        let clamped = self.score.clamp(-1.0, 1.0) as f32;
        let bar_w = (clamped.abs() * mid).max(if clamped.abs() > 0.01 { 2.0 } else { 0.0 });
        let bar_x = if clamped >= 0.0 { mid } else { mid - bar_w };
        if bar_w > 0.5 {
            let fill = Path::rounded_rectangle(
                Point::new(bar_x, 1.0),
                Size::new(bar_w, (h - 2.0).max(2.0)),
                Radius::new(h * 0.5),
            );
            frame.fill(
                &fill,
                if clamped < 0.0 {
                    self.palette.neg
                } else {
                    self.palette.pos
                },
            );
        }
        let center_line = Path::line(Point::new(mid, 0.0), Point::new(mid, h));
        frame.stroke(
            &center_line,
            Stroke::default()
                .with_width(1.0)
                .with_color(self.palette.hairline_strong),
        );
        vec![frame.into_geometry()]
    }
}

pub fn bipolar_meter<'a, Message: 'a>(score: f64, palette: GlassPalette) -> Element<'a, Message> {
    iced::widget::canvas(BipolarMeter { score, palette })
        .width(78)
        .height(8)
        .into()
}

#[derive(Debug, Clone)]
pub struct ProgressTrack {
    pub fraction: f32,
    pub palette: GlassPalette,
    pub on_focus_card: bool,
}

impl<Message> canvas::Program<Message> for ProgressTrack {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let h = bounds.height;
        let track_bg = if self.on_focus_card {
            Color::from_rgba8(255, 255, 255, 0.16)
        } else {
            self.palette.well_hover
        };
        let track = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), Radius::new(h * 0.5));
        frame.fill(&track, track_bg);
        let frac = self.fraction.clamp(0.0, 1.0);
        if frac > 0.005 {
            let fill_w = (bounds.width * frac).max(h);
            let fill = Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(fill_w.min(bounds.width), h),
                Radius::new(h * 0.5),
            );
            let grad = canvas::gradient::Linear::new(Point::ORIGIN, Point::new(fill_w, 0.0))
                .add_stop(0.0, self.palette.accent)
                .add_stop(1.0, self.palette.mint);
            frame.fill(&fill, canvas::Gradient::from(grad));
        }
        vec![frame.into_geometry()]
    }
}

pub fn progress_track<'a, Message: 'a>(
    fraction: f32,
    palette: GlassPalette,
    width: impl Into<Length>,
    height: f32,
    on_focus_card: bool,
) -> Element<'a, Message> {
    iced::widget::canvas(ProgressTrack {
        fraction,
        palette,
        on_focus_card,
    })
    .width(width)
    .height(height)
    .into()
}

#[derive(Debug, Clone, Copy)]
pub struct EquitySample {
    pub at: i64,
    pub ret_pct: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct TradeMarker {
    pub at: i64,
    pub ret_pct: f64,
    pub buy: bool,
    pub capped: bool,
    pub trade_index: usize,
}

#[derive(Debug, Clone)]
pub struct EquityHover {
    pub at: i64,
    pub capped: Option<f64>,
    pub uncapped: Option<f64>,
    pub trades: Vec<TradeMarker>,
}

pub struct EquityCurveChart<'a, Message> {
    pub capped: Vec<EquitySample>,
    pub uncapped: Vec<EquitySample>,
    pub markers: Vec<TradeMarker>,
    pub palette: GlassPalette,
    pub on_hover: Box<dyn Fn(Option<EquityHover>) -> Message + 'a>,
}

#[derive(Default)]
pub struct EquityHoverState {
    hover_x: Option<f32>,
}

const PLOT_PAD: f32 = 18.0;

struct EquityPlot {
    first: i64,
    span: i64,
    low: f64,
    range: f64,
    width: f32,
    height: f32,
}

impl EquityPlot {
    fn x(&self, at: i64) -> f32 {
        PLOT_PAD + (at - self.first) as f32 / self.span as f32 * self.width
    }

    fn y(&self, ret: f64) -> f32 {
        PLOT_PAD + (1.0 - (ret - self.low) / self.range) as f32 * self.height
    }

    fn center(&self, marker: &TradeMarker) -> Point {
        let offset = if marker.buy { 9.0 } else { -9.0 };
        Point::new(self.x(marker.at), self.y(marker.ret_pct) + offset)
    }

    fn hits(&self, markers: &[TradeMarker], cursor: Point) -> Vec<TradeMarker> {
        markers
            .iter()
            .copied()
            .filter(|m| self.center(m).distance(cursor) <= 8.0)
            .collect()
    }
}

pub fn return_at(samples: &[EquitySample], at: i64) -> Option<f64> {
    let n = samples.partition_point(|s| s.at <= at);
    samples[..n].last().map(|s| s.ret_pct)
}

impl<Message> EquityCurveChart<'_, Message> {
    fn plot(&self, bounds: Rectangle) -> Option<EquityPlot> {
        let samples = self.capped.iter().chain(&self.uncapped);
        let times = samples
            .clone()
            .map(|s| s.at)
            .chain(self.markers.iter().map(|m| m.at));
        let first = times.clone().min()?;
        let last = times.max()?;
        let low = samples.clone().map(|s| s.ret_pct).fold(0.0_f64, f64::min);
        let high = samples.map(|s| s.ret_pct).fold(0.5_f64, f64::max);
        Some(EquityPlot {
            first,
            span: (last - first).max(1),
            low,
            range: high - low,
            width: (bounds.width - 2.0 * PLOT_PAD).max(1.0),
            height: (bounds.height - 2.0 * PLOT_PAD).max(1.0),
        })
    }
}

impl<Message> canvas::Program<Message> for EquityCurveChart<'_, Message> {
    type State = EquityHoverState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let local = match event {
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => cursor.position_in(bounds),
            canvas::Event::Mouse(mouse::Event::CursorLeft) => None,
            _ => return None,
        };
        let Some(local) = local else {
            state.hover_x.take()?;
            return Some(canvas::Action::publish((self.on_hover)(None)));
        };
        let plot = self.plot(bounds)?;
        let mut trades = plot.hits(&self.markers, local);
        trades.sort_by(|a, b| {
            plot.center(a)
                .distance(local)
                .total_cmp(&plot.center(b).distance(local))
        });
        let fraction = ((local.x - PLOT_PAD) / plot.width).clamp(0.0, 1.0);
        let at = trades.first().map_or_else(
            || plot.first + (fraction as f64 * plot.span as f64).round() as i64,
            |m| m.at,
        );
        state.hover_x = Some(plot.x(at));
        let hover = EquityHover {
            at,
            capped: return_at(&self.capped, at),
            uncapped: return_at(&self.uncapped, at),
            trades,
        };
        Some(canvas::Action::publish((self.on_hover)(Some(hover))).and_capture())
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let p = &self.palette;
        let pad = PLOT_PAD;
        let w = bounds.width;
        let h = bounds.height;
        let Some(plot) = self.plot(bounds) else {
            return vec![frame.into_geometry()];
        };
        let x_of = |t| plot.x(t);
        let y_of = |r| plot.y(r);

        // 0% reference baseline
        let y0 = y_of(0.0);
        let zero_line = Path::line(Point::new(pad, y0), Point::new(w - pad, y0));
        frame.stroke(
            &zero_line,
            Stroke::default()
                .with_width(1.0)
                .with_color(p.hairline_strong),
        );

        // Capped area fill
        if self.capped.len() >= 2 {
            let area = Path::new(|b| {
                b.move_to(Point::new(x_of(self.capped[0].at), y0));
                for pt in &self.capped {
                    b.line_to(Point::new(x_of(pt.at), y_of(pt.ret_pct)));
                }
                b.line_to(Point::new(x_of(self.capped.last().unwrap().at), y0));
                b.close();
            });
            let grad = canvas::gradient::Linear::new(Point::new(0.0, pad), Point::new(0.0, h - pad))
                .add_stop(0.0, Color { a: 0.28, ..p.accent })
                .add_stop(1.0, Color { a: 0.01, ..p.accent });
            frame.fill(&area, canvas::Gradient::from(grad));
        }

        // Uncapped stroke
        if self.uncapped.len() >= 2 {
            let line = Path::new(|b| {
                for (i, pt) in self.uncapped.iter().enumerate() {
                    let pt2 = Point::new(x_of(pt.at), y_of(pt.ret_pct));
                    if i == 0 {
                        b.move_to(pt2);
                    } else {
                        b.line_to(pt2);
                    }
                }
            });
            frame.stroke(
                &line,
                Stroke::default()
                    .with_width(2.0)
                    .with_color(p.blue),
            );
        }

        // Capped stroke
        if self.capped.len() >= 2 {
            let line = Path::new(|b| {
                for (i, pt) in self.capped.iter().enumerate() {
                    let pt2 = Point::new(x_of(pt.at), y_of(pt.ret_pct));
                    if i == 0 {
                        b.move_to(pt2);
                    } else {
                        b.line_to(pt2);
                    }
                }
            });
            frame.stroke(
                &line,
                Stroke::default()
                    .with_width(2.5)
                    .with_color(p.accent),
            );
        }

        // Interactive hover crosshair
        if let Some(hx) = state.hover_x {
            let cross = Path::line(Point::new(hx, pad), Point::new(hx, h - pad));
            frame.stroke(
                &cross,
                Stroke::default()
                    .with_width(1.2)
                    .with_color(Color { a: 0.75, ..p.muted }),
            );
        }

        // Keep triangle tips clear of the return lines. Coincident fills
        // share a glyph and all appear in the hover readout.
        for marker in &self.markers {
            let center = plot.center(marker);
            let direction = if marker.buy { 1.0 } else { -1.0 };
            let triangle = Path::new(|b| {
                b.move_to(Point::new(center.x, center.y - direction * 6.0));
                b.line_to(Point::new(center.x - 6.0, center.y + direction * 5.0));
                b.line_to(Point::new(center.x + 6.0, center.y + direction * 5.0));
                b.close();
            });
            frame.stroke(&triangle, Stroke::default().with_width(2.5).with_color(p.bg_base));
            frame.fill(&triangle, if marker.buy { p.pos } else { p.neg });
        }

        vec![frame.into_geometry()]
    }
}

/* ---------- Liquid Glass Container & Control Styles ---------- */

pub fn brand_logo<'a>(size: f32) -> svg::Svg<'a> {
    svg(svg::Handle::from_memory(LOGO_SVG_BYTES))
        .width(size)
        .height(size)
        .content_fit(ContentFit::Contain)
}

pub fn brand_mark_box<'a, Message: 'a>(size: f32) -> container::Container<'a, Message> {
    let grad = Gradient::Linear(
        gradient::Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 1.4))
            .add_stop(0.0, Color::from_rgb8(0x1c, 0x6b, 0x53))
            .add_stop(0.68, Color::from_rgb8(0x0d, 0x3a, 0x2d))
            .add_stop(1.0, Color::from_rgb8(0x07, 0x23, 0x1b)),
    );
    container(brand_logo(size * 0.78))
        .width(size)
        .height(size)
        .center_x(size)
        .center_y(size)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(grad)),
            border: Border {
                color: Color::from_rgba8(255, 255, 255, 0.28),
                width: 1.0,
                radius: Radius::new(11.0),
            },
            shadow: Shadow {
                color: Color::from_rgba8(6, 40, 30, 0.28),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 12.0,
            },
            ..container::Style::default()
        })
}

pub fn chrome_style(p: GlassPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.ink),
        background: Some(Background::Color(p.glass_chrome)),
        border: Border {
            color: if p.is_dark { p.hairline } else { p.rim_top },
            width: 1.0,
            radius: Radius::new(24.0),
        },
        shadow: p.shadow_glass,
        snap: true,
    }
}

pub fn card_style(p: GlassPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.ink),
        background: Some(Background::Color(p.glass_surface)),
        border: Border {
            color: if p.is_dark { p.hairline } else { p.rim_top },
            width: 1.0,
            radius: Radius::new(22.0),
        },
        shadow: p.shadow_glass,
        snap: true,
    }
}

pub fn focus_card_style(p: GlassPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let bg = if p.reduced_transparency {
            Background::Color(Color::from_rgb8(0x0d, 0x45, 0x36))
        } else {
            Background::Gradient(Gradient::Linear(
                gradient::Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 1.5))
                    .add_stop(0.0, Color::from_rgba8(10, 56, 44, 0.92))
                    .add_stop(1.0, Color::from_rgba8(14, 78, 62, 0.86)),
            ))
        };
        container::Style {
            text_color: Some(Color::from_rgb8(0xf2, 0xfb, 0xf6)),
            background: Some(bg),
            border: Border {
                color: Color::from_rgba8(176, 240, 205, 0.28),
                width: 1.0,
                radius: Radius::new(22.0),
            },
            shadow: Shadow {
                color: Color::from_rgba8(5, 34, 26, 0.42),
                offset: Vector::new(0.0, 14.0),
                blur_radius: 36.0,
            },
            snap: true,
        }
    }
}

pub fn well_style(p: GlassPalette, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.ink),
        background: Some(Background::Color(p.well)),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: Radius::new(radius),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn sheet_style(p: GlassPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.ink),
        background: Some(Background::Color(p.glass_sheet)),
        border: Border {
            color: p.hairline_strong,
            width: 1.0,
            radius: Radius::new(24.0),
        },
        shadow: p.shadow_float,
        snap: true,
    }
}

pub fn toast_style(p: GlassPalette, err: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(if err { p.neg } else { p.ink }),
        background: Some(Background::Color(p.glass_sheet)),
        border: Border {
            color: if err {
                Color::from_rgba8(205, 58, 36, 0.42)
            } else {
                p.hairline_strong
            },
            width: 1.0,
            radius: Radius::new(999.0),
        },
        shadow: p.shadow_float,
        snap: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertTone {
    Warn,
    Ok,
    Info,
    Error,
}

pub fn alert_box<'a, Message: 'a>(
    p: GlassPalette,
    tone: AlertTone,
    msg: impl Into<String>,
) -> container::Container<'a, Message> {
    let (bg, border_c, fg) = match tone {
        AlertTone::Warn => (p.warn_bg, Color::from_rgba8(214, 138, 16, 0.28), p.warn),
        AlertTone::Ok => (p.pos_bg, Color::from_rgba8(16, 168, 116, 0.28), p.pos),
        AlertTone::Info => (p.glass_surface, p.hairline, p.ink_2),
        AlertTone::Error => (p.neg_bg, Color::from_rgba8(205, 58, 36, 0.34), p.neg),
    };
    container(text(msg.into()).size(13).color(fg))
        .width(Length::Fill)
        .padding([11, 15])
        .style(move |_| container::Style {
            text_color: Some(fg),
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_c,
                width: 1.0,
                radius: Radius::new(16.0),
            },
            shadow: p.shadow_sm,
            snap: true,
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    Pos,
    Neutral,
    Warn,
    Bad,
    #[allow(dead_code)]
    Accent,
    FocusMint,
    FocusNeutral,
}

pub fn tag_pill<'a, Message: 'a>(
    p: GlassPalette,
    label: impl Into<String>,
    tone: TagTone,
) -> container::Container<'a, Message> {
    let (bg, border_c, fg) = match tone {
        TagTone::Pos => (p.pos_bg, Color::TRANSPARENT, p.pos),
        TagTone::Neutral => (p.well, p.hairline, p.ink_2),
        TagTone::Warn => (p.warn_bg, Color::TRANSPARENT, p.warn),
        TagTone::Bad => (p.neg_bg, Color::TRANSPARENT, p.neg),
        TagTone::Accent => (p.accent_tint, Color::from_rgba8(6, 110, 84, 0.24), p.accent),
        TagTone::FocusMint => (
            Color::from_rgba8(180, 244, 204, 0.16),
            Color::from_rgba8(180, 244, 204, 0.24),
            Color::from_rgb8(0xc5, 0xf7, 0xd8),
        ),
        TagTone::FocusNeutral => (
            Color::from_rgba8(255, 255, 255, 0.11),
            Color::from_rgba8(255, 255, 255, 0.18),
            Color::from_rgb8(0xe2, 0xf1, 0xea),
        ),
    };
    container(
        text(label.into())
            .size(12)
            .font(FONT_SEMIBOLD)
            .color(fg),
    )
    .padding([4, 10])
    .style(move |_| container::Style {
        text_color: Some(fg),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_c,
            width: if border_c.a > 0.0 { 1.0 } else { 0.0 },
            radius: Radius::new(999.0),
        },
        shadow: Shadow::default(),
        snap: true,
    })
}

pub fn badge_pill<'a, Message: 'a>(
    p: GlassPalette,
    label: &'a str,
    demo: bool,
) -> container::Container<'a, Message> {
    let (bg, border_c, fg) = if demo {
        (p.warn_bg, Color::from_rgba8(214, 138, 16, 0.30), p.warn)
    } else {
        (
            p.accent_tint,
            Color::from_rgba8(6, 110, 84, 0.22),
            p.accent,
        )
    };
    container(
        text(label)
            .size(11)
            .font(FONT_BOLD)
            .color(fg),
    )
    .padding([5, 11])
    .style(move |_| container::Style {
        text_color: Some(fg),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_c,
            width: 1.0,
            radius: Radius::new(999.0),
        },
        shadow: Shadow::default(),
        snap: true,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Default,
    Primary,
    Secondary,
    Warn,
    #[allow(dead_code)]
    Danger,
    FocusPrimary,
    FocusSecondary,
    FocusWarn,
}

pub fn glass_button_style(
    p: GlassPalette,
    kind: BtnKind,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let pressed = matches!(status, button::Status::Pressed);
        let hovered = matches!(status, button::Status::Hovered);
        let disabled = matches!(status, button::Status::Disabled);

        let (mut bg, mut fg, border_c, shadow) = match kind {
            BtnKind::Default => (
                Background::Color(if hovered {
                    p.glass_control_hover
                } else if pressed {
                    p.glass_control_press
                } else {
                    p.glass_control
                }),
                p.ink,
                p.hairline_strong,
                p.shadow_sm,
            ),
            BtnKind::Primary => {
                let top = if hovered { p.accent_hover } else { p.accent };
                let bot = p.accent_hover;
                (
                    Background::Gradient(Gradient::Linear(
                        gradient::Linear::new(Radians(std::f32::consts::PI))
                            .add_stop(0.0, top)
                            .add_stop(1.0, bot),
                    )),
                    p.accent_ink,
                    Color::from_rgba8(255, 255, 255, 0.26),
                    Shadow {
                        color: Color::from_rgba8(6, 98, 74, 0.30),
                        offset: Vector::new(0.0, 5.0),
                        blur_radius: 16.0,
                    },
                )
            }
            BtnKind::Secondary => (
                Background::Color(if hovered {
                    p.well_hover
                } else if pressed {
                    p.glass_control_press
                } else {
                    p.well
                }),
                p.ink,
                p.hairline_strong,
                p.shadow_sm,
            ),
            BtnKind::Warn => (
                Background::Color(p.warn_bg),
                p.warn,
                Color::from_rgba8(214, 138, 16, 0.34),
                p.shadow_sm,
            ),
            BtnKind::Danger => (
                Background::Color(p.neg_bg),
                p.neg,
                Color::from_rgba8(205, 58, 36, 0.32),
                p.shadow_sm,
            ),
            BtnKind::FocusPrimary => (
                Background::Gradient(Gradient::Linear(
                    gradient::Linear::new(Radians(std::f32::consts::PI))
                        .add_stop(
                            0.0,
                            if hovered {
                                Color::from_rgb8(0xc8, 0xf9, 0xd8)
                            } else {
                                Color::from_rgb8(0xb8, 0xf4, 0xcd)
                            },
                        )
                        .add_stop(1.0, Color::from_rgb8(0x8d, 0xe4, 0xb3)),
                )),
                Color::from_rgb8(0x09, 0x33, 0x26),
                Color::from_rgba8(255, 255, 255, 0.58),
                Shadow {
                    color: Color::from_rgba8(0, 0, 0, 0.24),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 14.0,
                },
            ),
            BtnKind::FocusSecondary => (
                Background::Color(if hovered {
                    Color::from_rgba8(255, 255, 255, 0.21)
                } else if pressed {
                    Color::from_rgba8(255, 255, 255, 0.08)
                } else {
                    Color::from_rgba8(255, 255, 255, 0.12)
                }),
                Color::from_rgb8(0xf3, 0xfb, 0xf7),
                Color::from_rgba8(255, 255, 255, 0.26),
                Shadow::default(),
            ),
            BtnKind::FocusWarn => (
                Background::Color(if hovered {
                    Color::from_rgba8(255, 198, 102, 0.30)
                } else {
                    Color::from_rgba8(255, 198, 102, 0.22)
                }),
                Color::from_rgb8(0xff, 0xe2, 0xad),
                Color::from_rgba8(255, 212, 138, 0.44),
                Shadow::default(),
            ),
        };

        if pressed {
            if let Background::Color(c) = bg {
                bg = Background::Color(Color {
                    a: (c.a * 0.84).max(0.12),
                    ..c
                });
            }
        }
        if disabled {
            fg = Color { a: fg.a * 0.48, ..fg };
            if let Background::Color(c) = bg {
                bg = Background::Color(Color { a: c.a * 0.55, ..c });
            }
        }

        button::Style {
            background: Some(bg),
            text_color: fg,
            border: Border {
                color: border_c,
                width: 1.0,
                radius: Radius::new(999.0),
            },
            shadow: if disabled || pressed { Shadow::default() } else { shadow },
            snap: true,
        }
    }
}

pub fn seg_button_style(
    p: GlassPalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let (bg, fg, border_c, shadow) = if active {
            (
                Some(Background::Color(p.glass_pill)),
                p.ink,
                if p.is_dark { p.hairline_strong } else { p.rim_top },
                p.shadow_sm,
            )
        } else {
            (
                if pressed {
                    Some(Background::Color(p.well_hover))
                } else {
                    None
                },
                if hovered { p.ink } else { p.muted },
                Color::TRANSPARENT,
                Shadow::default(),
            )
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                color: border_c,
                width: if active { 1.0 } else { 0.0 },
                radius: Radius::new(999.0),
            },
            shadow,
            snap: true,
        }
    }
}

pub fn row_button_style(p: GlassPalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            button::Status::Pressed => Some(Background::Color(p.well_hover)),
            button::Status::Hovered => Some(Background::Color(p.well)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: p.ink,
            border: Border::default(),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn link_button_style(p: GlassPalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            Some(Background::Color(p.accent_tint))
        } else {
            None
        },
        text_color: p.accent,
        border: Border {
            radius: Radius::new(6.0),
            ..Border::default()
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn glass_input_style(
    p: GlassPalette,
    radius: f32,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let border_c = match status {
            text_input::Status::Focused { .. } => p.accent,
            text_input::Status::Hovered => Color { a: 0.72, ..p.accent },
            _ => p.hairline_strong,
        };
        text_input::Style {
            background: Background::Color(p.input_bg),
            border: Border {
                color: border_c,
                width: if matches!(status, text_input::Status::Focused { .. }) {
                    1.5
                } else {
                    1.0
                },
                radius: Radius::new(radius),
            },
            icon: p.muted,
            placeholder: p.muted,
            value: p.ink,
            selection: p.accent_tint,
        }
    }
}

pub fn glass_editor_style(p: GlassPalette) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let border_c = match status {
            text_editor::Status::Focused { .. } => p.accent,
            text_editor::Status::Hovered => Color { a: 0.72, ..p.accent },
            _ => p.hairline_strong,
        };
        text_editor::Style {
            background: Background::Color(p.input_bg),
            border: Border {
                color: border_c,
                width: if matches!(status, text_editor::Status::Focused { .. }) {
                    1.5
                } else {
                    1.0
                },
                radius: Radius::new(11.0),
            },
            placeholder: p.muted,
            value: p.ink,
            selection: p.accent_tint,
        }
    }
}

pub fn glass_pick_list_style(p: GlassPalette) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| {
        let border_c = match status {
            pick_list::Status::Opened { .. } => p.accent,
            pick_list::Status::Hovered => Color { a: 0.72, ..p.accent },
            _ => p.hairline_strong,
        };
        pick_list::Style {
            text_color: p.ink,
            placeholder_color: p.muted,
            handle_color: p.muted,
            background: Background::Color(p.input_bg),
            border: Border {
                color: border_c,
                width: 1.0,
                radius: Radius::new(11.0),
            },
        }
    }
}

pub fn glass_menu_style(p: GlassPalette) -> impl Fn(&Theme) -> iced::overlay::menu::Style {
    move |_| iced::overlay::menu::Style {
        background: Background::Color(p.glass_sheet),
        border: Border {
            color: p.hairline_strong,
            width: 1.0,
            radius: Radius::new(14.0),
        },
        text_color: p.ink,
        selected_text_color: p.accent_ink,
        selected_background: Background::Color(p.accent),
        shadow: p.shadow_float,
    }
}

pub fn glass_toggler_style(p: GlassPalette) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let (is_toggled, hovered, disabled) = match status {
            toggler::Status::Active { is_toggled } => (is_toggled, false, false),
            toggler::Status::Hovered { is_toggled } => (is_toggled, true, false),
            toggler::Status::Disabled { is_toggled } => (is_toggled, false, true),
        };
        let bg = if disabled {
            p.well
        } else if is_toggled {
            if hovered { p.accent_hover } else { p.accent }
        } else if hovered {
            p.hairline_strong
        } else {
            p.well_hover
        };
        toggler::Style {
            background: Background::Color(bg),
            background_border_width: if is_toggled { 0.0 } else { 1.0 },
            background_border_color: p.hairline_strong,
            foreground: Background::Color(Color::WHITE),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.ink),
            border_radius: None,
            padding_ratio: 0.14,
        }
    }
}

pub fn glass_scrollable_style(p: GlassPalette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_, status| {
        let (v_hot, h_hot) = match status {
            scrollable::Status::Hovered {
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_hovered,
                ..
            } => (is_vertical_scrollbar_hovered, is_horizontal_scrollbar_hovered),
            scrollable::Status::Dragged {
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_dragged,
                ..
            } => (is_vertical_scrollbar_dragged, is_horizontal_scrollbar_dragged),
            _ => (false, false),
        };
        let make_rail = |hot: bool| scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(if hot {
                    p.scrollbar_thumb_hover
                } else {
                    p.scrollbar_thumb
                }),
                border: Border {
                    radius: Radius::new(999.0),
                    ..Border::default()
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: make_rail(v_hot),
            horizontal_rail: make_rail(h_hot),
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(p.glass_sheet),
                border: Border {
                    color: p.hairline_strong,
                    width: 1.0,
                    radius: Radius::new(999.0),
                },
                shadow: p.shadow_float,
                icon: p.ink,
            },
        }
    }
}

pub fn padded_card<'a, Message: 'a>(
    p: GlassPalette,
    title_str: impl Into<String>,
    sub_str: impl Into<String>,
    action: Option<Element<'a, Message>>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let sub = sub_str.into();
    let mut head_col = iced::widget::column![
        text(title_str.into())
            .size(17)
            .font(FONT_SEMIBOLD)
            .color(p.ink)
    ]
    .spacing(3);
    if !sub.is_empty() {
        head_col = head_col.push(text(sub).size(12.5).color(p.muted));
    }

    let mut head_row = iced::widget::row![head_col.width(Length::Fill)]
        .align_y(Alignment::Center)
        .spacing(12);
    if let Some(act) = action {
        head_row = head_row.push(act);
    }

    let bar = container(head_row)
        .width(Length::Fill)
        .padding([16, 20])
        .style(move |_| container::Style {
            border: Border {
                color: p.hairline,
                width: 0.0,
                radius: Radius::default(),
            },
            ..container::Style::default()
        });

    let divider = container(iced::widget::space().width(Length::Fill).height(1))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.hairline)),
            ..container::Style::default()
        });

    container(iced::widget::column![bar, divider, body].width(Length::Fill))
        .width(Length::Fill)
        .style(card_style(p))
        .into()
}

pub fn capsule_btn<'a, Message: Clone + 'a>(
    p: GlassPalette,
    label: impl Into<String>,
    kind: BtnKind,
    on_press: Option<Message>,
    tiny: bool,
) -> button::Button<'a, Message> {
    let mut b = button(
        text(label.into())
            .size(if tiny { 12.0 } else { 13.0 })
            .font(FONT_SEMIBOLD),
    )
    .padding(if tiny { [6, 12] } else { [8, 15] })
    .style(glass_button_style(p, kind));
    if let Some(m) = on_press {
        b = b.on_press(m);
    }
    b
}

#[cfg(test)]
mod equity_chart_tests {
    use super::*;

    #[test]
    fn chart_hover_snaps_to_fill_and_clears_on_leave() {
        use canvas::Program;
        let chart = EquityCurveChart {
            capped: vec![
                EquitySample {
                    at: 10,
                    ret_pct: 0.0,
                },
                EquitySample {
                    at: 110,
                    ret_pct: 1.0,
                },
            ],
            uncapped: vec![],
            markers: vec![TradeMarker {
                at: 110,
                ret_pct: 1.0,
                capped: true,
                trade_index: 0,
                buy: false,
            }],
            palette: GlassPalette::light(),
            on_hover: Box::new(|hover| hover),
        };
        let bounds = Rectangle::new(Point::new(30.0, 40.0), Size::new(400.0, 180.0));
        let mut state = EquityHoverState::default();
        let position = Point::new(30.0 + 400.0 - PLOT_PAD - 5.0, 40.0 + PLOT_PAD - 9.0);
        let moved = canvas::Event::Mouse(mouse::Event::CursorMoved { position });
        let hover = chart
            .update(
                &mut state,
                &moved,
                bounds,
                mouse::Cursor::Available(position),
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap()
            .unwrap();
        assert_eq!(hover.at, 110);
        assert_eq!(hover.capped, Some(1.0));
        assert_eq!(hover.trades.len(), 1);
        let left = canvas::Event::Mouse(mouse::Event::CursorLeft);
        let cleared = chart
            .update(&mut state, &left, bounds, mouse::Cursor::Unavailable)
            .unwrap()
            .into_inner()
            .0;
        assert!(matches!(cleared, Some(None)));
        assert!(state.hover_x.is_none());
    }

    #[test]
    fn triangle_hit_testing_separates_sides_and_keeps_overlapping_fills() {
        let plot = EquityPlot {
            first: 10,
            span: 100,
            low: -1.0,
            range: 2.0,
            width: 400.0,
            height: 150.0,
        };
        let buy = TradeMarker {
            at: 60,
            ret_pct: 0.0,
            buy: true,
            capped: true,
            trade_index: 0,
        };
        let sell = TradeMarker { buy: false, ..buy };
        let markers = [
            buy,
            TradeMarker {
                capped: false,
                ..buy
            },
            sell,
        ];
        assert!(plot.center(&buy).y > plot.y(0.0));
        assert!(plot.center(&sell).y < plot.y(0.0));
        assert_eq!(plot.hits(&markers, plot.center(&buy)).len(), 2);
        assert_eq!(plot.hits(&markers, plot.center(&sell)).len(), 1);
        assert!(plot
            .hits(&markers, Point::new(plot.x(60), plot.y(0.0)))
            .is_empty());
    }
}
