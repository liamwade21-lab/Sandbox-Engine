//! The Throw panel (the spec's "The button and the panel"): [`ThrowUi`], the panel's choices, what the cursor is on and
//! the path preview of a throw at it, and the egui drawing of the panel, docked to the right edge (left of the filters
//! toolbar). `hud.rs` holds its toolbar button (`HudState::show_throw`); `click.rs` works out the hover every frame and
//! throws on a click. The choices last for the play session (nothing is saved).

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use se_core::catalog::ObjectRef;
use se_core::upos::UPos;
use se_core::usim::{RockMix, launch::DEFAULT_LAUNCH_VELOCITY};

use super::launch::{Launch, Planned, Refusal, Spot};
use super::preview::{End, Outlook};
use super::worlds::{ThrowWorlds, mix_name};
use super::{BodyOverrides, tune};
use crate::universe::SimTime;

/// What the cursor is on while the panel is open, and a throw at it as it would go now.
#[derive(Clone, Debug)]
pub struct Hover {
    /// The target a throw goes to (for a thrown body, the target of its collision).
    pub obj: ObjectRef,
    pub name: String,
    pub spot: Spot,
    /// The spot's latitude and longitude (degrees) when a surface was hit.
    pub lat_lon: Option<(f64, f64)>,
    /// The centre of what is aimed at now (the preview's frame), its turn and semi-axes (m).
    pub centre: UPos,
    pub orient: DQuat,
    pub semi: DVec3,
    /// From the camera to that centre (m).
    pub distance_m: f64,
    /// That centre from its collision's main body as drawn (m): 0 for a catalog body. A throw at a thrown body goes
    /// from the main body (`Planned::from_centre`).
    pub main_offset: DVec3,
    /// The throw as it would go (from that centre, relative to it), or why it is refused (a star, too close, crowded):
    /// a click throws exactly this, or nothing.
    pub plan: Result<Planned, Refusal>,
    /// What the panel can say of it (`preview::outlook`): its path under the target's gravity alone, or at a moving body
    /// no landing claim; `None` when refused.
    pub outlook: Option<Outlook>,
}

impl Hover {
    /// The latitude and longitude (degrees) under a point given from its centre in the universe's axes, as it is turned
    /// now.
    pub fn lat_lon_of(&self, p: DVec3) -> (f64, f64) {
        super::aim::lat_lon(self.orient.inverse() * p, self.semi)
    }
}

/// The panel's state.
#[derive(Resource)]
pub struct ThrowUi {
    /// The panel's choices.
    pub launch: Launch,
    /// The panel is shown and the cursor aims this frame (open, in free flight, the interface shown, not in photo mode).
    pub active: bool,
    /// `throw aim X Y`: the cursor taken to be at this window point (logical px) until `throw aim off`.
    pub aim_at: Option<Vec2>,
    pub hover: Option<Hover>,
    /// A short click the overlay handed over (`overlay.rs` `pick_on_click`): thrown by `click.rs` `take_click`.
    pub clicked: Option<Vec2>,
    /// `throw click [MOVED_PX]`: a press and release at the aimed point so many px apart, for the overlay's click rule.
    pub test_click: Option<f32>,
    /// A refusal of the last click, shown until the real clock's second given.
    pub message: Option<(String, f64)>,
    /// The panel's buttons as last drawn (label, centre): `throw state` logs them for `uiclick`.
    pub buttons: Vec<(String, egui::Pos2)>,
    /// The chosen rock's mass (kg), kept with the mix and diameter it is for.
    rock_mass: Option<(RockMix, f64, f64)>,
}

impl Default for ThrowUi {
    fn default() -> Self {
        Self {
            launch: Launch { mix: RockMix::Rock, diam_km: tune::ROCK_PRESETS[3].1, speed_kms: DEFAULT_LAUNCH_VELOCITY / 1000.0 },
            active: false,
            aim_at: None,
            hover: None,
            clicked: None,
            test_click: None,
            message: None,
            buttons: Vec::new(),
            rock_mass: None,
        }
    }
}

impl ThrowUi {
    /// Whether a short click is a throw (else it does what it always did).
    pub fn takes_click(&self) -> bool {
        self.active && self.hover.is_some()
    }

    /// Where the cursor aims: the test's point, else the window's cursor.
    pub fn cursor(&self, window_cursor: Option<Vec2>) -> Option<Vec2> {
        self.aim_at.or(window_cursor)
    }

