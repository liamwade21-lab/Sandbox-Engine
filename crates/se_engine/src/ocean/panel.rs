//! Readouts for the selected world's ocean. Only the Wiki's Ocean tab
//! requests a forecast. No history, orbit work or UI allocation during play.
use super::*;
use crate::i18n::I18n;
use crate::throw::BodyOverrides;
use bevy_egui::egui::{self, Align2, Color32, FontId, Stroke, Ui, pos2};
use tides::{Forecast, INTERVALS};

pub(crate) type Worlds<'w, 's> = Query<'w, 's, (&'static SystemBody, Option<&'static Terrain>)>;

pub(crate) struct Panel {
    pub visible: bool,
    hours: u32,
    forecast: Option<Forecast>,
}

impl Default for Panel {
    fn default() -> Self { Self { visible: false, hours: 24, forecast: None } }
}

fn name(formula: &str) -> &str {
    match formula {
        "H2" => "Hydrogen", "He" => "Helium", "Ne" => "Neon", "Ar" => "Argon",
        "Kr" => "Krypton", "Xe" => "Xenon", "O2" => "Oxygen", "N2" => "Nitrogen",
        "NH3" => "Ammonia", "H2O" => "Water", "CO" => "Carbon monoxide",
        "CO2" => "Carbon dioxide", "SO2" => "Sulfur dioxide", "Cl2" => "Chlorine",
        "H2S" => "Hydrogen sulfide", "CH4" => "Methane", "C2H2" => "Acetylene",
        "C2H4" => "Ethylene", "C2H6" => "Ethane", "C3H8" => "Propane",
        "C8H18" => "Octane", other => other,
    }
}

fn row(ui: &mut Ui, i18n: &I18n, label: &str, value: String) {
    ui.label(i18n.tr(label));
    ui.colored_label(ui.visuals().hyperlink_color, value);
    ui.end_row();
}

fn speed(compass: Basis, v: DVec3) -> String {
    let xy = compass.project(v);
    if xy.length() < 0.005 { return "0.00 m/s".into(); }
    if compass.up.y.abs() > 0.999999999 {
        return format!("{:.2} m/s", xy.length());
    }
    let bearing = xy.x.atan2(xy.y).to_degrees().round().rem_euclid(360.);
    format!("{:.2} m/s   {bearing:03.0}°", xy.length())
}

fn composition(ui: &mut Ui, i18n: &I18n, parts: &[(&str, f32)], l: Liquid) {
    let summary = parts.iter().take(3).filter(|(_, w)| *w >= 0.001)
        .map(|(formula, w)| format!("{} {:.1}%", i18n.tr(name(formula)), w * 100.))
        .collect::<Vec<_>>().join("    ");
    ui.colored_label(ui.visuals().hyperlink_color, summary)
        .on_hover_text(i18n.tr("Solvent mass, excluding dissolved salts and suspended minerals."));
    egui::CollapsingHeader::new(i18n.tr("Liquid properties")).show(ui, |ui| {
        egui::Grid::new("solvents").min_col_width(144.).show(ui, |ui| {
            for &(formula, w) in parts {
                let percent = if w < 0.0001 { "<0.01%".to_owned() } else { format!("{:.2}%", w * 100.) };
                row(ui, i18n, name(formula), format!("{percent}    {formula}"));
            }
            if l.water > 0. {
                row(ui, i18n, "Salt in brine", format!("{:.2} g/kg", l.salinity * 1000.));
            }
            row(ui, i18n, "Freezing point", format!("{:.2} K", l.freeze_k));
            row(ui, i18n, "Boiling point", format!("{:.2} K", l.boil_k));
            row(ui, i18n, "Viscosity", format!("{:.3} mPa s", l.viscosity_pa_s * 1000.));
            row(ui, i18n, "Surface tension", format!("{:.2} mN/m", l.tension_n_m * 1000.));
            row(ui, i18n, "Speed of sound", format!("{:.0} m/s", l.sound_m_s));
            row(ui, i18n, "Refractive index", format!("{:.4}", l.ior));
            row(ui, i18n, "Ice cover", format!("{:.1}%", l.ice * 100.));
            row(ui, i18n, "Surface pressure", format!("{:.2} kPa", l.pressure_pa * 0.001));
        });
    });
}

