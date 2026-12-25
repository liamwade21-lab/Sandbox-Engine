//! `film DIR N [EVERY] [WIDTH]`: a test's film. The next N pictures, one every EVERY frames, saved small as `DIR/000.jpg` and on, so a
//! fast event (a boom, an impact) can be looked at frame by frame. (`shot` saves one full PNG and holds the run up while it's written.)
//! `film off` stops it. Nothing runs without one.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::tasks::AsyncComputeTaskPool;

#[derive(Resource)]
struct Film {
    dir: PathBuf,
    left: u32,
    every: u32,
    width: u32,
    frame: u32,
    taken: u32,
}

pub struct FilmPlugin;

impl Plugin for FilmPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, roll.run_if(resource_exists::<Film>));
    }
}

pub fn dev_command(world: &mut World, arg: &str) {
    if arg.trim().eq_ignore_ascii_case("off") {
        world.remove_resource::<Film>();
        return;
    }
    // (The folder may hold spaces: the numbers are taken off the end.)
    let mut words: Vec<&str> = arg.split_whitespace().collect();
    let mut numbers = Vec::new();
    while let Some(n) = words.last().and_then(|w| w.parse::<u32>().ok()) {
        numbers.insert(0, n);
        words.pop();
    }
    let (dir, Some(&left)) = (PathBuf::from(words.join(" ")), numbers.first()) else {
        warn!("film: wants DIR N [EVERY] [WIDTH]");
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        warn!("film: {}: {e}", dir.display());
        return;
    }
    let (every, width) = (numbers.get(1).copied().unwrap_or(1).max(1), numbers.get(2).copied().unwrap_or(800));
    world.insert_resource(Film { dir, left, every, width, frame: 0, taken: 0 });
}

fn roll(mut commands: Commands, mut film: ResMut<Film>) {
    if film.left == 0 {
        commands.remove_resource::<Film>();
        return;
    }
    let take = film.frame % film.every == 0;
    film.frame += 1;
    if !take {
        return;
    }
    let (path, width) = (film.dir.join(format!("{:03}.jpg", film.taken)), film.width);
    film.taken += 1;
    film.left -= 1;
    commands.spawn(Screenshot::primary_window()).observe(move |shot: On<ScreenshotCaptured>| {
        let (image, path) = (shot.image.clone(), path.clone());
        AsyncComputeTaskPool::get()
            .spawn(async move {
                let Ok(picture) = image.try_into_dynamic() else { return warn!("film: a picture of an unknown format") };
                let height = (picture.height() * width / picture.width().max(1)).max(1);
                let small = picture.resize_exact(width, height, image::imageops::FilterType::Triangle).to_rgb8();
                if let Err(e) = small.save(&path) {
                    warn!("film: {}: {e}", path.display());
                }
            })
            .detach();
    });
}