    /// `throw click`'s press and release, if one waits: where (the aimed point) and how far apart (px). Dropped when the
    /// point is over the interface, as a real press there is (`hud::pointer_over_ui`).
    pub fn take_test_press(&mut self, ctx: &egui::Context, window_cursor: Option<Vec2>) -> Option<(Vec2, f32)> {
        let moved = self.test_click.take()?;
        let pos = self.cursor(window_cursor)?;
        (!over_interface(ctx, pos)).then_some((pos, moved))
    }

    /// The chosen rock's mass (kg), as the core makes it (`usim::rock`); worked out again only when the choice changes.
    pub fn rock_mass_kg(&mut self) -> f64 {
        let Launch { mix, diam_km, .. } = self.launch;
        match self.rock_mass {
            Some((m, d, kg)) if m == mix && d == diam_km => kg,
            _ => {
                let kg = se_core::usim::rock(diam_km * 500.0, mix, true, None).map_or(0.0, |b| b.mass.value);
                self.rock_mass = Some((mix, diam_km, kg));
                kg
            }
        }
    }

    /// Turns the aiming off (nothing is shown, a click does what it always did).
    pub fn rest(&mut self) {
        if self.active || self.hover.is_some() {
            self.active = false;
            self.hover = None;
        }
    }
}

/// Whether a window point is over a window or panel of the interface (not the overlay's background layer): the test
/// cursor's `hud::pointer_over_ui`.
pub(super) fn over_interface(ctx: &egui::Context, p: Vec2) -> bool {
    ctx.layer_id_at(egui::pos2(p.x, p.y)).is_some_and(|l| l.order != egui::Order::Background)
}

/// The panel, while [`ThrowUi::active`]: the rock, its size and speed, the target line, the running collisions with
/// their Reset buttons, whether physics is frozen, the last refusal.
pub(super) fn draw_panel(
    mut contexts: EguiContexts,
    mut state: ResMut<ThrowUi>,
    mut worlds: ResMut<ThrowWorlds>,
    mut overrides: ResMut<BodyOverrides>,
    sim: Res<SimTime>,
    real: Res<Time<Real>>,
    surface: Res<super::surface::SurfaceGpu>,
) -> Result {
    if !state.active {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let screen = ctx.content_rect();
    let right = ctx.memory(|m| m.area_rect(egui::Id::new("toolbar_filters"))).map_or(4.0, |r| screen.right() - r.left() + tune::PANEL_GAP);
    let id = egui::Id::new("throw_panel");
    let size = ctx.memory(|m| m.area_rect(id)).map_or(egui::vec2(tune::PANEL_WIDTH, 0.0), |r| r.size());
    let home = egui::Rect::from_min_size(egui::pos2(screen.right() - right - size.x, screen.top() + tune::PANEL_GAP), size);
    let Some(top) = yielded_top(ctx, id, home) else {
        state.buttons.clear();
        return Ok(());
    };
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(8.0);
    let now = real.elapsed_secs_f64();
    let mut buttons = Vec::new();
    let mut reset: Option<Option<ObjectRef>> = None;
    let state = &mut *state;
    egui::Area::new(id).anchor(egui::Align2::RIGHT_TOP, [-right, top - screen.top()]).show(ctx, |ui| {
        frame.show(ui, |ui| {
            ui.set_width(tune::PANEL_WIDTH - 16.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let mut button = |ui: &mut egui::Ui, b: egui::Button, label: &str| {
                let r = ui.add(b);
                buttons.push((label.to_string(), r.rect.center()));
                r.clicked()
            };
            ui.label(egui::RichText::new("THROW").strong());
            row(ui, "Rock", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, diam) in tune::ROCK_PRESETS {
                        let on = (state.launch.diam_km - diam).abs() < 1e-9;
                        if button(ui, egui::Button::selectable(on, name), name) {
                            state.launch.diam_km = diam;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    for mix in [RockMix::Rock, RockMix::Iron, RockMix::Ice] {
                        let name = capitalised(mix_name(mix));
                        if button(ui, egui::Button::selectable(state.launch.mix == mix, name.as_str()), &name) {
                            state.launch.mix = mix;
                        }
                    }
                });
            });
            // The Stars row (red dwarf, Sun, giant, white dwarf, neutron star, black hole) comes here with the stars (P7).
            row(ui, "Size", |ui| {
                ui.horizontal(|ui| {
                    let (lo, hi) = tune::SIZE_KM;
                    ui.add(egui::Slider::new(&mut state.launch.diam_km, lo..=hi).logarithmic(true).show_value(false));
                    ui.label(format!("{} km", thousands(state.launch.diam_km)));
                });
            });
            row(ui, "Speed", |ui| {
                ui.horizontal(|ui| {
                    let (lo, hi) = tune::SPEED_SLIDER_KMS;
                    let slider = egui::Slider::new(&mut state.launch.speed_kms, lo..=hi).logarithmic(true).show_value(false);
                    ui.add(slider.clamping(egui::SliderClamping::Never));
                    let typed = egui::DragValue::new(&mut state.launch.speed_kms).range(0.0..=tune::SPEED_TYPED_MAX_KMS).speed(0.1).max_decimals(1);
                    ui.add(typed.suffix(" km/s"));
                });
            });
            ui.separator();
            row(ui, "Target", |ui| target_lines(ui, state.hover.as_ref(), state.launch, &sim));
            ui.separator();
            ui.label(format!("Collisions ({} of {})", worlds.len(), tune::MAX_COLLISIONS));
            for c in worlds.iter_mut() {
                let (target, name, thrown, phase) = (c.target, c.name.clone(), c.thrown_total(), c.phase());
                let lag = lags(c.clock.lag_s(), sim.rate);
                let real_speed = c.stats.real_speed;
                ui.horizontal(|ui| {
                    // The button first, from the right; the words take what is left, cut short with an ellipsis.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, egui::Button::new("Reset"), &format!("Reset {name}")) {
                            reset = Some(Some(target));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(format!("{name}   {thrown} thrown, {}", phase.words())).truncate());
                        });
                    });
                });
                if lag {
                    ui.label(egui::RichText::new(format!("   lags: runs at {} s/s", thousands(real_speed))).weak());
                }
            }
            if !worlds.is_empty() {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, egui::Button::new("Reset all"), "Reset all") {
                            reset = Some(None);
                        }
                    });
                });
            }
            if let Some(line) = surface.panel_line() {
                ui.label(egui::RichText::new(line).weak());
            }
            if sim.paused || !(sim.rate > 0.0) {
                let why = if sim.paused { "paused" } else { "time runs backwards" };
                ui.label(egui::RichText::new(format!("physics is frozen ({why})")).color(egui::Color32::from_rgb(120, 180, 255)));
            }
            if let Some((m, _)) = state.message.as_ref().filter(|m| m.1 > now) {
                ui.label(egui::RichText::new(m).color(egui::Color32::from_rgb(255, 120, 90)));
            }
        });
    });
    state.buttons = buttons;
    if let Some(target) = reset {
        let names = worlds.reset(target, &mut overrides);
        info!("throw: reset (the panel): {} collisions ended: {}", names.len(), names.join(", "));
    }
    Ok(())
}

