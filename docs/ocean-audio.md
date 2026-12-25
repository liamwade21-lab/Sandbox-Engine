# Ocean sound

## What to listen for

Turn on Sound effects. Weather controls the continuous surf and current bed. Contact
sounds stay on the effects slider. The game generates the sound while playing. There
are no recordings to install.

* Walk from dry ground to a beach. Turn around. A concentrated source of breakers
  should move between ears. Open water has a broader, more distant sound.
* Dive. Near the surface the broad sound of waves gives way to a darker, narrower
  image. Local turbulence and bubbles become more distinct. World effects played
  through the pitch mixer also lose treble. Music and menu sounds keep their own mix.
* Enter and leave the water slowly, then quickly. Listen for the separate inward
  thump and outward spray. Wading footsteps should slap against the surface
  without a sustained underwater gurgle. Try a floating prop, a shot and a
  high speed impact.
* Turn into a strong wind. Listen for the hiss of spray on the windward
  side. A fast skim should sound like a continuous wash. A plunge traps
  more air and produces a louder cluster of bubbles.
* Compare light rain with a downpour near the surface. Listen for the
  sharp patter on water under the existing weather sound.
* Fly inland or to space. Long splashes should stop. Return to a different sea.
  Old impacts and echoes must stay on the previous world.

## Implementation

The `ocean::finish` system sends this frame's contact events and listener state to
`ocean/audio.rs`. A body frame keeps positions accurate across changes of render
origin. The near sample supplies depth, normal, motion and foam. Eight bearings with
four ranges each estimate where the breakers and reflecting slopes are. They use
loaded terrain and normally update ten times a second. Rapid travel refreshes the
probe sooner. Underwater, bottom clearance and the liquid sound speed set an early
reflection. Above water, a nearby steep bank can return it.

The ambient signal uses separate bands for pressure fluctuations, moving water,
rolling waves, breaking crests and fine spray. Surface motion, depth, wind, ice and
breaking drive those bands. Stereo sources share part of the noise. The rest comes
from independent random streams within a single seeded sequence. No looping sound
file or repeating wave timer is involved.

Wind speed, air density, wave slope and foam set how much spray is audible.
The current and surf directions ease toward each new bearing. Rain uses the
same local precipitation that drives ripples. A drop traps a small bubble at
surface pressure. Larger drops in heavy rain broaden the range of sizes.
The weather mixer handles rain in the air.

Overhead ice suppresses breaking and spray even when the listener is in free
water below the ice. A moving sheet has a low rumble. Changes in cover,
wind load, current and waves can trigger short cracks. Each excites four
damped tones whose pitch changes with cover. These are ambient knocks.
A new hole has its own one time crack. It excites six bending modes of
the broken rim, using the opening radius, plate thickness, liquid density,
gravity and an estimated stiffness. The faster frequencies arrive first.
Bigger openings shift the modes down. Energy, damping, relative mode
strengths and the estimate of stiffness for unfamiliar solids are artistic
approximations.

For a through impact, the plate absorbs part of the energy. The sound
uses the resulting cavity width, speed and spray launch from the solver,
including the viscosity of the open water. Breaking the ice and hitting
water in an existing hole therefore give different results. Try
`icefall` for a powered dive with frame matched sound or `icewalk` to
listen from inside the hole.

For an isolated impact, mass, velocity, contact radius, angle and gravity control
the burst and returning spray. Travel time uses the distance at emission and the
sound speed in the listener's medium. The source direction follows the listener
as the sound arrives. Small shallow splashes trap fewer large air pockets than
plunges. Bubbles use the local pressure including the water column. Their pitch
follows the breathing resonance of a gas cavity with surface tension. Viscous and
acoustic losses shorten the ringing. A sparse set of larger, audible bubbles
stands in for a plume of many thousands.