fn water_readings(ui: &mut Ui, i18n: &I18n, sea: &State, sample: Option<Sample>) {
    let compass = Basis::new(sea.basis.origin);
    egui::Grid::new("local sea").min_col_width(160.).show(ui, |ui| {
        if let Some(s) = sample {
            row(ui, i18n, "Water column", format!("{:.2} m", s.column_m));
            if s.depth_m > 0. {
                row(ui, i18n, "Depth below surface", format!("{:.2} m", s.depth_m));
                row(ui, i18n, "Pressure at camera", format!("{:.2} kPa", 0.001 * s.pressure_pa));
            } else {
                row(ui, i18n, "Above waves", format!("{:.2} m", -s.depth_m));
            }
        } else {
            row(ui, i18n, "Water below camera", i18n.tr("No sample").into());
        }
        row(ui, i18n, "Significant wave height", format!("{:.2} m", sea.waves.hs));
        row(ui, i18n, "Surface current", speed(compass, sea.current));
        row(ui, i18n, "Wind", speed(compass, sea.wind));
    });
}

fn tide_text(m: f64) -> String {
    if m.abs() < 0.0005 { return "0 m".into(); }
    if m.abs() < 0.1 { format!("{:+.1} cm", m * 100.) } else { format!("{m:+.2} m") }
}

// The graph shows change in the equilibrium datum. Troughs can be well
// above zero under a close companion, so label absolute extrema as well.
fn plot(ui: &mut Ui, i18n: &I18n, track: &Forecast, up: DVec3) {
    let z = track.series.iter().map(|t| t.level(up)).collect::<Vec<_>>();
    let (mut low, mut high) = (0, 0);
    for i in 1..z.len() {
        if z[i] > z[high] { high = i; }
        if z[i] < z[low] { low = i; }
    }
    let span = (z[high] - z[low]).max(0.02);
    let pivot = (z[high] + z[low]) * 0.5;
    let (box_rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(220.), 98.), egui::Sense::hover());
    let plot = ui.painter_at(box_rect);
    let fill = Color32::from_rgb(10, 26, 41);
    let grid = Color32::from_rgb(36, 63, 81);
    let curve = Color32::from_rgb(106, 220, 236);
    let label = Color32::from_rgb(190, 212, 227);
    let font = FontId::proportional(11.);
    plot.rect_filled(box_rect, 4., fill);
    let start = box_rect.left() + 63.;
    let end = box_rect.right() - 14.;
    let width = end - start;
    let top = box_rect.top() + 10.;
    let bottom = box_rect.bottom() - 23.;
    let mid = (top + bottom) * 0.5;
    let y = |metres: f64| mid - ((metres - pivot) / span) as f32 * (bottom - top);
    let xy = |i: usize| pos2(start + width * i as f32 / INTERVALS as f32, y(z[i]));
    for height in [pivot + span * 0.5, pivot - span * 0.5] {
        let py = y(height);
        plot.line_segment([pos2(start, py), pos2(end, py)], Stroke::new(1., grid));
        plot.text(pos2(start - 8., py), Align2::RIGHT_CENTER, tide_text(height), font.clone(), label);
    }
    if (top..=bottom).contains(&y(0.)) {
        plot.line_segment([pos2(start, y(0.)), pos2(end, y(0.))],
            Stroke::new(1., Color32::from_rgb(74, 104, 127)));
    }
    let ticks = if track.hours == 6 { 3 } else { 4 };
    for i in 0..=ticks {
        let px = start + i as f32 * width / ticks as f32;
        plot.line_segment([pos2(px, top), pos2(px, bottom)], Stroke::new(1., grid));
        let time = if i == 0 { i18n.tr("Now").to_owned() } else { format!("+{}h", track.hours * i / ticks) };
        let anchor = if i == ticks { Align2::RIGHT_CENTER } else { Align2::CENTER_CENTER };
        plot.text(pos2(px, bottom + 12.), anchor, time, font.clone(), label);
    }
    // A single strip shades the area down to the bottom of the chart.
    let mut area = egui::Mesh::default();
    for i in 0..=INTERVALS {
        let pt = xy(i);
        area.colored_vertex(pt, Color32::from_rgba_unmultiplied(38, 169, 204, 84));
        area.colored_vertex(pos2(pt.x, bottom), Color32::TRANSPARENT);
        if i > 0 {
            let j = 2 * i as u32;
            area.add_triangle(j - 2, j - 1, j);
            area.add_triangle(j, j - 1, j + 1);
        }
    }
    plot.add(egui::Shape::mesh(area));
    plot.add(egui::Shape::line((0..=INTERVALS).map(xy).collect(), Stroke::new(1.8, curve)));
    plot.circle_filled(xy(0), 3., Color32::WHITE);
    if let Some(pos) = response.hover_pos() {
        let u = ((pos.x - start) / width).clamp(0., 1.);
        let i = (u * INTERVALS as f32).round() as usize;
        let t = (i as f64 * track.hours as f64 * 60. / INTERVALS as f64).round() as u32;
        let pt = xy(i);
        plot.line_segment([pos2(pt.x, top), pos2(pt.x, bottom)], Stroke::new(1., label));
        plot.circle_filled(pt, 3.5, Color32::WHITE);
        response.on_hover_text(format!("+{} h {:02} min    {}", t / 60, t % 60, tide_text(z[i])));
    }
}