/// Where the panel's top goes so that it covers no window of the interface (the Settings window at 1280x720 sat under
/// it): its own place `home`, else just below the windows it would cover, if it fits there on the screen and covers no
/// other; `None` (not drawn this frame) when it does not. Windows are the other areas of egui's middle order last frame.
fn yielded_top(ctx: &egui::Context, panel: egui::Id, home: egui::Rect) -> Option<f32> {
    let windows: Vec<egui::Rect> = ctx.memory(|m| {
        let visible = m.areas().visible_layer_ids();
        visible.into_iter().filter(|l| l.order == egui::Order::Middle && l.id != panel).filter_map(|l| m.area_rect(l.id)).collect()
    });
    let Some(bottom) = windows.iter().filter(|w| w.intersects(home)).map(|w| w.bottom()).reduce(f32::max) else { return Some(home.top()) };
    let moved = home.translate(egui::vec2(0.0, bottom + tune::PANEL_GAP - home.top()));
    (moved.bottom() <= ctx.content_rect().bottom() && !windows.iter().any(|w| w.intersects(moved))).then_some(moved.top())
}

/// Whether a collision whose world is `lag_s` game seconds behind lags at the time speed `rate`: by more than
/// [`tune::LAG_REAL_S`] real seconds' worth (the clock catches a frame or two up by itself).
fn lags(lag_s: f64, rate: f64) -> bool {
    lag_s > 0.0 && lag_s > tune::LAG_REAL_S * rate.max(0.0)
}

/// A row of the panel: its label in a fixed column, then its content.
fn row(ui: &mut egui::Ui, label: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.add_sized([46.0, 18.0], egui::Label::new(label));
        ui.vertical(content);
    });
}

