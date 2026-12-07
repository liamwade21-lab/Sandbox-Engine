//! The Throw panel (the spec's "The button and the panel"): [`ThrowUi`], the panel's choices, what the cursor is on and
//! the path preview of a throw at it, and the egui drawing of the panel, docked to the right edge (left of the filters
//! toolbar). `hud.rs` holds its toolbar button (`HudState::show_throw`); `click.rs` works out the hover every frame and
//! throws on a click. The choices last for the play session (nothing is saved).

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use se_core::catalog::ObjectRef;
use se_core::upos::UPos;
use se_core::usim::rng::NRandom;
use se_core::usim::{RockMix, launch::DEFAULT_LAUNCH_VELOCITY};

use super::launch::{self, Launch, Pick, Planned, Refusal, Spot};
use super::preview::{End, Outlook};
use super::worlds::{Make, ThrowWorlds, mix_name};
use super::{BodyOverrides, tune};
use crate::universe::SimTime;

/// What the cursor is on while the panel is open, and a throw at it as it would go now.
#[derive(Clone, Debug)]
pub struct Hover {
    /// The target a throw goes to (for a thrown body, the target of its collision).
    pub obj: ObjectRef,
    pub name: String,
    /// The name of the collision's target (`obj`'s): the same as `name` for a catalog body.
    pub collision: String,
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
    /// The radius of the body thrown, as its throw would make it (m; 0 when it cannot be made).
    pub radius_m: f64,
    /// The throw as it would go (from that centre, relative to it), or why it is refused (it cannot be made, too close,
    /// crowded): a click throws exactly this, or nothing.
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
    /// The chosen body's radius and mass as it would be made (`launch::made_size`), kept with what it is for: the body
    /// and the stream its throw would draw from.
    made: Option<(Make, NRandom, Result<(f64, f64), String>)>,
}

