//! The mod's test commands (`--run "sw ..."`): the ship's own here, each area's (`parts`, `lights`, `chair`, `sound`, `ui`)
//! reached from here. Game code is in the files beside this one; nothing here runs unless a test asks.

use super::*;

/// `sw spawn|remove|restock|state|pose ...`: test commands (`--run "sw ..."`).
pub fn dev_command(world: &mut World, arg: &str) {
    if !world.contains_resource::<seat::Seat>() {
        warn!("sw: the sandbox is off (SE_SANDBOX=0): the Sidewinder mod plays in it");
        return;
    }
    let verb = arg.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let req = match verb.as_str() {
        "spawn" => Some(ShipRequest::Spawn),
        "remove" => Some(ShipRequest::Remove),
        "restock" => Some(ShipRequest::Restock),
        "board" => {
            let id = world.resource::<ModRegistry>().mods.iter().find(|m| m.code == CODE).map(|m| m.id.clone());
            if let (Some(id), true) = (id, world.resource::<Sidewinder>().parked.is_some()) {
                let reg = world.remove_resource::<ModRegistry>().unwrap();
                world.resource_mut::<ModControl>().board(&reg, &id);
                world.insert_resource(reg);
                let (keys, buttons) = (world.resource::<ButtonInput<KeyCode>>().clone(), world.resource::<ButtonInput<MouseButton>>().clone());
                let seat = seat::Seat::boarded(&mut world.resource_mut::<crate::universe::SimTime>(), &keys, &buttons);
                *world.resource_mut::<seat::Seat>() = seat;
                let vel = world.resource::<Sidewinder>().parked.as_ref().map_or(DVec3::ZERO, |p| p.velocity(world.resource::<Sandbox>().world.as_ref()));
                let fresh = world.resource::<pilot::Pilot>().boarding(vel);
                *world.resource_mut::<pilot::Pilot>() = fresh;
                info!("sidewinder: boarded (a test)");
            } else {
                warn!("sw board: no ship parked");
            }
            None
        }
        "leave" => {
            world.resource_mut::<seat::Seat>().request_leave();
            None
        }
        // `sw look YAW PITCH` (degrees, yaw to the left, pitch up): the head turned so, for pictures; `sw look off` gives it back.
        // Anything else changes nothing and says how to use it.
        "look" => {
            let words: Vec<&str> = arg.split_whitespace().skip(1).collect();
            let nums: Option<Vec<f32>> = words.iter().map(|w| w.parse().ok()).collect();
            let look = match (&words[..], nums.as_deref()) {
                // (A turn that isn't finite is refused here, before anything is logged: the seat's own rule.)
                (_, Some(&[yaw, pitch])) => seat::test_turn(Vec2::new(yaw.to_radians(), pitch.to_radians())).map(Some),
                (&[w], _) if w.eq_ignore_ascii_case("off") => Some(None),
                _ => None,
            };
            match look {
                Some(look) => {
                    info!("sidewinder: the head {}", look.map_or("is the pilot's again".to_string(), |l| format!("turned {:.2} {:.2} degrees (a test)", l.x.to_degrees(), l.y.to_degrees())));
                    world.resource_mut::<seat::Seat>().test_look = look;
                }
                None => warn!("sw look: use `sw look YAW PITCH` (finite degrees, yaw to the left, pitch up) or `sw look off`; got `{}`", words.join(" ")),
            }
            None
        }
        "pip" => {
            let word = arg.split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase();
            let mut pl = world.resource_mut::<pilot::Pilot>();
            match word.as_str() {
                "eng" => pl.dist.increase(elite_sim::power::ENG),
                "sys" => pl.dist.increase(elite_sim::power::SYS),
                "wep" => pl.dist.increase(elite_sim::power::WEP),
                _ => pl.dist.reset(),
            }
            None
        }
        "boost" => {
            world.resource_mut::<pilot::Pilot>().dev_boost = true;
            None
        }
        // `sw hardpoints`, `sw fire SECS`: the hardpoints' toggle and the trigger held.
        "jump" => {
            world.resource_mut::<pilot::Pilot>().dev_jump = true;
            None
        }
        // `sw put NAME ALT_KM`: the ship over a body of this system, level, in thruster flight (a test's placing).
        "put" => {
            let words: Vec<&str> = arg.split_whitespace().skip(1).collect();
            let (name, alt) = match words.split_last() {
                Some((a, rest)) if a.parse::<f64>().is_ok() => (rest.join(" "), a.parse::<f64>().unwrap_or(1.0) * 1000.0),
                _ => (words.join(" "), 1000.0),
            };
            let found = world.resource::<crate::data::SeData>().catalog.find(&name);
            if found.is_none() {
                info!("sidewinder: no body named {name:?}");
            }
            world.resource_mut::<pilot::Pilot>().dev_put = found.map(|f| (f, alt));
            None
        }
        // `sw trace FILE|off`: a row a tick of the flight in the measured traces' columns.
        "trace" => {
            // (The rest of the line is the path: it may hold spaces, as the project's folder does.)
            let path = arg.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
            let path = if path.is_empty() { "off".to_string() } else { path };
            let mut pl = world.resource_mut::<pilot::Pilot>();
            pl.trace = if path == "off" {
                None
            } else {
                match std::fs::File::create(&path) {
                    Ok(f) => {
                        use std::io::Write;
                        let mut w = std::io::BufWriter::new(f);
                        let _ = writeln!(w, "t,speed,heat,key_w,key_s,key_x,key_tab,key_q,key_e,key_r,key_f,key_a,key_d,key_z,key_l,key_up,key_down,key_left,key_right,mouse_x,mouse_y,pip_sys,pip_eng,pip_wep,fa_off,fuel");
                        info!("sidewinder: tracing to {path}");
                        Some((w, pl.ticks))
                    }
                    Err(e) => {
                        info!("sidewinder: can't write {path}: {e}");
                        None
                    }
                }
            };
            None
        }
        // `sw dest NAME|none|state`: the destination (a body of this system, as the Navigation tab picks, through
        // `Pilot::lock`: it clears a star target; set, never unlocked by naming it again); `state` logs the locked destination
        // and the HUD's mark of it. `sw aim DEG`: the nose DEG over the horizon, the heading kept (a test's stick).
        "dest" => {
            let name = arg.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
            if name == "state" {
                let pl = world.resource::<pilot::Pilot>();
                let mark = pl.dest.as_ref().map_or("none".to_string(), |m| {
                    format!("{:?} dir ({:.5}, {:.5}, {:.5}), {:.0} m, angular radius {:.5} rad", m.name, m.dir.x, m.dir.y, m.dir.z, m.dist_m, m.ang_radius)
                });
                info!("sidewinder: locked {:?}, the mark {mark}", pl.locked());
                return;
            }
            let found = world.resource::<crate::data::SeData>().catalog.find(&name);
            if found.is_none() && name != "none" {
                info!("sidewinder: no body named {name:?}");
            }
            let mut pl = world.resource_mut::<pilot::Pilot>();
            let now = match found {
                Some(o) => pl.lock(pilot::Dest::Body(o), false),
                None => {
                    pl.unlock(false);
                    pl.locked()
                }
            };
            info!("sidewinder: sw dest: {}", pilot::dest_text(&world.resource::<crate::data::SeData>().catalog, now));
            None
        }
        // `sw mouse DX DY`: a test's mouse counts (x right, y down, as real counts and the measuring sessions' `keys.py
        // mouse`), through the same line of `fly` as the real ones. At the default sensitivity (the user's 0.2725, `MouseSetting`)
        // full stick is 1,180 counts and one step of the recordings is `sw mouse 0 -100`.
        "mouse" => {
            let nums: Option<Vec<f32>> = arg.split_whitespace().skip(1).map(|w| w.parse::<f32>().ok().filter(|x| x.is_finite())).collect();
            match nums.as_deref() {
                Some(&[dx, dy]) => {
                    world.resource_mut::<pilot::Pilot>().dev_mouse += Vec2::new(dx, dy);
                    info!("sidewinder: mouse {dx} {dy} counts (a test)");
                }
                _ => warn!("sw mouse: use `sw mouse DX DY` (finite counts, x right, y down); got `{arg}`"),
            }
            None
        }
        // `sw sens X|state`: the mouse's sensitivity for this run (U3; not saved: test runs skip the settings), and the stick.
        "sens" => {
            let word = arg.split_whitespace().nth(1).unwrap_or("");
            if word != "state" {
                match word.parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0) {
                    Some(s) => world.resource_mut::<MouseSetting>().sensitivity = s,
                    None => {
                        warn!("sw sens: use `sw sens X` (a finite sensitivity over 0) or `sw sens state`; got `{arg}`");
                        return;
                    }
                }
            }
            let s = world.resource::<MouseSetting>().sensitivity;
            let stick = world.resource::<pilot::Pilot>().stick;
            info!("sidewinder: mouse sensitivity {s} (full stick at {:.1} counts), the stick {:.5} {:.5}", pilot::full_counts(s), stick.x, stick.y);
            None
        }
        "aim" => {
            let deg = arg.split_whitespace().nth(1).and_then(|w| w.parse::<f64>().ok()).unwrap_or(0.0);
            world.resource_mut::<pilot::Pilot>().dev_aim = Some(deg);
            None
        }
        // `sw silent|scoop`: the switch's key pressed (Delete, Home); `sw lights switch` presses the lights' (Insert). `sw canopy
        // [SECS]`: the canopy broken, with SECS of emergency oxygen left if given (a short clock for a test).
        "silent" | "scoop" => {
            world.resource_mut::<pilot::Pilot>().dev_switch = Some(if verb == "silent" { pilot::Switch::Silent } else { pilot::Switch::Scoop });
            None
        }
        // `sw lights [heat F|auto] [head on|off|auto] [gui off|auto] [cockpit X|auto] [state MACHINE STATE|auto] [switch]`:
        // alone, logs every light.
        "lights" => {
            let rest = arg.split_once(' ').map_or("", |(_, rest)| rest);
            // (`sw lights state MACHINE STATE|auto` is the parts' `ask`.)
            match rest.trim_start().strip_prefix("state ") {
                Some(ask) => parts::dev_command(world, &format!("ask {ask}")),
                None => lights::dev_command(world, rest),
            }
            None
        }
        // `sw canopy damage F|auto`: a test's ship damage (0..1) for the cockpit's cracks (`ShipFacts::dev_damage`).
        "canopy" if arg.split_whitespace().nth(1) == Some("damage") => {
            let word = arg.split_whitespace().nth(2).unwrap_or("auto");
            let damage = word.parse::<f32>().ok().filter(|d| d.is_finite());
            info!("sidewinder: the ship's damage for the cracks {}", damage.map_or("is the ship's again".to_string(), |d| format!("{d} (a test)")));
            world.resource_mut::<facts::ShipFacts>().dev_damage = damage;
            None
        }
        "canopy" => {
            let word = arg.split_whitespace().nth(1);
            let secs = word.map(|w| w.parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0));
            if let Some(None) = secs {
                warn!("sw canopy: {:?} isn't a finite number of seconds at or above 0", word.unwrap_or(""));
                return;
            }
            let mut pl = world.resource_mut::<pilot::Pilot>();
            pl.life.canopy = false;
            if let Some(Some(s)) = secs {
                pl.life.oxygen = s;
            }
            info!("sidewinder: the canopy is broken (a test), {:.1} s of oxygen", pl.life.oxygen);
            None
        }
        // `sw face`: turns the ship to face its target (a test's aim; the real one is the stick).
        "face" => {
            world.resource_mut::<pilot::Pilot>().dev_face = true;
            None
        }
        // `sw target NAME|none` sets hyperspace's target (through `Pilot::lock`: it clears a body destination; `none` or a name
        // that is no star clears the target only); `sw hyper NAME` jumps there at once (the tunnel without the charge).
        "target" | "hyper" => {
            let mut words: Vec<&str> = arg.split_whitespace().skip(1).collect();
            let fail = verb == "hyper" && words.last() == Some(&"fail");
            if fail {
                words.pop();
            }
            let name = words.join(" ");
            let found = {
                let data = world.resource::<crate::data::SeData>();
                let f = data.catalog.find(&name);
                let star = f.and_then(|f| hyper::as_star(data, f));
                info!("sidewinder: {name:?} is {f:?}{}, its star {:?}", match f {
                    Some(se_core::catalog::ObjectRef::Star(i)) if data.catalog.stars[i as usize].barycenter => " (a barycentre)",
                    _ => "",
                }, star.map(|s| data.catalog.display_name(s)));
                star
            };
            if found.is_none() && name != "none" {
                info!("sidewinder: no star named {name:?}");
            }
            let mut pl = world.resource_mut::<pilot::Pilot>();
            if verb == "target" {
                match found {
                    Some(t) => {
                        pl.lock(pilot::Dest::System(t), false);
                    }
                    None => pl.unlock(true),
                }
            } else {
                pl.dev_hyper = found;
                pl.dev_hyper_fail = fail;
            }
            None
        }
        // `sw pose up|down|auto`: the gear commanded up or down whatever the pilot's (the machines move it; pictures from the free
        // camera). `sw parts [log on|off] [ask MACHINE STATE|auto]`: the state machines.
        "parts" => {
            parts::dev_command(world, arg.split_once(' ').map_or("", |(_, rest)| rest));
            None
        }
        // `sw chair [log on|off]`: the pilot chair's state, clips, variables and bones; its changes logged.
        "chair" => {
            chair::dev_command(world, arg.split_once(' ').map_or("", |(_, rest)| rest));
            None
        }
        "pose" => {
            let word = arg.split_whitespace().nth(1).unwrap_or("auto").to_ascii_lowercase();
            world.resource_mut::<facts::ShipFacts>().dev_gear = match word.as_str() {
                "up" => Some(false),
                "down" => Some(true),
                _ => None,
            };
            None
        }
        "sound" => {
            sound::dev_command(world, arg.split_once(' ').map_or("", |(_, rest)| rest));
            None
        }
        // `sw ui state|send MOVIE NAME JSON_ARGS|want MOVIE on|off|plate NAME on|off`: Elite's UI movies (`SE_SW_UI=1`).
        "ui" => {
            ui::dev_command(world, arg.split_once(' ').map_or("", |(_, rest)| rest));
            None
        }
        "hardpoints" => {
            let mut pl = world.resource_mut::<pilot::Pilot>();
            pl.weapons.deployed = !pl.weapons.deployed;
            None
        }
        "fire" => {
            let secs = arg.split_whitespace().nth(1).and_then(|w| w.parse::<f32>().ok()).unwrap_or(1.0);
            world.resource_mut::<pilot::Pilot>().dev_fire = secs;
            None
        }
        "throttle" | "thrust" | "stick" | "fa" | "gear" | "log" => {
            let nums: Vec<f64> = arg.split_whitespace().skip(1).filter_map(|w| w.parse().ok()).collect();
            let word = arg.split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase();
            let g = |i: usize| nums.get(i).copied().unwrap_or(0.0);
            let mut pl = world.resource_mut::<pilot::Pilot>();
            match verb.as_str() {
                "throttle" => pl.throttle = g(0).clamp(-1.0, 1.0),
                "fa" => pl.flight_assist = word != "off",
                // (The key's press: refused while landed, as the key is.)
                "gear" => pl.dev_switch = Some(pilot::Switch::Gear),
                "log" => pl.log = word != "off",
                // `sw thrust LAT VERT FWD SECS`, `sw stick PITCH ROLL YAW SECS`: demands held for the seconds given.
                "thrust" => pl.dev = Some((elite_sim::flight::Input { lateral: g(0), vertical: g(1), forward: g(2), ..default() }, g(3) as f32)),
                _ => pl.dev = Some((elite_sim::flight::Input { pitch: g(0), roll: g(1), yaw: g(2), ..default() }, g(3) as f32)),
            }
            None
        }
        // `sw feet`: where the parked ship stands: each foot's height over the sandbox's ground field (what the prop rests on)
        // and over the loaded ground (what the flight reads), and every solid piece whose lowest point is within 0.3 m of the
        // field.
        "feet" => {
            let mut q = world.query::<(&crate::system::SystemBody, Option<&crate::terrain::Terrain>)>();
            let (ship, sb, assets) = (world.resource::<Sidewinder>(), world.resource::<Sandbox>(), world.get_resource::<SidewinderAssets>());
            let (Some(p), Some(w), Some(a)) = (ship.parked.as_ref(), sb.world.as_ref(), assets) else {
                info!("sidewinder: sw feet: no parked ship in the sandbox's world");
                return;
            };
            let Some((b, t)) = q.iter(world).find(|(b, _)| b.obj == p.obj) else { return };
            let t = t.filter(|t| !t.proc.kind.is_giant());
            let (at, rot) = local_pose(w, p);
            let field = |m: Vec3| {
                let l = at + rot * m;
                w.terrain().and_then(|g| g.height(l.x, l.y)).map_or(f32::NAN, |h| l.z - h)
            };
            let loaded = |m: Vec3| {
                let q = p.pos + p.rot * m.as_dvec3();
                q.length() - crate::ship::ground_on(b.radius_m, b.shape, t, q).0
            };
            let up = p.pos.normalize();
            info!(
                "sidewinder: feet: tilt {:.3} degrees to the radial, {:.3} to the frame's up; the prop {}",
                (p.rot * DVec3::Y).dot(up).clamp(-1.0, 1.0).acos().to_degrees(),
                (rot * Vec3::Y).z.clamp(-1.0, 1.0).acos().to_degrees(),
                p.prop_in(w).map_or("none".to_string(), |id| format!(
                    "{}, {} ground contacts, {}",
                    if w.sleeping(id) { "asleep" } else { "awake" },
                    w.ground_contacts(id).len(),
                    footing(w, id, &a.shape).map_or(String::new(), |f| format!("upright {}, on {} feet, kept awake {}", f.upright, f.feet, !p.down))
                ))
            );
            for (i, f) in a.shape.feet.iter().enumerate() {
                info!("sidewinder: foot {i} at {:.2} {:.2} {:.2} (model): {:.3} m over the field, {:.3} m over the loaded ground", f.x, f.y, f.z, field(*f), loaded(*f));
            }
            for (i, h) in a.shape.hulls.iter().enumerate() {
                let low = h.iter().copied().min_by(|x, y| field(*x).total_cmp(&field(*y)));
                if let Some(low) = low.filter(|l| field(*l) < 0.3) {
                    info!("sidewinder: piece {i}: lowest {:.3} m over the field ({:.3} over the loaded ground) at {:.2} {:.2} {:.2} (model)", field(low), loaded(low), low.x, low.y, low.z);
                }
            }
            None
        }
        // `sw cam`: the camera's place in the frame of the body it is bound to (or the nearest body's, unbound), its speed and
        // the sandbox's mode (getting out's proofs: the camera must not step at the release).
        "cam" => {
            let (pos, vel, speed, follow) = {
                let cam = world.resource::<crate::camera::FlyCamera>();
                (cam.pos, cam.velocity, cam.speed, cam.follow.as_ref().map(|f| f.target))
            };
            let mode = world.resource::<Sandbox>().mode;
            let mut q = world.query::<&crate::system::SystemBody>();
            let body = match follow {
                Some(t) => q.iter(world).find(|b| b.obj == t),
                None => q.iter(world).min_by(|a, b| pos.delta_m(a.pos).length().total_cmp(&pos.delta_m(b.pos).length())),
            };
            match body {
                Some(b) => {
                    let at = b.orient.inverse() * pos.delta_m(b.pos);
                    info!("sidewinder: the camera at {:.3} {:.3} {:.3} m in {:?}'s frame ({}), {:.3} m from its centre; velocity {:.3} m/s, speed {:.1} m/s; the sandbox {mode:?}", at.x, at.y, at.z, b.obj, if follow.is_some() { "bound" } else { "unbound, the nearest" }, at.length(), vel.length(), speed);
                }
                None => info!("sidewinder: the camera with no body ({}); velocity {:.3} m/s; the sandbox {mode:?}", if follow.is_some() { "bound to a body that is gone" } else { "unbound" }, vel.length()),
            }
            None
        }
        "state" => {
            let ship = world.resource::<Sidewinder>();
            let sb = world.resource::<Sandbox>();
            match (ship.parked.as_ref(), sb.world.as_ref()) {
                (Some(p), Some(w)) if w.frame.obj == p.obj => {
                    let at = w.frame.from_body(p.pos);
                    // (Its tilt: the model's up against the frame's.)
                    let tilt = (w.frame.rotation().inverse() * p.rot * DVec3::Y).z.clamp(-1.0, 1.0).acos().to_degrees();
                    let nose = w.frame.rotation().inverse() * p.rot * DVec3::NEG_Z;
                    let what = match p.prop_in(w).and_then(|id| w.prop(id)) {
                        Some(prop) => {
                            let v = w.motion(prop.id).map_or(Vec3::ZERO, |m| m.1);
                            format!("prop {} ({:.0} kg, {:.3} m/s{}{})", prop.id, prop.mass, v.length(), if prop.frozen { ", frozen" } else { "" }, if prop.held { ", held" } else { "" })
                        }
                        None => format!("{} solid pieces in", if p.solids_epoch == Some(w.solids_cleared) { p.solids.len() } else { 0 }),
                    };
                    info!(
                        "sidewinder: parked at {:.4} {:.4} {:.4} m in the sandbox's frame ({:.1} m from the eyes; body frame {:.4} {:.4} {:.4}), tilted {:.3} degrees, the nose at yaw {:.2}; {what}",
                        at.x, at.y, at.z, (at.as_vec3() - sb.eye).length(), p.pos.x, p.pos.y, p.pos.z, tilt, nose.y.atan2(nose.x).to_degrees()
                    );
                }
                (Some(_), _) => info!("sidewinder: parked on another body"),
                _ => info!("sidewinder: none (files read: {})", world.contains_resource::<SidewinderAssets>()),
            }
            let (seat, pl) = (world.resource::<seat::Seat>(), world.resource::<pilot::Pilot>());
            if seat.seated {
                let v = pl.motion.vel;
                info!(
                    "sidewinder: seated; {}, {:.2} m/s, throttle {:.2}, flight assist {}, gear {} ({:?}), {} ticks; pips (half) WEP/ENG/SYS {:?}, capacitors {:.2}/{:.2}/{:.2} MJ, boost {:?}; drive {:?}, supercruise {}, glide {:?}, target {:?}, fuel {:.6} t main, {:.6} t reservoir; modules {:?}, destination {:?}, planet HUD {:?}, held {:?}, silent {}, scoop {}, lights {}, life {:?}, safe drop {:?}",
                    if pl.landed { "landed" } else { "flying" },
                    v.length(),
                    pl.throttle,
                    pl.flight_assist,
                    if pl.gear_down { "down" } else { "up" },
                    world.resource::<parts::Parts>().gear().legs(),
                    pl.ticks,
                    pl.dist.half,
                    pl.dist.charge[0],
                    pl.dist.charge[1],
                    pl.dist.charge[2],
                    pl.boost.state,
                    pl.drive,
                    pl.cruise.map_or("no".to_string(), |c| format!("{:.0} km/s (the wells' cap {:.0} km/s)", c.speed / 1000.0, c.cap / 1000.0)),
                    pl.glide,
                    pl.target,
                    pl.fuel.main,
                    pl.fuel.reservoir,
                    pl.modules,
                    pl.nav_body,
                    pl.planet,
                    pl.drive.held(),
                    pl.silent,
                    pl.scoop,
                    pl.lights,
                    pl.life,
                    pl.safe_drop
                );
                if let Some(p) = ship.parked.as_ref() {
                    let nose = p.rot * bevy::math::DVec3::NEG_Z;
                    let down = -p.pos.normalize_or(bevy::math::DVec3::Y);
                    let w = pl.motion.omega;
                    info!("sidewinder: {:.3} km from {:?}'s centre, the nose {:.1} degrees over the horizon; turning {:.1} {:.1} {:.1} deg/s (pitch, yaw, roll); heat {:.1} %, stars' heat {:.4} a second, shields {:.0} % ({}), hull {:.0} %, air {:.4} kg/m3", p.pos.length() / 1000.0, p.obj, elite_sim::glide::pitch_deg(nose.to_array(), down.to_array()), w.x.to_degrees(), w.y.to_degrees(), w.z.to_degrees(), pl.heat_percent(), pl.star_heat, pl.shields.percent(), if pl.shields.up { "up" } else { "down" }, pl.hull.percent(), pl.air_density);
                }
            }
            None
        }
        _ => {
            warn!("sw: spawn | remove | restock | state | feet | board | leave | throttle X | thrust LAT VERT FWD SECS | stick PITCH ROLL YAW SECS | fa on|off | gear | log on|off | pip eng|sys|wep|reset | boost | hardpoints | fire SECS | jump | target NAME|none | hyper NAME [fail] | face | put NAME ALT_KM | trace FILE|off | dest NAME|none | aim DEG | silent | scoop | lights [heat F|auto] [head on|off|auto] [state MACHINE STATE|auto] [switch] | canopy [SECS] | pose up|down|auto");
            None
        }
    };
    if let Some(r) = req {
        world.resource_mut::<ModControl>().ship_request = Some(r);
    }
}