/// The target line: its name and distance, then where and when it lands (the spot under the landing point when it
/// arrives; in game time and at the time speed now), that it misses, that the target is a moving body and how fast it
/// closes in, or why the throw would be refused.
fn target_lines(ui: &mut egui::Ui, hover: Option<&Hover>, launch: Launch, sim: &SimTime) {
    let Some(h) = hover else {
        ui.label("point the cursor at a body");
        return;
    };
    name_and_distance(ui, &h.name, &distance(h.distance_m));
    let warn = egui::Color32::from_rgb(255, 120, 90);
    match (&h.plan, &h.outlook) {
        (Err(r), _) => {
            ui.label(egui::RichText::new(r.words(mix_name(launch.mix), &h.name)).color(warn));
        }
        (Ok(_), Some(Outlook::Path { path, arrival })) => match path.end {
            End::Lands { time_s, .. } => {
                ui.label(format!("lands {}in {}", arrival.map_or(String::new(), |(lat, lon)| format!("at {} ", lat_lon_words(lat, lon))), duration(time_s)));
                ui.label(format!("(at this time speed: {})", at_speed(time_s, sim)));
            }
            End::Misses { closest, .. } => {
                ui.label(egui::RichText::new(format!("misses: passes {} from its centre", distance(closest.length()))).color(warn));
            }
        },
        (Ok(_), Some(Outlook::Moving { closing_ms, .. })) => {
            ui.label("a moving body: no landing to preview");
            ui.label(closing_words(*closing_ms));
        }
        (Ok(_), None) => {}
    }
}

/// "NAME, DISTANCE away" on one line, the name cut short with an ellipsis when the line would not fit, never the distance.
fn name_and_distance(ui: &mut egui::Ui, name: &str, distance: &str) {
    let rest = format!(", {distance} away");
    let rest_width = egui::WidgetText::from(rest.as_str()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let width = (ui.available_width() - rest_width).max(20.0);
        ui.scope(|ui| {
            ui.set_max_width(width);
            ui.add(egui::Label::new(name).truncate());
        });
        ui.label(rest);
    });
}

/// A latitude and longitude (degrees) as the panel writes them: "12.3 N 45.6 E".
pub(super) fn lat_lon_words(lat: f64, lon: f64) -> String {
    format!("{:.1} {} {:.1} {}", lat.abs(), if lat < 0.0 { 'S' } else { 'N' }, lon.abs(), if lon < 0.0 { 'W' } else { 'E' })
}

/// How fast a moving body closes on the camera, in words.
fn closing_words(closing_ms: f64) -> String {
    let kms = closing_ms.abs() / 1000.0;
    if closing_ms < 0.0 { format!("moving away at {kms:.2} km/s") } else { format!("closing at {kms:.2} km/s") }
}

/// A game-time span as it passes at the time speed now, in real time.
pub(super) fn at_speed(time_s: f64, sim: &SimTime) -> String {
    if sim.paused || !(sim.rate > 0.0) { "frozen".to_string() } else { duration(time_s / sim.rate) }
}

/// A distance as the panel writes it: whole km with thousands separators, AU past a tenth of one.
pub(super) fn distance(m: f64) -> String {
    if m >= 0.1 * se_core::units::METERS_PER_AU { se_core::units::format_distance(m) } else { format!("{} km", thousands(m / 1000.0)) }
}