impl Default for ThrowUi {
    fn default() -> Self {
        Self {
            launch: Launch { pick: Pick::Rock(RockMix::Rock), size: tune::ROCK_PRESETS[3].1, speed_kms: DEFAULT_LAUNCH_VELOCITY / 1000.0 },
            active: false,
            aim_at: None,
            hover: None,
            clicked: None,
            test_click: None,
            message: None,
            buttons: Vec::new(),
            made: None,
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

    /// The chosen body's radius (m) and mass (kg) thrown at a target whose thread stream is `thread`, as the throw would
    /// make it (`launch::made_size`); worked out again only when the choice or the stream changes (a rock's never
    /// depends on the stream). `Err`: it cannot be made, and why.
    pub fn made_size(&mut self, thread: NRandom) -> Result<(f64, f64), String> {
        let make = self.launch.make();
        let thread = if matches!(make, Make::Rock(..)) { NRandom::new(0) } else { thread };
        match &self.made {
            Some((m, t, made)) if *m == make && *t == thread => made.clone(),
            _ => {
                let made = launch::made_size(make, thread);
                self.made = Some((make, thread, made.clone()));
                made
            }
        }
    }

    /// Picks a kind of body; a size outside its range, or one in the other row's unit (a star's solar masses for a rock's
    /// km, or the other way), becomes its preset (a rock's Moon, a star kind's own).
    fn pick(&mut self, pick: Pick) {
        let (lo, hi) = pick.size_range();
        let same_unit = matches!((self.launch.pick, pick), (Pick::Rock(_), Pick::Rock(_)) | (Pick::Star(_), Pick::Star(_)));
        if !same_unit || !(lo..=hi).contains(&self.launch.size) {
            self.launch.size = match pick {
                Pick::Rock(_) => tune::ROCK_PRESETS[3].1,
                Pick::Star(kind) => tune::STAR_PRESETS.iter().find(|p| p.1 == kind).map_or(lo, |p| p.2),
            };
        }
        self.launch.pick = pick;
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
            ui.label(egui::RichText::new("UNIVERSE SANDBOX").strong());
            let same = |a: f64, b: f64| (a - b).abs() < 1e-9;
            row(ui, "Rock", |ui| {
                let mix = match state.launch.pick {
                    Pick::Rock(m) => Some(m),
                    Pick::Star(_) => None,
                };
                ui.horizontal_wrapped(|ui| {
                    for (name, diam) in tune::ROCK_PRESETS {
                        if button(ui, egui::Button::selectable(mix.is_some() && same(state.launch.size, diam), name), name) {
                            state.pick(Pick::Rock(mix.unwrap_or(RockMix::Rock)));
                            state.launch.size = diam;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    for m in [RockMix::Rock, RockMix::Iron, RockMix::Ice] {
                        let name = capitalised(mix_name(m));
                        if button(ui, egui::Button::selectable(mix == Some(m), name.as_str()), &name) {
                            state.pick(Pick::Rock(m));
                        }
                    }
                });
            });
            row(ui, "Stars", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, kind, mass) in tune::STAR_PRESETS {
                        let on = state.launch.pick == Pick::Star(kind) && same(state.launch.size, mass);
                        if button(ui, egui::Button::selectable(on, name), name) {
                            state.pick(Pick::Star(kind));
                            state.launch.size = mass;
                        }
                    }
                });
            });
            row(ui, "Size", |ui| {
                let words = state.launch.size_words();
                let (lo, hi) = state.launch.pick.size_range();
                slider_row(ui, &mut state.launch.size, lo..=hi, egui::SliderClamping::Always, |ui, _| {
                    ui.add(egui::Label::new(words).wrap());
                });
            });
            row(ui, "Speed", |ui| {
                let (lo, hi) = tune::SPEED_SLIDER_KMS;
                slider_row(ui, &mut state.launch.speed_kms, lo..=hi, egui::SliderClamping::Never, |ui, speed| {
                    let typed = egui::DragValue::new(speed).range(0.0..=tune::SPEED_TYPED_MAX_KMS).speed(0.1).max_decimals(1);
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
                    ui.label(format!("   lags: runs at x{}", thousands(real_speed)));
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
                ui.label(line);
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

/// A logarithmic slider of `value` over `range` with what goes beside it (`trailing`: the size in words, the typed speed)
/// on the right, wrapped to leave the slider at least [`tune::PANEL_SLIDER_MIN_PX`], and the slider filling the rest: so
/// the row is the panel's width whatever is beside it, and the panel keeps one width for a rock and a star (the review:
/// a star's "solar masses" widened it by 19 px and moved the buttons under the cursor).
fn slider_row(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    clamping: egui::SliderClamping,
    trailing: impl FnOnce(&mut egui::Ui, &mut f64),
) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let room = ui.available_width() - tune::PANEL_SLIDER_MIN_PX - ui.spacing().item_spacing.x;
            ui.scope(|ui| {
                ui.set_max_width(room);
                trailing(ui, value);
            });
            ui.spacing_mut().slider_width = ui.available_width().max(tune::PANEL_SLIDER_MIN_PX);
            ui.add(egui::Slider::new(value, range).logarithmic(true).show_value(false).clamping(clamping));
        });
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
            ui.label(egui::RichText::new(r.words(launch.pick.name(), &h.name, &h.collision)).color(warn));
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

/// A mass in solar masses as the panel writes it: two decimals at most (one at least) under 100, so the star slider's
/// top, 10.99, does not read 11; whole numbers with thousands separators above.
pub(super) fn significant(x: f64) -> String {
    if !(x.abs() < 100.0) {
        return thousands(x);
    }
    let s = format!("{x:.2}");
    let s = s.trim_end_matches('0');
    if s.ends_with('.') { format!("{s}0") } else { s.to_string() }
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
        "panel {}{}; choices: {} of {} ({}) at {} km/s",
        if open { "open" } else { "closed" },
        if state.active { ", aiming" } else { "" },
        l.pick.name(),
        l.size_words(),
        l.size,
        l.speed_kms
    );
    if let Some((_, _, made)) = &state.made {
        s += &match made {
            Ok((r, m)) => format!(" (made: radius {:.3} km, {m:.6e} kg)", r / 1000.0),
            Err(e) => format!(" (cannot be made: {e})"),
        };
    }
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
                (Err(r), _) => s += &format!(", refused: {}", r.words(l.pick.name(), &h.name, &h.collision)),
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
        assert_eq!(significant(0.08), "0.08");
        assert_eq!(significant(1.0), "1.0");
        assert_eq!(significant(1.35), "1.35");
        assert_eq!(significant(10.99), "10.99");
        assert_eq!(significant(1.0e9), "1,000,000,000");
    }

    /// The Stars row's presets and the Size slider's ends: each makes what it says (its kind and mass, inside the core's
    /// own ranges), and picking another kind keeps a size in its range or takes its preset.
    #[test]
    fn the_star_presets_and_the_sliders_ends_make_what_they_say() {
        use se_core::usim::{StarKind, rng::NRandom};
        let thread = NRandom::new(se_core::usim::create::seed_from_name("Earth"));
        let mut ui = ThrowUi::default();
        for (name, kind, mass) in tune::STAR_PRESETS {
            ui.pick(Pick::Star(kind));
            ui.launch.size = mass;
            let (r, m) = ui.made_size(thread).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!((m / (mass * tune::US_SOLAR_MASS_KG) - 1.0).abs() < 0.02, "{name}: {m} kg");
            assert!(r > 0.0, "{name}");
            let (lo, hi) = Pick::Star(kind).size_range();
            for end in [lo, hi] {
                ui.launch.size = end;
                ui.made_size(thread).unwrap_or_else(|e| panic!("{name} at {end}: {e}"));
            }
        }
        // Back to a rock: the black hole's 1e9 solar masses is no diameter, so it takes the Moon's.
        ui.pick(Pick::Rock(RockMix::Iron));
        assert_eq!(ui.launch.size, tune::ROCK_PRESETS[3].1);
        // A white dwarf from a 1 solar mass star keeps its 1.0.
        ui.pick(Pick::Star(StarKind::Star));
        ui.launch.size = 1.0;
        ui.pick(Pick::Star(StarKind::WhiteDwarf));
        assert_eq!(ui.launch.size, 1.0);
        // The review's 5 solar mass star picked as Rock: no 5 km rock, the Rock row's preset (5 is a diameter in range).
        ui.pick(Pick::Star(StarKind::Star));
        ui.launch.size = 5.0;
        ui.pick(Pick::Rock(RockMix::Ice));
        assert_eq!(ui.launch.size, tune::ROCK_PRESETS[3].1);
        // Iron from ice keeps its size; a star from a rock takes the star preset, not the diameter as solar masses.
        ui.launch.size = 5.0;
        ui.pick(Pick::Rock(RockMix::Iron));
        assert_eq!(ui.launch.size, 5.0);
        ui.pick(Pick::Star(StarKind::Star));
        assert_eq!(ui.launch.size, tune::STAR_PRESETS.iter().find(|p| p.1 == StarKind::Star).unwrap().2);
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