impl Panel {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        &mut self, ui: &mut Ui, i18n: &I18n, selection: ObjectRef, camera: &FlyCamera,
        data: &Res<SeData>, worlds: &Worlds, overrides: &BodyOverrides,
    ) -> bool {
        let Some((body, Some(terrain))) = worlds.iter().find(|(b, _)| b.obj == selection && !b.gone)
        else { return false };
        let Some(base) = terrain.liquid.filter(|_| terrain.has_ocean) else { return false };
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.visible, false, i18n.tr("Overview"));
            ui.selectable_value(&mut self.visible, true, i18n.tr("Ocean"));
        });
        if !self.visible { return false; }
        let active = terrain.sea.as_deref();
        let l = active.map_or(base, |s| s.liquid);
        let cat = &data.catalog;
        let gravity = active.map_or(terrain.gravity, |s| s.gravity);
        ui.heading(cat.display_name(selection));
        let reference = if active.is_some() { "Local" } else { "Mean" };
        ui.label(format!("{} {:.1} K      {:.1} kg/m³      {:.2} m/s²",
            i18n.tr(reference), l.temperature_k, l.density_kg_m3, gravity))
            .on_hover_text(format!("{} {:.1} K", i18n.tr("Climate mean"), base.temperature_k));
        egui::ScrollArea::vertical().id_salt("ocean readings").max_height(414.).show(ui, |ui| {
            composition(ui, i18n, &terrain.solvents, l);
            let Some(sea) = active else {
                ui.label(i18n.tr("Fly closer to read the local sea conditions."));
                return;
            };
            ui.separator();
            let compass = sea.basis.up;
            let now = sea.tide.level(compass);
            ui.horizontal(|ui| {
                ui.strong(i18n.tr("Tide"));
                ui.colored_label(ui.visuals().hyperlink_color, tide_text(now));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for hours in [72, 24, 6] {
                        ui.selectable_value(&mut self.hours, hours, format!("{hours} h"));
                    }
                });
            });
            if overrides.is_empty() && !body.runtime && sea.tide.sources > 0 {
                // Reuse the tensors for a small fraction of one plot interval.
                // On time jumps, also refresh the positions after rewinding.
                if data.is_changed() || self.forecast.as_ref().is_none_or(|f| {
                    f.body != selection || f.hours != self.hours ||
                        (f.start - sea.jd).abs() * 86400. > self.hours as f64 * 0.25
                }) {
                    let f = Forecast::new(body, sea, cat, worlds.iter().map(|(b, _)| b), self.hours);
                    if std::env::var("SE_OCEAN_TRACE").as_deref() == Ok("1") {
                        let v = |i: usize| f.series[i * INTERVALS / 4].level(compass);
                        info!("ocean chart: seed {} hours {} jd {:.9} live {:.6} samples {:.6} {:.6} {:.6} {:.6} {:.6} liquid {:?}",
                            l.seed, f.hours, f.start, now, v(0), v(1), v(2), v(3), v(4), terrain.solvents);
                    }
                    self.forecast = Some(f);
                }
                if let Some(f) = &self.forecast { plot(ui, i18n, f, compass); }
            } else {
                self.forecast = None;
                ui.label(i18n.tr(if sea.tide.sources == 0 { "No measurable tide." } else {
                    "Forecast unavailable while orbits are being simulated directly."
                }));
            }
            ui.separator();
            let point = bound_point(camera, body, None);
            water_readings(ui, i18n, sea, sample(body, terrain, point));
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compass_bearings_follow_the_flow() {
        let compass = Basis::new(DVec3::X);
        assert_eq!(speed(compass, DVec3::ZERO), "0.00 m/s");
        assert_eq!(speed(compass, DVec3::Y), "1.00 m/s   000°");
        assert_eq!(speed(compass, DVec3::NEG_Z * 7.25), "7.25 m/s   090°");
        assert_eq!(speed(compass, DVec3::Z), "1.00 m/s   270°");
        assert_eq!(speed(Basis::new(DVec3::Y), DVec3::X), "1.00 m/s");
    }

    #[test]
    fn a_small_tide_retains_its_direction_and_units() {
        assert_eq!(tide_text(0.04), "+4.0 cm");
        assert_eq!(tide_text(-0.06), "-6.0 cm");
        assert_eq!(tide_text(0.721), "+0.72 m");
        assert_eq!(tide_text(-0.00001), "0 m");
    }
}