The loudest plunges and explosions also drive a collective low frequency
pulse. The pressure solver supplies the radius, speed and amplitude. A
second surge peaks at 1.5 times radius divided by wave speed, with an
audible envelope bounded between 0.12 and 6.5 seconds. The propagation
delay applies to the whole sound. The rush of the curtain and the noise
of a submerged plume are separate from individual bubble tones. Distance
attenuates the fine popping first. The band model is a perceptual estimate.
See [Loewen and Melville on plume oscillations](https://airsea.ucsd.edu/wp-content/uploads/sites/10/2019/06/1994_LOEWEN_MELVILLE-JOURNAL_OF_THE_ACOUSTICAL_SOCIETY_OF_AMERICA_vol_95.pdf)
and [Improved Water Sound Synthesis using Coupled Bubbles](https://graphics.stanford.edu/papers/coupledbubbles/).

### Submerged shots

When the listener is underwater, an energetic wet part of a shot path
adds a directional collapse sound toward the submerged trail. This has
a separate trigger from a round entering or leaving through the free
surface. The `bubbles` route fires three times underwater and records
three seconds of stereo audio with the image sequence. It should have
rising bubbles without three surface crowns.

### Fast passes

Above 24 m/s the mixer groups consecutive wake contacts along the same path.
Each point excites a separate expanding sound front. The mixer solves
`|r − v t| = c t` for the first future crossing, with the source offset `r`,
listener velocity `v` and sound speed `c`. A later packet can arrive first.
A listener outrunning a front may hear nothing from that point.

The mixer queues arrivals for up to five seconds in 2.67 ms blocks. Each block
combines their power and direction. The sound follows the camera's orientation.
A bounded Doppler ratio changes the balance between low wash and fine spray.
Spray flutters more rapidly than the heavier rolling water beneath it.
The wake has its own sound generator so a fast pass leaves the impact voices
available for a simultaneous shot, explosion or dive.

The Viltrumite's low pass also beats the sea into spray without touching it
(`Kind::Skim`). The water takes each burst as a blast, about 18 a second. The mixer
plays them through the same wash, at the loudness `controls::skim_loud` gives. It
starts from nothing 30 m up, grows as he gets lower and faster, and falls off past
the speed of sound. Played as blasts, they were one steady roar at any height or
speed. The sea's own sound also drops to 0.3 as the listener passes 330 m/s.

This approximation assumes a straight listener path at the latest measured speed
and evenly spaced emissions within each sweep. A sudden turn or stop cannot
reschedule sound already in flight. The model omits secondary crossings, shock
heating and refraction at the surface.

The filter applied to pitched world effects is a perceptual approximation. An
individual sound's path through the water is unknown to that mixer. It cannot
filter independent Bevy sources such as music or the Sidewinder cockpit mix. The
weather mixer already cuts exterior weather beneath the surface. Pausing the
astronomical clock holds ambient wave activity while physical contacts still work.

## Checks

Run `cargo test --release --locked -p se_engine --bin spaceengine-rs ocean::audio`
and `cargo test --release --locked -p se_engine --bin spaceengine-rs submerged_world_effects`.
These tests need no speakers. They exercise resonance, fluid response, channel
direction, delayed and reversed arrivals, supersonic motion, the device mixer,
immersion, world changes and the limits on simultaneous hits.

In a live run, set `SE_OCEAN_AUDIO_TRACE=1` and
`RUST_LOG=warn,spaceengine_rs=info`. With output enabled, the stereo frame counter
should advance at 48,000 per real second before device resampling. Resume the
simulation to hear the swell. A trace with `bed 0.00` indicates that the clock
has stopped or the Weather slider is off. Contacts can still be heard.
For an audition set `SE_OCEAN_WAV` to a fresh absolute
file path under test scratch. The file starts with the first local ocean mix and
holds only that bus, including stereo panning, gain and filtering. It excludes the
other game voices and device volume. The file uses 16 bit PCM at 48 kHz, stereo.
The tap stops after ten minutes. It will never overwrite an existing file. The
callback may discard a recording block if the buffer is unavailable. Check the log
for dropped frames. Disk access stays on the game thread in this opt in mode.

For a repeatable test, load an Earth sea near the surface and leave the clock
running. Use `timing frame 60` and allow at least 300 ticks at each setting.

| Command | What to listen for |
| --- | --- |
| `ocean wind 6 160`, then `ocean kelvin 245` | Quiet ice with occasional low cracks |
| `ocean kelvin 271.4` | More knocks among open leads |
| `ocean kelvin 292` | Brief breakup followed by open water |
| `ocean rain 0.3`, then `ocean rain 1` | Broader patter in a downpour |
| `ocean rain 0`, then `ocean wind 24 220` | Uneven spray that changes sides as the camera turns |
| `ocean natural` | Restore weather and temperature from the planet |

### Checking the sound cone

For an Earth test, start the Viltrumite mod over an open ocean. Set
`hero dist 30` and `hero aim 0 -10` before `hero cruise 580 2.3`. Listen for
the moving wash from the chase camera. After 180 ticks, rotate the camera
with `hero aim 58 -10`. The wake should still be visible but its direct
sound should fade outside the cone. After another 180 ticks use
`hero aim -58 -10` to return. Yaw is relative to the current heading.
Finish with `hero cruise off`. At 118 m/s the wake should remain audible
on either side. In the audio trace, `events` counts accepted sounds.
The physics trace can report wake hits even where no direct sound arrives.

## Synchronized sequence sound

Set `SE_OCEAN_FRAME_WAV` to a new WAV path before starting the game. Run
`timing frame 60` and then `ocean sequence 120 2 NEW_FOLDER`. Leave at least
240 game ticks for the recording. Play the 120 shots at 30 fps. The stereo WAV
starts on image zero and lasts four seconds, including the last image's hold.
The log confirms 192,000 stereo sample frames when the file is complete.

This option runs a separate copy of the same water synthesizer from the frame's
inputs, including one shot contacts and silent frames. It excludes sounds already
in flight when capture starts. A slow screenshot cannot stretch the recording.
Keep the timing rate fixed for the whole clip. The first sequence of each run
can produce one new file up to ten minutes long. The independent live
`SE_OCEAN_WAV` tap still follows the device clock. Use distinct paths if both
are enabled.

## Research behind the design

* [NASA Glenn's sound wave simulation](https://www.grc.nasa.gov/www/k-12/airplane/sndwave.html)
  shows the wavefronts of moving sources at different Mach numbers.
* [Wenz, Acoustic Ambient Noise in the Ocean](https://brigus.physics.mun.ca/~zedel/P6317/papers/wenz.pdf)
  separates low frequency turbulence from the broader noise of surface agitation.
* [Surface Wave Development and Ambient Sound in the Ocean](https://agupubs.onlinelibrary.wiley.com/doi/10.1029/2024JC021921)
  relates changes in sound to wave state as well as wind.
* [Ocean Wave Sound Synthesis and Perceptual Evaluation](https://aes.org/publications/elibrary-page/?id=21678)
  evaluates filtered noise for real time surf.
* [Harmonic Fluids](https://research.cs.cornell.edu/HarmonicFluids/) and
  [Toward Animating Water with Complex Acoustic Bubbles](https://research.cs.cornell.edu/Sound/bubbles/)
  describe augmenting a fluid simulation with oscillators for the acoustic scale.
* [Deane and Stokes, Scale dependence of bubble creation mechanisms in breaking waves](https://doi.org/10.1038/nature00967)
  motivates the two power laws for bubble sizes on either side of a breakup scale.
* [Estimating the elastic modulus of landfast ice from wave observations](https://www.cambridge.org/core/journals/journal-of-glaciology/article/estimating-the-elastic-modulus-of-landfast-ice-from-wave-observations/61588A5D2C4B0F99E79833A07450BB15)
  gives the dispersion relation in equation 3. The fracture sound uses
  its deep water limit for frequency and group speed. Extending this
  relation to short audible modes is a sound design choice.
* [Sea ice thickness from air-coupled flexural waves](https://tc.copernicus.org/articles/15/2939/2021/)
  describes vibration and sound transmission through floating ice.
* [Passive Acoustic Detection and Measurement of Rainfall at Sea](https://journals.ametsoc.org/view/journals/atot/22/8/jtech1773_1.xml)
  relates the spread of bubble frequencies to the size of falling drops.
* [Is human underwater hearing mediated by bone conduction?](https://pubmed.ncbi.nlm.nih.gov/35429806/)
  reports reduced directional hearing and sensitivity changes in submerged listeners.
  The exact filter gains here are artistic choices.

## The sound of a breaker

The audible crest and the visible sheet now share the same drop, launch
and estimated landing point. The falling sheet creates a concentrated
source in addition to the more distant shoreline probes. The relative
power per unit length scales with density and the fifth power of the
gravitational drop speed, divided by gravity. The model weights this
by the active width, liquid fraction, viscous loss and distance. This
uses the scaling in [Phillips (1985)](https://airsea.ucsd.edu/wp-content/uploads/sites/10/2019/10/phillips1985.pdf).
It estimates a mix level, not an absolute underwater sound pressure.

The mixer sums power and direction before applying gain. It spreads
each contribution over two neighbouring delay bins for the falling
sheet and sound travel time. The listener can turn before the sound
arrives. At the front, fine spray gives way to a slower low frequency
band based on the scale of the entrained cloud, liquid density and
surface pressure. See [Loewen and Melville (1994)](https://airsea.ucsd.edu/wp-content/uploads/sites/10/2019/06/1994_LOEWEN_MELVILLE-JOURNAL_OF_THE_ACOUSTICAL_SOCIETY_OF_AMERICA_vol_95.pdf).
The delay model is local and saturates at about 1.34 seconds. It does
not occupy any of the impact voices. Use `SE_OCEAN_AUDIO_TRACE=1`
and check `crash` on the `rollers` run.