/// A number rounded with thousands separators (one decimal under 10).
pub(super) fn thousands(x: f64) -> String {
    if !x.is_finite() {
        return format!("{x}");
    }
    if x.abs() < 10.0 {
        return format!("{x:.1}");
    }
    let digits = format!("{:.0}", x.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if x < 0.0 { format!("-{out}") } else { out }
}

/// A span of seconds in words: "42 s", "12 min 5 s", "1 h 38 min", "3 d 4 h", "2.5 years".
pub(super) fn duration(s: f64) -> String {
    if !s.is_finite() || s < 0.0 {
        return "never".to_string();
    }
    let whole = s.round() as u64;
    let (m, h, d) = (60, 3600, 86_400);
    match whole {
        _ if s < 60.0 => format!("{s:.0} s"),
        _ if whole < h => format!("{} min {} s", whole / m, whole % m),
        _ if whole < d => format!("{} h {} min", whole / h, whole % h / m),
        _ if s < 365.25 * 86_400.0 => format!("{} d {} h", whole / d, whole % d / h),
        _ => format!("{:.1} years", s / (365.25 * 86_400.0)),
    }
}

pub(super) fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// The panel's state in one line for `throw state`: open or not, the choices, the hover, the buttons' centres.
pub(super) fn state_line(state: &ThrowUi, open: bool, sim: &SimTime) -> String {
    let l = state.launch;
    let mut s = format!(
        "panel {}{}; choices: {} {} km at {} km/s",
        if open { "open" } else { "closed" },
        if state.active { ", aiming" } else { "" },
        mix_name(l.mix),
        l.diam_km,
        l.speed_kms
    );
    if let Some(p) = state.aim_at {
        s += &format!("; aim at ({}, {})", p.x, p.y);
    }
    match &state.hover {
        None => s += "; hover: none",
        Some(h) => {
            s += &format!("; hover: {}", h.name);
            if let Some((lat, lon)) = h.lat_lon {
                s += &format!(" at {lat:.4} {lon:.4}");
            }
            s += &format!(", {:.1} km from its centre", h.distance_m / 1000.0);
            if let Ok(p) = &h.plan {
                s += &format!(", the throw starts {:.3} km from it", p.start.length() / 1000.0);
            }
            match (&h.plan, &h.outlook) {
                (Err(r), _) => s += &format!(", refused: {}", r.words(mix_name(l.mix), &h.name)),
                (Ok(_), Some(Outlook::Path { path, arrival })) => match path.end {
                    End::Lands { contact, surface, time_s } => {
                        let (now_lat, now_lon) = h.lat_lon_of(surface);
                        s += &format!(
                            ", lands in {time_s:.1} s ({}; at this time speed {}), first contact {:.1} km from the centre at ({:.1}, {:.1}, {:.1}) km, under it now {now_lat:.4} {now_lon:.4}",
                            duration(time_s),
                            at_speed(time_s, sim),
                            contact.length() / 1000.0,
                            contact.x / 1000.0,
                            contact.y / 1000.0,
                            contact.z / 1000.0,
                        );
                        if let Some((lat, lon)) = arrival {
                            s += &format!(", at arrival {lat:.4} {lon:.4} ({})", lat_lon_words(*lat, *lon));
                        }
                    }
                    End::Misses { closest, time_s } => s += &format!(", misses: closest {:.1} km from the centre after {time_s:.1} s", closest.length() / 1000.0),
                },
                (Ok(_), Some(Outlook::Moving { closing_ms, .. })) => s += &format!(", a moving body, no landing claim: {}", closing_words(*closing_ms)),
                (Ok(_), None) => {}
            }
        }
    }
    if let Some((m, _)) = &state.message {
        s += &format!("; message: {m}");
    }
    let buttons: Vec<String> = state.buttons.iter().map(|(n, p)| format!("{n} ({:.0}, {:.0})", p.x, p.y)).collect();
    s + &format!("; buttons: {}", buttons.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_numbers() {
        assert_eq!(thousands(61_234.4), "61,234");
        assert_eq!(thousands(3474.8), "3,475");
        assert_eq!(thousands(999.0), "999");
        assert_eq!(thousands(1_234_567.0), "1,234,567");
        assert_eq!(thousands(2.25), "2.2");
        assert_eq!(duration(42.4), "42 s");
        assert_eq!(duration(4327.4), "1 h 12 min");
        assert_eq!(duration(725.0), "12 min 5 s");
        assert_eq!(duration(3.0 * 86_400.0 + 4.0 * 3600.0), "3 d 4 h");
        assert_eq!(duration(f64::INFINITY), "never");
        assert_eq!(capitalised("rock"), "Rock");
        assert_eq!(lat_lon_words(12.34, 45.6), "12.3 N 45.6 E");
        assert_eq!(lat_lon_words(-0.05, -28.7), "0.1 S 28.7 W");
        assert_eq!(closing_words(-1.0e5), "moving away at 100.00 km/s");
        assert_eq!(closing_words(2500.0), "closing at 2.50 km/s");
    }

    /// A world a frame behind is not lagging; one half a real second's worth behind or more is, at any speed.
    #[test]
    fn when_a_collision_lags() {
        assert!(!lags(0.0, 1.0e6));
        assert!(!lags(1.0e4, 1.0e6), "a hundredth of a second at 1,000,000x");
        assert!(lags(6.0e5, 1.0e6));
        assert!(lags(1.0, 0.0), "behind while frozen");
        assert!(!lags(-0.002, 1.0e7));
    }
}
