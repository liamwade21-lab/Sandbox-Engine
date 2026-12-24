#!/usr/bin/env bash
# In Git Bash at the project root:
#   bash .audit/tools/proof/oceans.sh NEW_DIRECTORY titan walk coast
#   SIZE=3440x1440 bash .audit/tools/proof/oceans.sh NEW_DIRECTORY performance
#   PORT_BIN=target/agent/spaceengine-rs.exe bash .audit/tools/proof/oceans.sh NEW_DIRECTORY all
# A route owns its log, shots, timed segments and audio. Never reuse a profile.
set -euo pipefail
source "$(dirname -- "$0")/../project.sh"
cd "$REPO"
root="$(cygpath -au -- "${1:?choose a new output directory}")"
shift
[[ ! -e "$root" && ! -L "$root" ]] || { echo "Choose a new directory" >&2; exit 2; }
mkdir -p -- "$(dirname -- "$root")"
mkdir -- "$root"
export PORT_BIN="${PORT_BIN:-target/release/spaceengine-rs.exe}"
export RUST_LOG=warn,spaceengine_rs=info SE_NO_VSYNC=1 SE_OCEAN_TRACE=1 SE_OCEAN_AUDIO_TRACE=1
# Prefer the checkout's private interpreter. Whitecap and boundary image checks use Pillow. The glint spectrum also uses NumPy.
checker="${OCEAN_PYTHON:-$REPO/.optimize/scratch/python/Scripts/python.exe}"
[[ -x "$checker" ]] || { echo "Set OCEAN_PYTHON to a Python 3 interpreter" >&2; exit 2; }
if (( $# == 0 )); then set -- titan coast walk impact; fi
if [[ $1 == all ]]; then set -- performance coast tides titan walk transfer freeze impact wake dive survey skate ship wade live steam lighting scale rain shower orbit cycle film cone chemistry nitrogen gale storms onshore crossing strike echo icefield eclipse lakes presets sunset save restore rollers rebound canyon ribbon breaker plummet amber ravine measure flyby camera clap gun lakefilm wood drift delta mineral floe dunk bubbles bend incoming caps altitude climb spindrift pole dateline face polarice polarwind endurance reefglide northpacific suntrack lowpass westerly windward forecast shorttide longtide titaninfo worldinfo phases nightsea channel glitter snowline solvent tidalplain icebreak icewalk icefall bayzoom baylanding icerock harbour shelf tidefilm orbital tidemask drying tidaldock ripples dome cloudrange foamzoom surfzoom; fi

for scenario in "$@"; do
    unset SE_LAVA_TRACE SE_WIKI_OPEN SE_SANDBOX SE_SNOW_TRACE SE_OCEAN_WAV SE_OCEAN_FRAME_WAV SE_SHIPS_FILE SE_OCEAN_VERIFY SE_OCEAN_CAPS SE_OCEAN_MASK
    size="${SIZE:-1680x840}"
    case "$scenario" in
        performance)
            size="${SIZE:-3440x1440}"
            route='vclouds 2; photo 0; date 2026-03-21 11:00:00; pause; select Earth;
                   surface -5.62 49.38 0.003 -8 210; wait 1450; perf sea; wait 270; perf end; shot @D@/sea.png;
                   wait 25; surface -5.62 49.38 -0.004 26 210; wait 220; perf submerged; wait 190; perf end;
                   shot @D@/under.png; wait 25; surface -4.65 55.46 0.9 -35 280; wait 950; shore 12; wait 780;
                   perf beach; wait 220; perf end; shot @D@/beach.png; wait 25; surface 0 40 1500 -75 245;
                   wait 540; perf orbit; wait 170; perf end; shot @D@/orbit.png; wait 25; date 2026-06-21 18:00:00;
                   surface 38 -98 1.0 -10 50; agl 5; wait 940; perf dry; wait 240; perf end;'
            ;;
        coast)
            route='timing frame 60; vclouds 2; hud off; pointer off; photo 0; select Earth;
                   date 2026-03-21 11:00:00; surface -4.65 55.46 0.9 -35 280; wait 1330; shore 12; wait 875;
                   ocean state; shot @D@/beach.png; wait 60; wait 125; shot @D@/two.png; wait 115;
                   shot @D@/three.png; wait 135; ocean state; ocean wind 12 70; wait 370; shot @D@/surf.png;
                   wait 60; ocean wind 2 138; shore -18; wait 455; ocean state; shot @D@/wade.png; wait 130;
                   ocean state; wait 12;'
            ;;
        tides)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00; pause;
                   select Earth; surface -5.62 49.38 0.007 -8 205; wait 1230; ocean state;
                   date 2026-03-21 14:00:00; wait 44; ocean state; shot @D@/hour3.png; wait 20;
                   date 2026-03-21 17:00:00; wait 44; ocean state; shot @D@/hour6.png; wait 20;
                   date 2026-03-21 20:00:00; wait 44; ocean state; shot @D@/hour9.png; wait 20;
                   date 2026-03-21 23:00:00; wait 44; ocean state; shot @D@/hour12.png; wait 20;
                   date 2026-03-22 02:00:00; wait 44; ocean state; shot @D@/hour15.png; wait 20;
                   date 2026-03-22 05:00:00; wait 44; ocean state; shot @D@/hour18.png; wait 20;
                   date 2026-03-22 08:00:00; wait 44; ocean state; shot @D@/hour21.png; wait 20;
                   date 2026-03-22 11:00:00; wait 44; ocean state; shot @D@/hour24.png; wait 20;
                   date 2026-03-21 11:00:00; wait 110; ocean state; wait 30;'
            ;;
        titan)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00; pause;
                   select Earth; surface -5.62 49.38 0.004 -10 210; wait 1270; ocean state; shot @D@/sea.png;
                   wait 20; ocean wind 24 220; wait 150; ocean state; shot @D@/storm.png; wait 35; ocean natural;
                   select Titan; surface 68.575630 45.974360 0.002 -10 180; wait 900; ocean seek here 2 -10 180;
                   wait 550; ocean state; shot @D@/titan.png; wait 20; ocean wind 1.7 145; wait 220; ocean state;
                   shot @D@/calm.png; wait 20; ocean wind 1.7 325; wait 150; ocean state; shot @D@/other.png;
                   wait 22; ocean wind 4 40; wait 280; ocean state; shot @D@/wind.png; wait 20; ocean natural;
                   ocean state; wait 33;'
            ;;
        transfer)
            # The player leaves two seas for dry ground without restarting.
            export SE_SANDBOX=1 SE_SNOW_TRACE=1 SE_LAVA_TRACE=1
            size="${SIZE:-1500x840}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; wait 710;
                   date 2026-03-21 11:00:00;
                   select Earth; sbx walk -5.62 49.38 100; wait 1700; sbx look 0 -11; wait 148;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/earth.png; wait 32; hero keys ctrl 2;
                   wait 131; sbx look 0 32; wait 10;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/earthDive.png; wait 32; sbx fly;
                   wait 12;
                   date 2026-12-22 12:00:00;
                   select Mars; sbx walk 0 30 90; wait 1206; sbx look 0 -28; wait 48;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/night.png; wait 32;
                   date 2026-12-22 17:04:37; wait 215;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/day.png; wait 32; hero keys w 2.4;
                   wait 172; sbx look 180 -55; wait 55;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/rock.png; wait 32; sbx fly; wait 25;
                   date 2026-03-21 12:00:00;
                   select Titan; sbx walk 68.575630 45.974360 179; wait 1700; sbx look 0 -11; wait 148;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/titan.png; wait 32; hero keys ctrl 2;
                   wait 131; sbx look 0 40; wait 10;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/titanDive.png; wait 32; sbx fly;
                   wait 12;
                   date 2026-12-21 18:05:56;
                   select Kepler-1415 b; go 18000; wait 372; sbx walk 5 -35 90; wait 1120; sbx look 0 -62;
                   wait 30;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/molten.png; wait 32; sbx fly; wait 34;
                   select Earth; go 18000; wait 410;
                   date 2026-03-21 11:00:00; sbx walk -5.62 49.38 100; wait 1700; sbx look 0 -11; wait 160;
                   sbx where; sbx state; sbx water; ocean state; shot @D@/back.png; wait 32;'
            ;;
        walk)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 240;
                   sbx walk -5.62 49.38 100; wait 1690; ocean wind 2 180; wait 195; sbx water; shot @D@/swim.png;
                   wait 28; hero keys ctrl 2; wait 144; sbx water; shot @D@/dive.png; wait 30; hero keys space 3;
                   wait 205; sbx water; shot @D@/return.png; wait 30; sbx look 0 -9; sbx spawn wood_crate001a;
                   wait 145; sbx water; shot @D@/crate.png; wait 25; sbx look 32 -8; sbx spawn cinderblock01a;
                   wait 45; shot @D@/sink.png; sbx water; wait 145; sbx water; sbx props; sbx look 70 -11;
                   sbx weapon 4; wait 95; hero keys lmb 0.24; wait 9; shot @D@/pistol.png; ocean state; wait 92;
                   ocean impact 180 12; wait 25; ocean state; shot @D@/blast.png; wait 70; sbx look -48 -17;
                   sbx spawn oildrum001; wait 160; sbx water; shot @D@/drum.png; wait 105; sbx water; ocean state;
                   wait 30;'
            ;;
        freeze)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 220;
                   sbx walk -5.62 49.38 100; wait 1600; ocean wind 6 160; wait 125; sbx look 0 -15; sbx water;
                   shot @D@/open.png; wait 25; ocean kelvin 271.4; wait 230; ocean state; sbx water;
                   shot @D@/floe.png; wait 50; ocean kelvin 245; wait 220; ocean state; sbx water;
                   shot @D@/ice.png; wait 30; hero keys w 3; wait 185; sbx water; sbx spawn wood_crate001a;
                   wait 145; sbx water; shot @D@/crate.png; wait 25; ocean kelvin 292; wait 225; sbx water;
                   ocean state; shot @D@/thaw.png; wait 27; hero keys ctrl 2; wait 142; sbx water;
                   ocean kelvin 245; sbx look 0 42; wait 60; hero keys space 2; wait 163; sbx water; ocean state;
                   shot @D@/below.png; wait 30; ocean natural; wait 240; sbx water; ocean state; wait 35;'
            ;;
        impact)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.024 -26 190; wait 1400; ocean state; shot @D@/pre.png;
                   wait 5; ocean impact 645 48; wait 6; ocean state; shot @D@/hit.png; wait 14; shot @D@/rise.png;
                   wait 31; shot @D@/splash.png; wait 45; shot @D@/rebound.png; wait 51; shot @D@/jet.png; wait 39;
                   shot @D@/fall.png; wait 105; ocean state; wait 18;'
            ;;
        wake)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280;
                   hero aim 0 -18; hero dist 30; hero cruise 118 2.1; wait 135; ocean state; hero state;
                   shot @D@/low.png; wait 5; hero aim 126 -27; wait 22; shot @D@/trail.png; wait 20;
                   hero aim 38 -13; hero cruise 580 2.3; wait 90; hero state; ocean state; shot @D@/fast.png;
                   wait 8; hero aim 162 -15; wait 20; shot @D@/behind.png; wait 26; hero cruise off;
                   hero keys ctrl 1.6; wait 100; hero state; ocean state; wait 20;'
            ;;
        dive)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.35 -6 180; wait 1400; mods on viltrumite; wait 300;
                   hero aim 0 -78; hero dist 30; hero keys space 2; wait 127; hero keys ctrl 1.8; wait 40;
                   hero state; ocean state; shot @D@/pre.png; wait 5; hero state; ocean state; shot @D@/hit.png;
                   wait 8; hero state; ocean state; shot @D@/splash.png; wait 18; hero state; ocean state;
                   shot @D@/after.png; wait 65; hero state; ocean state; wait 20; ocean wind 16; wait 180;
                   hero state; ocean state; shot @D@/crest.png; wait 90; hero state; ocean state;
                   shot @D@/trough.png; wait 20; ocean kelvin 245; wait 180; hero keys x 0.12; wait 140;
                   hero state; ocean state; shot @D@/frozen.png; wait 60;'
            ;;
        survey)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-12-23 05:47:06; pause;
                   wait 960; rs RS 8514-1792-4-961-139; wait 1100; select RS 8514-1792-4-961-139 3;
                   surface -47 49 510 -72 120; wait 1000; ocean state; shot @D@/rsorbit.png; wait 55;
                   ocean seek shore 2300 -60; wait 695; ocean state; shot @D@/bay.png; wait 40;
                   ocean seek shore 85 -29; wait 560; ocean state; shot @D@/slope.png; wait 45;
                   ocean seek shore 2.8 -11; wait 635; ocean seek shore 2.35 -10; wait 490; ocean state;
                   shot @D@/rs.png; wait 25; ocean seek sea 2.1 -9; wait 590; ocean state; shot @D@/sea.png;
                   wait 22; ocean seek here -4 45; wait 225; ocean state; shot @D@/under.png; wait 35; wait 18;'
            ;;
        skate)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 250;
                   sbx walk -5.62 49.38 100; wait 1520; ocean wind 2 210; mods on skate3; wait 270; skate pad a 3;
                   wait 120; skate state; ocean state; shot @D@/pad.png; wait 85; skate flick ollie; wait 35;
                   skate state; ocean state; shot @D@/ollie.png; wait 30; mods off; wait 160; ocean state; wait 25;'
            ;;
        ship)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 250;
                   sbx walk -5.62 49.38 100; wait 1575; ocean wind 2 210; sbx look 0 -6; sw spawn; wait 850;
                   sbx water; shot @D@/park.png; wait 23; sw board; wait 270; sw thrust 0 0.4 0 0.8; wait 155;
                   sw aim -25; sw hardpoints; wait 100; sw fire 1; wait 56; shot @D@/gun.png; wait 24; sw aim 0;
                   sw thrust 0 -0.12 0 4; wait 340; sw state; ocean state; shot @D@/cockpit.png; wait 25; sw feet;
                   wait 135; sbx water; ocean state; wait 28;'
            ;;
        wade)
            export SE_OCEAN_VERIFY=12
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 530;
                   sbx walk -4.639676 55.479027 99; wait 1620; sbx look -8 -16; ocean state; sbx state; sbx water;
                   shot @D@/sand.png; wait 28; hero keys w 13; wait 170; sbx water; sbx state; shot @D@/ankle.png;
                   wait 190; sbx water; sbx state; shot @D@/shin.png; wait 194; sbx water; sbx state;
                   shot @D@/waist.png; sbx look 36 1; wait 180; hero keys w+shift 23; sbx water;
                   shot @D@/chest.png; wait 351; sbx state; sbx water; ocean state; shot @D@/swim.png; wait 655;
                   sbx water; ocean state; hero keys w+ctrl 2.5; wait 17; sbx state; sbx water; ocean state;
                   wait 17; sbx state; sbx water; ocean state; wait 17; sbx state; sbx water; ocean state; wait 17;
                   sbx state; sbx water; ocean state; wait 17; sbx state; sbx water; ocean state; wait 17;
                   sbx state; sbx water; ocean state; wait 17; sbx state; sbx water; ocean state; wait 27;
                   sbx look 0 -16; sbx water; shot @D@/under.png; wait 27; sbx state; sbx water; wait 63;
                   sbx look 198 15; hero keys space+w 4; wait 265; sbx water; ocean state; shot @D@/return.png;
                   wait 30; sbx look 198 3; hero keys w+shift 36; wait 655; sbx water; ocean state;
                   shot @D@/towards.png; wait 515; sbx water; ocean state; shot @D@/walkout.png; wait 745;
                   sbx water; ocean state; shot @D@/land.png; wait 26;'
            ;;
        live)
            size="${SIZE:-3440x1440}"
            route='vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 11:00:00; select Earth;
                   surface -5.62 49.38 0.003 -9 210; wait 1520; ocean state; perf clear; wait 590; perf end;
                   shot @D@/sea.png; wait 36; ocean wind 24 275; ocean seek here 16 -14 240; wait 385; perf gale;
                   wait 610; perf end; ocean state; shot @D@/gale.png; wait 25; ocean natural;
                   surface -4.639498 55.479641 0.005 -32 35; wait 990; ocean seek here 2.4 -23 67; wait 495;
                   ocean state; perf reef; wait 530; perf end; shot @D@/reef.png; wait 35;
                   ocean seek here -1.55 16 253; wait 170; perf submerged; wait 545; perf end; ocean state;
                   shot @D@/under.png; wait 37; ocean seek here 2.2 -15 293; ocean kelvin 270.8; wait 315;
                   perf ice; wait 501; perf end; ocean state; shot @D@/ice.png; wait 29;'
            ;;
        steam)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.003 -11 230; wait 1355; ocean seek here -2 19 260; wait 140;
                   ocean state; shot @D@/band.png; wait 45; ocean seek here -12 55 260; wait 80; ocean state;
                   shot @D@/sun.png; wait 35; ocean seek here -16 -2 210; wait 115; ocean state;
                   shot @D@/ocean.png; wait 20; ocean seek here -48 80 250; wait 90; ocean state;
                   shot @D@/deep.png; wait 40; ocean seek here 1.9 -11 278; ocean kelvin 374.5; wait 138;
                   ocean state; shot @D@/vapour.png; wait 24; ocean kelvin 389; wait 152; ocean state;
                   shot @D@/boil.png; wait 40; ocean natural; wait 112;'
            ;;
        lighting)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 09:30:00;
                   select Earth; surface -4.639645 55.479475 0.002 -43 236; wait 1430; ocean seek here 1.4 -39 65;
                   wait 180; ocean state; shot @D@/knee.png; wait 34; ocean seek here -0.94 -29 32; wait 150;
                   ocean state; shot @D@/rays.png; wait 96; shot @D@/two.png; wait 39;
                   surface -4.639498 55.479641 0.0015 -36 35; wait 260; ocean seek here -1.55 5 76; wait 218;
                   ocean state; shot @D@/stone.png; wait 72; ocean seek here -2.4 17 260; wait 160; ocean state;
                   shot @D@/light.png; wait 45; ocean seek here -2.4 49 205; wait 86; ocean state;
                   shot @D@/sand.png; wait 72; ocean wind 8 60; ocean seek here -1.35 33 245; wait 285;
                   shot @D@/froth.png; wait 27;'
            ;;
        scale)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00; pause;
                   select Earth; surface -5.62 49.38 0.003 -9 264; wait 1290; ocean state; shot @D@/sea.png;
                   wait 45; surface -5.62 49.38 0.02 -20 264; wait 250; ocean state; shot @D@/h20.png; wait 23;
                   surface -5.62 49.38 0.12 -27 264; wait 250; ocean state; shot @D@/h120.png; wait 23;
                   surface -5.62 49.38 0.8 -42 264; wait 340; ocean state; shot @D@/h800.png; wait 23;
                   surface -5.62 49.38 1.65 -52 264; wait 340; ocean state; shot @D@/h1650.png; wait 23;
                   surface -5.62 49.38 3.05 -52 264; wait 340; ocean state; shot @D@/h3050.png; wait 23;
                   surface -5.62 49.38 4.7 -52 264; wait 340; ocean state; shot @D@/h4700.png; wait 23;
                   surface -5.62 49.38 14.5 -50 264; wait 340; ocean state; shot @D@/h14500.png; wait 23;
                   surface -5.62 49.38 125 -50 264; wait 340; ocean state; shot @D@/h125000.png; wait 23;
                   surface -5.62 49.38 785 -59 264; wait 340; ocean state; shot @D@/h785000.png; wait 23;
                   surface -5.62 49.38 4900 -66 264; wait 340; ocean state; shot @D@/h4900000.png; wait 23;
                   wait 30;'
            ;;
        rain)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; ocean wind 0.72 210; surface -5.62 49.38 0.002 -36 225; wait 1200; ocean state;
                   shot @D@/dry.png; wait 30; ocean rain 0.32; wait 95; ocean state; shot @D@/sprinkle.png;
                   wait 25; ocean rain 1; wait 135; ocean state; shot @D@/rain.png; wait 30;
                   ocean seek here 0.65 -28 72; wait 120; ocean state; shot @D@/rings.png; wait 30;
                   ocean kelvin 373.4; ocean rain 0; wait 98; ocean state; shot @D@/steam.png; wait 30;
                   ocean natural; wait 90;'
            ;;
        shower)
            route='timing real; levels 3; vclouds 2; photo 0; hud off; pointer off; fov 82; switch ShowRain on;
                   select Earth; date 2026-03-21 12:00:40; surface -2.5 41 0.003 -7 135; wait 1290; ocean state;
                   shot @D@/storm.png; wait 35; ocean seek here 1.2 -25 130; wait 380; ocean state;
                   shot @D@/drops.png; wait 30; ocean seek here -2 52 120; wait 310; ocean state;
                   shot @D@/under.png; wait 25; ocean seek here 5.2 -16 220; wait 340; ocean state;
                   shot @D@/up.png; wait 44; switch ShowRain off; wait 190; ocean state; shot @D@/off.png; wait 20;'
            ;;
        orbit)
            route='timing frame 60; hud off; pointer off; photo 0; vclouds 2; date 2026-03-21 12:00:00; pause;
                   wait 350; select Titan; surface 68.575630 45.974360 0.014 -18 180; wait 1540;
                   ocean seek here 3 -13 180; wait 150; ocean state; shot @D@/start.png; wait 26;
                   date 2026-03-23 12:00:00; wait 48; ocean seek here 4 -12 172; wait 130; ocean state;
                   shot @D@/t0.png; wait 19; date 2026-03-25 12:00:00; wait 48; ocean seek here 4 -12 172;
                   wait 130; ocean state; shot @D@/t1.png; wait 19; date 2026-03-27 12:00:00; wait 48;
                   ocean seek here 4 -12 172; wait 130; ocean state; shot @D@/t2.png; wait 19;
                   date 2026-03-29 12:00:00; wait 48; ocean seek here 4 -12 172; wait 130; ocean state;
                   shot @D@/t3.png; wait 19; date 2026-03-31 12:00:00; wait 48; ocean seek here 4 -12 172;
                   wait 130; ocean state; shot @D@/t4.png; wait 19; date 2026-04-02 12:00:00; wait 48;
                   ocean seek here 4 -12 172; wait 130; ocean state; shot @D@/t5.png; wait 19;
                   date 2026-04-04 12:00:00; wait 48; ocean seek here 4 -12 172; wait 130; ocean state;
                   shot @D@/t6.png; wait 19; date 2026-04-06 12:00:00; wait 48; ocean seek here 4 -12 172;
                   wait 130; ocean state; shot @D@/t7.png; wait 19; date 2026-03-21 12:00:00; wait 48;
                   ocean seek here 4 -12 172; wait 130; ocean state; shot @D@/t8.png; wait 19; wait 12;'
            ;;
        cycle)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; date 2026-03-21 12:00:00; pause;
                   wait 880; rs RS 8514-1792-4-961-139; wait 980; select RS 8514-1792-4-961-139 3;
                   surface -14.670048 99.752425 0.009 -12 145; wait 1235; ocean state; shot @D@/march.png; wait 26;
                   date 2026-12-23 05:47:06; wait 315; ocean state; shot @D@/dec.png; wait 19;
                   ocean seek here -3 48; wait 212; ocean state; wait 36;'
            ;;
        film)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; fov 78; date 2026-03-21 11:40:00;
                   select Earth; surface -5.62 49.38 0.014 -11 251; wait 1410; ocean seek here 1.8 -12 251;
                   wait 115; ocean state; shot @D@/air.png; wait 15; ocean sequence 180 2 @D@/movie;
                   ocean glide 169 12 -5.5 41 -22; wait 175; ocean state; wait 13; ocean glide 139 6 2.5 -8 29;
                   wait 196; ocean state; shot @D@/return.png; wait 44;'
            ;;
        cone)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280;
                   hero aim 0 -18; hero dist 30; hero cruise 118 2.1; wait 135; ocean state; hero state;
                   shot @D@/low.png; wait 5; hero aim 126 -27; wait 22; shot @D@/trail.png; wait 20;
                   hero aim 8 -10; hero cruise 580 2.3; wait 141; ocean state; hero state; shot @D@/cone.png;
                   wait 110; hero aim 58 -15; wait 154; hero state; ocean state; shot @D@/fast.png; wait 8;
                   hero aim 162 -15; wait 66; shot @D@/behind.png; wait 26; hero aim 2 -12; wait 148; ocean state;
                   shot @D@/cone2.png; wait 53; hero cruise off; hero keys ctrl 1.6; wait 100; hero state;
                   ocean state; wait 20;'
            ;;
        chemistry)
            route='timing frame 60; hud off; pointer off; vclouds 2; photo 0; date 2026-03-21 12:00:00; pause;
                   wait 800; select HIP 4569; go 300000000; wait 950; select HIP 4569 5;
                   surface 0 -63 0.085 -13 210; wait 840; ocean state; wait 5; shot @D@/hip5.png; wait 28;
                   ocean seek sea 3 -8 210; wait 480; ocean state; shot @D@/hip5view.png; wait 24;
                   select HIP 84123; go 300000000; wait 950; select HIP 84123 4; surface 0 1 0.085 -13 210;
                   wait 840; ocean state; wait 5; shot @D@/co2.png; wait 28; ocean seek sea 3 -8 210; wait 480;
                   ocean state; shot @D@/co2view.png; wait 24; select Wolf 1453; go 300000000; wait 950;
                   select Wolf 1453 5; surface -48 167 0.085 -13 210; wait 840; ocean state; wait 5;
                   shot @D@/hot.png; wait 28; ocean seek sea 3 -8 210; wait 480; ocean state; shot @D@/hotview.png;
                   wait 24; select EGGR 290; go 300000000; wait 950; select EGGR 290 2;
                   surface 0 -12 0.085 -13 210; wait 840; ocean state; wait 5; shot @D@/ice.png; wait 28;
                   ocean seek sea 3 -8 210; wait 480; ocean state; shot @D@/iceview.png; wait 24; select L 88-59;
                   go 300000000; wait 950; select L 88-59 2; surface 0 1 0.085 -13 210; wait 840; ocean state;
                   wait 5; shot @D@/warm.png; wait 28; ocean seek sea 3 -8 210; wait 480; ocean state;
                   shot @D@/warmview.png; wait 24; date 2026-05-19 12:00:00; select LP 816-60; go 300000000;
                   wait 950; select LP 816-60 7.1; surface -19.6846334 32.0053832 0.085 -13 210; wait 840;
                   ocean state; wait 5; shot @D@/n2.png; wait 28; ocean seek sea 3 -8 210; wait 480; ocean state;
                   shot @D@/n2view.png; wait 24; wait 40;'
            ;;
        nitrogen)
            route='timing frame 60; vclouds 2; hud off; pointer off; photo 0; date 2026-05-19 12:00:00; pause;
                   wait 850; select LP 816-60; go 300000000; wait 1120; select LP 816-60 7.1;
                   surface -19.6846334 32.0053832 0.17 -13 145; wait 1250; ocean state; shot @D@/high.png; wait 50;
                   ocean seek here 3.1 -13 145; wait 550; ocean state; shot @D@/day.png; wait 40;
                   ocean seek sea 2 -16; wait 660; ocean state; shot @D@/surface.png; wait 35;
                   ocean seek here -2.5 42; wait 240; ocean state; shot @D@/under.png; wait 36;'
            ;;
        gale)
            route='timing frame 60; vclouds 2; photo 0; fov 79; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.007 -14 78; wait 1210; ocean wind 24 275; wait 705;
                   ocean seek here 19 -14 76; wait 160; ocean state; shot @D@/far.png; wait 30;
                   ocean seek here 8 -8 116; wait 135; ocean state; shot @D@/near.png; wait 60;
                   ocean seek here 5 -3 190; wait 140; ocean state; shot @D@/side.png; wait 64;
                   ocean seek here 19 -57 275; wait 236; ocean state; shot @D@/air.png; wait 60; ocean wind 38 14;
                   ocean seek here 23 -12 346; wait 625; ocean state; shot @D@/wild.png; wait 52; ocean state;'
            ;;
        storms)
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; fov 78; switch ShowRain on;
                   select Earth; wait 450; date 2026-01-17 00:00:00; surface 42 169 0.021 -12 248; wait 1440;
                   ocean state; shot @D@/north.png; wait 25; ocean seek here 6 -7 248; wait 275; ocean state;
                   shot @D@/northnear.png; wait 150; ocean seek here 18 -13 163; wait 184; ocean state;
                   shot @D@/northcross.png; wait 64; date 2026-02-01 12:00:00; surface 42 -26 0.021 -12 249;
                   wait 1440; ocean state; shot @D@/azores.png; wait 25; ocean seek here 6 -7 249; wait 275;
                   ocean state; shot @D@/azoresnear.png; wait 150; ocean seek here 18 -13 164; wait 184;
                   ocean state; shot @D@/azorescross.png; wait 64; date 2026-02-13 18:00:00;
                   surface 44 -28 0.021 -12 251; wait 1440; ocean state; shot @D@/evening.png; wait 25;
                   ocean seek here 6 -7 251; wait 275; ocean state; shot @D@/eveningnear.png; wait 150;
                   ocean seek here 18 -13 166; wait 184; ocean state; shot @D@/eveningcross.png; wait 64; wait 50;'
            ;;
        onshore)
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; select Earth;
                   date 2026-03-21 09:00:00; surface -4.639678 55.479027 0.034 -14 42; wait 1350;
                   ocean wind 16 261; wait 310; ocean seek shore 1.8 -12 43; wait 1030; ocean state;
                   shot @D@/crest.png; wait 125; ocean state; shot @D@/collapse.png; wait 144; ocean state;
                   shot @D@/ebb.png; wait 123; ocean seek here 4 -29 104; wait 180; ocean state;
                   shot @D@/swash.png; wait 38; ocean seek here 9 -20 74; wait 216; ocean state; shot @D@/surf.png;
                   wait 36; ocean wind 20 206; wait 910; ocean state; shot @D@/cross.png; wait 38;'
            ;;
        crossing)
            route='timing frame 60; vclouds 2; photo 0; fov 88; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -4 225; wait 1360; ocean wind 1.7 210;
                   ocean seek here 0.31 -3 241; wait 380; ocean state; ocean sequence 168 2 @D@/movie;
                   ocean glide 310 0.22 -0.34 2 -7; wait 352; ocean state; shot @D@/wet.png; wait 27;'
            ;;
        strike)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface 0 49.38 0.28 -51 270; wait 1300; ocean wind 4 26;
                   ocean seek here 134 -25 270; wait 315; throw camera; ocean state; shot @D@/before.png; wait 20;
                   throw rock 0.005 4 Earth 0 49.3775; wait 24; throw state; ocean state; shot @D@/hit.png;
                   wait 20; throw shake; throw effects; ocean state; shot @D@/crown.png; wait 65;
                   shot @D@/plume.png; wait 160; ocean state; shot @D@/return.png; wait 240; throw state;
                   ocean state; shot @D@/last.png; wait 40; throw reset; wait 110;'
            ;;
        echo)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface 0 49.38 0.28 -51 270; wait 1300; ocean wind 4 26;
                   ocean seek here 450 -85 180; wait 315; throw camera; ocean state; shot @D@/before.png; wait 20;
                   throw rock 0.009 5 Earth; wait 11; throw state; ocean state; shot @D@/hit.png; wait 11;
                   throw shake; throw effects; ocean state; shot @D@/crown.png; wait 51; shot @D@/plume.png;
                   wait 146; ocean state; shot @D@/return.png; wait 240; throw state; ocean state;
                   shot @D@/last.png; wait 40; throw reset; wait 110;'
            ;;
        icefield)
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 13:55:00;
                   select Earth; surface -5.62 49.38 0.006 -18 275; wait 1280; pause; ocean wind 9 115;
                   ocean kelvin 270.9; ocean seek here 3 -15 275; wait 360; ocean state; shot @D@/lead.png;
                   wait 23; ocean seek here 1.6 -16 12; wait 180; ocean state; shot @D@/edge.png; wait 26;
                   ocean seek here 16 -34 242; wait 260; ocean state; shot @D@/field.png; wait 24;
                   ocean seek here -2.4 66 242; wait 210; ocean state; shot @D@/under.png; wait 36;
                   ocean seek here -4 63 16; wait 122; shot @D@/window.png; wait 36; ocean seek here -7 78 314;
                   wait 93; shot @D@/deep.png; wait 32; ocean kelvin 245; ocean seek here -1.2 48 212; wait 201;
                   ocean state; shot @D@/roof.png; wait 29; ocean seek here -4 46 212; wait 142;
                   shot @D@/basal.png; wait 36; ocean seek here -12 75 314; wait 129; shot @D@/dark.png; wait 36;
                   ocean seek here 1.45 -18 212; wait 195; ocean state; shot @D@/pack.png; wait 35;
                   ocean seek here 0.48 -32 127; wait 115; ocean state; shot @D@/near.png; wait 20; ocean natural;
                   wait 80;'
            ;;
        eclipse)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 12:00:00; wait 880;
                   rs RS 8514-928-8-5906587-54; wait 1130; select RS 8514-928-8-5906587-54 7b;
                   surface -8.656785 87.98652 3300 -88 260; wait 882; ocean state; shot @D@/above24.png; wait 30;
                   ocean seek here 55 -22 71; wait 740; shot @D@/alt55.png; wait 40; ocean seek here 3.1 -9 71;
                   wait 680; ocean state; shot @D@/sea24.png; switch EnableEclipses off; wait 125;
                   shot @D@/day.png; wait 34; switch EnableEclipses on; vclouds 0; wait 175;
                   ocean state; shot @D@/shadow.png; wait 30; ocean kelvin 349; wait 215;
                   ocean state; shot @D@/boil.png;
                   wait 30; ocean kelvin 315; wait 190; ocean state; shot @D@/warm.png; wait 60; vclouds 2;
                   wait 300; shot @D@/cloud.png; wait 40; date 2026-03-23 12:00:00; ocean natural; wait 570;
                   shot @D@/moved.png; wait 44; ocean seek here -3.3 45; wait 240; ocean state;
                   shot @D@/under24.png; wait 55; wait 25;'
            ;;
        lakes)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 12:00:00; wait 700;
                   rs RS 8514-928-8-5906586-2; wait 1130; select RS 8514-928-8-5906586-2 4.4;
                   surface -12 45 814 -68 212; wait 240; ocean seek sun; wait 940; ocean state;
                   shot @D@/above90.png; wait 30; ocean seek shore 1620 -48; wait 696; ocean seek shore 50 -30;
                   wait 635; ocean state; shot @D@/bay90.png; wait 21; ocean seek shore 3.1 -9; wait 500;
                   ocean seek shore 2.2 -6; wait 480; ocean state; shot @D@/beach90.png; wait 45;
                   ocean seek sea 55 -22; wait 740; ocean seek sea 3.1 -9; wait 680; ocean state;
                   shot @D@/sea90.png; wait 30; ocean seek here -3.3 45; wait 240; ocean state;
                   shot @D@/under90.png; wait 55; rs RS 8514-928-8-5794231-235; wait 1130;
                   select RS 8514-928-8-5794231-235 3; surface -12 45 2593 -68 212; wait 240; ocean seek sun;
                   wait 940; ocean state; shot @D@/above93.png; wait 30; ocean seek shore 1620 -48; wait 696;
                   ocean seek shore 50 -30; wait 635; ocean state; shot @D@/bay93.png; wait 21;
                   ocean seek shore 3.1 -9; wait 500; ocean seek shore 2.2 -6; wait 480; ocean state;
                   shot @D@/beach93.png; wait 45; ocean seek sea 55 -22; wait 740; ocean seek sea 3.1 -9; wait 680;
                   ocean state; shot @D@/sea93.png; wait 30; ocean seek here -3.3 45; wait 240; ocean state;
                   shot @D@/under93.png; wait 55; wait 25;'
            ;;
        presets)
            route='timing frame 60; photo 0; hud off; pointer off; date 2026-03-21 11:00:00; preset Low;
                   select Earth; surface -4.639498 55.479641 0.005 -32 35; wait 1420; ocean seek here 2.4 -13 67;
                   wait 380; ocean state; shot @D@/low.png; wait 32; switch ShowWater off; wait 8; ocean state;
                   wait 210; ocean state; shot @D@/exposed.png; wait 30; ocean seek here -2.1 12 24; wait 145;
                   ocean state; shot @D@/air.png; wait 30; switch ShowWater on; wait 6; ocean state; wait 175;
                   ocean state; shot @D@/immersed.png; wait 40; preset Ultra; wait 780; ocean state;
                   shot @D@/ultra.png; wait 46; ocean seek here 1.9 -8 253; wait 340; ocean state;
                   shot @D@/sea.png; wait 28; preset High; wait 245; ocean state; shot @D@/high.png; wait 34;'
            ;;
        sunset)
            route='vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 14:15:00; pause; select Earth;
                   surface -5.62 49.38 0.008 -7 267; wait 1550; ocean seek here 2.2 -7 266; wait 280; ocean state;
                   shot @D@/low.png; wait 44; ocean wind 18 262; ocean seek here 7 -8 265; wait 320; ocean state;
                   perf glint; wait 395; perf end; shot @D@/swell.png; wait 33; ocean seek here 8 -13 230;
                   wait 122; ocean state; shot @D@/side.png; wait 28; ocean seek here 35 -25 260; wait 185;
                   shot @D@/overview.png; wait 45; date 2026-03-21 14:36:00; ocean seek here 4.8 -4 273; wait 180;
                   ocean state; shot @D@/sunset.png; wait 40; ocean seek here 1.45 2 273; wait 160; ocean state;
                   shot @D@/face.png; wait 28;'
            ;;
        save)
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.04 0 198; wait 1375; ocean wind 3 220;
                   ocean seek here 9 -2 210; wait 140; ship; wait 55; ship nick 1 OceanProbe; shiporbit 33 12 97;
                   wait 215; ocean state; shot @D@/land.png; wait 320; ocean state; shot @D@/float.png; wait 25;'
            ;;
        restore)
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; date 2026-03-21 11:00:42;
                   select Earth; wait 1120; ship take OceanProbe; shiporbit 33 12 97; wait 540; ocean state;
                   shot @D@/restored.png; wait 120; ocean wind 13 220; wait 410; ocean state; shot @D@/ride.png;
                   wait 245; ocean state; wait 20;'
            ;;
        rollers)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; select Earth;
                   date 2026-03-21 09:00:00; surface -4.639678 55.479027 0.034 -14 42; wait 1350;
                   ocean wind 16 261; wait 310; ocean seek shore 1.8 -31 43; wait 1030; ocean state;
                   shot @D@/crest.png; wait 35; ocean seek here 1.25 -61 42; wait 45; ocean state;
                   shot @D@/thin.png; wait 48; ocean state; shot @D@/holes.png; wait 156; ocean state;
                   shot @D@/wash.png; wait 40; ocean seek here 2.45 -23 96; wait 62; ocean state;
                   shot @D@/spill.png; wait 117; shot @D@/lip.png; wait 32; ocean seek here 5 -22 64; wait 150;
                   shot @D@/forward.png; wait 128; shot @D@/return.png; wait 38;'
            ;;
        rebound)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface 0 49.38 0.28 -51 270; wait 1300; ocean wind 4 26;
                   ocean seek here 134 -25 270; wait 315; throw camera; wait 68; ocean state;
                   ocean sequence 246 2 @D@/movie; wait 32; throw rock 0.005 4 Earth 0 49.3775; wait 498;
                   ocean state; throw reset; wait 70;'
            ;;
        canyon)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 12:00:00; wait 700;
                   rs RS 8514-928-8-5906586-2; wait 1180; select RS 8514-928-8-5906586-2 4.4;
                   surface -15.8490067 -57.4844786 0.031 -21 19; wait 1550; ocean state; shot @D@/high.png;
                   wait 55; ocean seek here 1.65 -8 0; wait 90; ocean state; ocean transect 21; shot @D@/deg0.png;
                   wait 28; ocean seek here 1.65 -8 45; wait 90; ocean state; shot @D@/deg45.png; wait 28;
                   ocean seek here 1.65 -8 90; wait 90; ocean state; shot @D@/deg90.png; wait 28;
                   ocean seek here 1.65 -8 135; wait 90; ocean state; ocean transect 21; shot @D@/deg135.png;
                   wait 28; ocean seek here 1.65 -8 180; wait 90; ocean state; shot @D@/deg180.png; wait 28;
                   ocean seek here 1.65 -8 225; wait 90; ocean state; shot @D@/deg225.png; wait 28;
                   ocean seek here 1.65 -8 270; wait 90; ocean state; shot @D@/deg270.png; wait 28;
                   ocean seek here 1.65 -8 315; wait 90; ocean state; ocean transect 21; shot @D@/deg315.png;
                   wait 28; ocean seek here 360 -57 90; wait 480; ocean state; shot @D@/over.png; wait 35;'
            ;;
        ribbon)
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280;
                   hero aim 0 -21; hero dist 46; hero cruise 132 2.5; wait 162; ocean state; shot @D@/low.png;
                   wait 22; hero aim 140 -18; wait 150; shot @D@/fan.png; wait 28; hero aim 47 -19;
                   hero cruise 580 2.3; wait 201; ocean state; hero state; shot @D@/near.png; wait 55;
                   hero aim 157 -12; hero dist 92; wait 275; ocean state; shot @D@/aback.png; wait 26;
                   hero dist 190; hero aim 172 -9; wait 185; shot @D@/high.png; wait 24; hero dist 340;
                   hero aim 130 -16; wait 185; ocean state; shot @D@/far.png; wait 28; hero aim 9 -5; hero dist 24;
                   wait 178; ocean state; shot @D@/head.png; wait 50; hero cruise off; wait 25;'
            ;;
        breaker)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; select Earth;
                   date 2026-03-21 09:00:00; surface -4.639678 55.479027 0.034 -14 42; wait 1350;
                   ocean wind 16 261; wait 310; ocean seek shore 1.8 -9 79; wait 1030; ocean state; wait 187;
                   ocean seek here 2.31 -11 79; wait 37; ocean state; ocean sequence 315 2 @D@/movie;
                   ocean glide 631 9.5 1.67 -5 27; wait 655; ocean state; wait 54;'
            ;;
        plummet)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.35 -6 180; wait 1400; mods on viltrumite; wait 300;
                   hero aim 105 -17; hero dist 41; hero keys space 2; wait 107; ocean state;
                   ocean sequence 195 2 @D@/movie; wait 20; hero keys ctrl 1.8; wait 41; hero state; wait 6;
                   hero state; wait 5; hero state; wait 3; hero state; ocean state; wait 3; hero state; wait 3;
                   hero state; ocean state; wait 5; hero state; wait 9; hero state; wait 33; hero state;
                   ocean state; wait 132; hero aim 24 -32; wait 157; ocean state; wait 22;'
            ;;
        amber)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 12:00:00; wait 700;
                   rs RS 8514-928-8-5794231-235; wait 1180; select RS 8514-928-8-5794231-235 3;
                   surface -53.2739473 -143.4553966 0.031 -21 275; wait 1550; ocean seek here 4 -12 275; wait 320;
                   ocean state; ocean sequence 180 2 @D@/movie; ocean glide 360 10 1.45 -3 36; wait 400;
                   ocean state;'
            ;;
        ravine)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 12:00:00; wait 700;
                   rs RS 8514-928-8-5906586-2; wait 1180; select RS 8514-928-8-5906586-2 4.4;
                   surface -15.8490067 -57.4844786 0.031 -21 19; wait 1550; ocean seek here 5.8 -18 126; wait 320;
                   ocean state; ocean sequence 180 2 @D@/movie; ocean glide 360 19 1.47 -1 -36; wait 400;
                   ocean state;'
            ;;
        measure)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; vclouds 2; photo 0; fov 79; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.007 -14 78; wait 1210; ocean state; wait 60;
                   ocean seek here 2.7 -9 15; wait 109; ocean state; shot @D@/swell.png; wait 45;
                   ocean wind 9.1 255; wait 485; ocean state; shot @D@/normal.png; wait 245; ocean wind 24 14;
                   wait 640; ocean seek here 15 -12 264; wait 151; ocean state; shot @D@/storm.png; wait 45;
                   ocean glide 335 218 8 2 20; wait 355; ocean state; shot @D@/windward.png; wait 47;
                   ocean wind 38 19; wait 720; ocean seek here 24 -16 20; wait 197; ocean state; shot @D@/wild.png;
                   wait 144; ocean state;'
            ;;
        flyby)
            size="${SIZE:-3440x1440}"
            route='photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00; select Earth;
                   surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280; hero aim 0 -18;
                   hero dist 30; hero cruise 118 2.1; wait 160; perf coast_wake; wait 425; perf end; ocean state;
                   hero cruise 580 2.3; wait 150; perf mach_wake; wait 525; perf end; ocean state;
                   shot @D@/low.png; wait 25; hero aim 58 -15; wait 107; perf side_wake; wait 421; perf end;
                   hero state; ocean state; shot @D@/fast.png; wait 38; hero cruise off;'
            ;;
        camera)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.025 -11 180; wait 1370; ocean wind 0.3 180; wait 731;
                   ocean seek here -0.23 5 148; wait 86; ocean state; shot @D@/below.png; wait 25;
                   ocean impact 380 0; ocean state; wait 2; ocean state; shot @D@/hole.png; wait 9; ocean state;
                   shot @D@/sides.png; wait 23; ocean state; shot @D@/close.png; wait 19; ocean state;
                   shot @D@/collapse.png; wait 42; ocean state; shot @D@/flood.png; wait 83; ocean state;
                   shot @D@/turbulent.png; wait 144; ocean state; shot @D@/after.png; wait 20;'
            ;;
        clap)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280;
                   hero aim 35 -17; hero dist 25; wait 90; hero keys ctrl 0.73; wait 196; ocean state; hero state;
                   shot @D@/above.png; wait 52; hero keys rmb 2; wait 110; hero state; shot @D@/charge.png;
                   wait 20; hero state; ocean state; shot @D@/burst.png; wait 15; ocean state; shot @D@/lift.png;
                   wait 22; hero state; ocean state; shot @D@/throw.png; wait 45; ocean state; shot @D@/crest.png;
                   wait 92; ocean state; shot @D@/foam.png; wait 45;'
            ;;
        gun)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 240;
                   sbx walk -5.62 49.38 100; wait 1690; ocean wind 2 180; wait 195; sbx water; sbx look 14 -4;
                   sbx weapon 4; wait 111; hero keys lmb 0.18; wait 8; ocean state; shot @D@/entry.png; wait 45;
                   sbx water; hero keys ctrl 0.82; wait 58; sbx look 12 61; sbx water; wait 12; hero keys lmb 0.16;
                   wait 10; ocean state; sbx water; shot @D@/exit.png; wait 38; sbx look 10 -61;
                   hero keys ctrl 2.4; wait 139; sbx water; hero keys lmb 0.22; wait 15; sbx water;
                   shot @D@/deep.png; wait 30; hero keys space 6; wait 370; sbx water; sbx weapon 6; sbx look 4 -3;
                   wait 116; hero keys lmb 0.4; wait 14; ocean state; sbx water; shot @D@/pellets.png; wait 51;
                   ocean state; wait 22;'
            ;;
        lakefilm)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Titan; surface 68.575630 45.974360 0.018 -14 166; wait 1610; ocean seek here 4.5 -12 168;
                   wait 90; ocean state; ocean sequence 284 2 @D@/movie; ocean glide 221 11 0.9 -3 16; wait 236;
                   ocean state; ocean glide 134 6 -2.4 38 8; wait 144; ocean state; ocean glide 166 9 2.8 -6 -27;
                   wait 208; ocean state;'
            ;;
        wood)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; select Earth;
                   ocean wind 0.8 231; sbx walk -5.62 49.38 100; wait 1685; sbx look 0 -9; sbx water; ocean state;
                   shot @D@/tread.png; wait 35; sbx spawn wood_crate001a; wait 240; sbx water; sbx props;
                   shot @D@/crate.png; wait 260; sbx water; ocean state; sbx look 32 -9; sbx spawn oildrum001;
                   wait 285; sbx water; shot @D@/drum.png; wait 285; sbx water; ocean state; sbx look 78 -7;
                   sbx spawn cinderblock01a; wait 145; sbx water; sbx props; shot @D@/sink.png; wait 160;
                   sbx water; ocean state; hero keys ctrl 1.55; wait 100; sbx look 224 34; wait 41; sbx water;
                   ocean state; shot @D@/look.png; wait 47; hero keys space 5; wait 320; sbx water; ocean state;
                   shot @D@/back.png; wait 25;'
            ;;
        drift)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; select Titan;
                   ocean wind 1.7 145; sbx walk 68.575630 45.974360 179; wait 1685; sbx look 0 -9; sbx water;
                   ocean state; shot @D@/tread.png; wait 35; sbx spawn wood_crate001a; wait 240; sbx water;
                   sbx props; shot @D@/crate.png; wait 260; sbx water; ocean state; sbx look 32 -9;
                   sbx spawn oildrum001; wait 285; sbx water; shot @D@/drum.png; wait 285; sbx water; ocean state;
                   sbx look 78 -7; sbx spawn cinderblock01a; wait 145; sbx water; sbx props; shot @D@/sink.png;
                   wait 160; sbx water; ocean state; hero keys ctrl 1.55; wait 100; sbx look 224 34; wait 41;
                   sbx water; ocean state; shot @D@/look.png; wait 47; hero keys space 5; wait 320; sbx water;
                   ocean state; shot @D@/back.png; wait 25;'
            ;;
        delta)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; sbx fly; wait 29;
                   rs RS 8514-928-8-5906586-2; wait 1480; select RS 8514-928-8-5906586-2 4.4; ocean wind 0.8 231;
                   sbx walk -15.8494420 -57.4846511 126; wait 1685; sbx look 0 -9; sbx water; ocean state;
                   shot @D@/tread.png; wait 35; sbx spawn wood_crate001a; wait 240; sbx water; sbx props;
                   shot @D@/crate.png; wait 260; sbx water; ocean state; sbx look 32 -9; sbx spawn oildrum001;
                   wait 285; sbx water; shot @D@/drum.png; wait 285; sbx water; ocean state; sbx look 78 -7;
                   sbx spawn cinderblock01a; wait 145; sbx water; sbx props; shot @D@/sink.png; wait 160;
                   sbx water; ocean state; hero keys ctrl 2.65; wait 100; sbx look 224 34; wait 41; sbx water;
                   ocean state; shot @D@/look.png; wait 47; hero keys space+shift 6; wait 390; sbx water;
                   ocean state; shot @D@/back.png; wait 25;'
            ;;
        mineral)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; sbx fly; wait 29;
                   rs RS 8514-928-8-5794231-235; wait 1480; select RS 8514-928-8-5794231-235 3; ocean wind 0.8 231;
                   sbx walk -53.2739473 -143.4553966 275; wait 1685; sbx look 0 -9; sbx water; ocean state;
                   shot @D@/tread.png; wait 35; sbx spawn wood_crate001a; wait 240; sbx water; sbx props;
                   shot @D@/crate.png; wait 260; sbx water; ocean state; sbx look 32 -9; sbx spawn oildrum001;
                   wait 285; sbx water; shot @D@/drum.png; wait 285; sbx water; ocean state; sbx look 78 -7;
                   sbx spawn cinderblock01a; wait 145; sbx water; sbx props; shot @D@/sink.png; wait 160;
                   sbx water; ocean state; hero keys ctrl 1.55; wait 100; sbx look 224 34; wait 41; sbx water;
                   ocean state; shot @D@/look.png; wait 47; hero keys space 5; wait 320; sbx water; ocean state;
                   shot @D@/back.png; wait 25;'
            ;;
        floe)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 13:55:00;
                   select Earth; surface -5.62 49.38 0.006 -18 275; wait 1280; ocean wind 9 115;
                   ocean kelvin 270.9; ocean seek here 12 -25 257; wait 360; ocean state;
                   ocean sequence 201 2 @D@/movie; ocean glide 402 19 2.3 -9 -17; wait 450; ocean state;'
            ;;
        dunk)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; select Titan;
                   ocean wind 1.7 145; sbx fly; wait 50; surface 68.575630 45.974360 0.009 -42 173; wait 1450;
                   ocean seek here 31.3 -51 165; wait 128; ocean state; sbx walk; wait 101; sbx water;
                   shot @D@/drop.png; wait 230; sbx water; ocean state; wait 59; sbx water; ocean state;
                   shot @D@/last.png; wait 24; sbx water; shot @D@/surface.png; wait 10; sbx water; ocean state;
                   wait 38; sbx water; shot @D@/under.png; wait 79; sbx water; ocean state; wait 140; sbx water;
                   hero keys shift+space 16; wait 950; sbx water; ocean state; shot @D@/titan.png; wait 18;'
            ;;
        bubbles)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 240;
                   sbx walk -5.62 49.38 100; wait 1690; ocean wind 2 180; wait 195; sbx water; sbx look 14 -15;
                   sbx weapon 4; wait 130; hero keys ctrl 2.9; wait 175; sbx look 6 4; sbx water; ocean state;
                   ocean sequence 180 1 @D@/movie; wait 12; hero keys lmb 0.14; wait 6; ocean state; wait 10;
                   sbx look 20 -2; wait 37; sbx water; hero keys lmb 0.14; wait 8; ocean state; wait 3;
                   sbx look 6 -1; wait 37; hero keys lmb 0.14; wait 15; ocean state; wait 9; sbx look 6 46;
                   wait 43; sbx water; wait 28; ocean state; wait 13;'
            ;;
        bend)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 12:00:00; wait 700; sbx fly; wait 29;
                   rs RS 8514-928-8-5906586-2; wait 1480; select RS 8514-928-8-5906586-2 4.4; ocean wind 0.8 231;
                   sbx walk -15.8490067 -57.4844786 126; wait 1685; sbx look 0 -9; sbx water; ocean state;
                   shot @D@/tread.png; wait 35; sbx spawn wood_crate001a; wait 240; sbx water; sbx props;
                   shot @D@/crate.png; wait 260; sbx water; ocean state; sbx look 32 -9; sbx spawn oildrum001;
                   wait 285; sbx water; shot @D@/drum.png; wait 285; sbx water; ocean state; sbx look 78 -7;
                   sbx spawn cinderblock01a; wait 145; sbx water; sbx props; shot @D@/sink.png; wait 160;
                   sbx water; ocean state; hero keys ctrl 1.55; wait 100; sbx look 224 34; wait 41; sbx water;
                   ocean state; shot @D@/look.png; wait 47; hero keys space 5; wait 320; sbx water; ocean state;
                   shot @D@/back.png; wait 25;'
            ;;
        incoming)
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; date 2026-01-17 00:00:00; pause;
                   select Earth; surface 42 169 0.012 -19 260; ocean wind 0; wait 1630; ocean state;
                   shot @D@/north.png; wait 55; date 2026-01-14 00:00:00; wait 79; ocean state; shot @D@/d14.png;
                   wait 25; date 2026-01-15 00:00:00; wait 79; ocean state; shot @D@/d15.png; wait 25;
                   date 2026-01-16 00:00:00; wait 79; ocean state; shot @D@/d16.png; wait 25;
                   date 2026-01-18 00:00:00; wait 79; ocean state; shot @D@/d18.png; wait 25;
                   date 2026-01-19 00:00:00; wait 79; ocean state; shot @D@/d19.png; wait 25;
                   date 2026-01-20 00:00:00; wait 79; ocean state; shot @D@/d20.png; wait 25;
                   date 2026-01-17 00:00:00; wait 79; ocean state; shot @D@/d17.png; wait 25; ocean wind 18 90;
                   wait 190; ocean state; shot @D@/east.png; wait 30; ocean wind 18 270; wait 193; ocean state;
                   shot @D@/west.png; wait 39; ocean wind 0; wait 177; ocean state; shot @D@/calm.png; wait 54;'
            ;;
        cloudrange)
            # Ascend over southeast Australia and return through the same cloud deck.
            size="${SIZE:-1720x720}"
            route='timing frame 60; pause; photo 0; hud off; pointer off; vclouds 2; date 2026-12-24 02:58:55;
                   select Earth; fov 41.957; wait 240; surface -39 156 1900 -51 353; wait 980; shot @D@/c0_1900.png;
                   wait 18; surface -39 156 2200 -51 353; wait 68; shot @D@/c1_2200.png; wait 18;
                   surface -39 156 2400 -51 353; wait 68; shot @D@/c2_2400.png; wait 18; surface -39 156 2500 -51 353;
                   wait 68; shot @D@/c3_2500.png; wait 18; surface -39 156 2620 -51 353; wait 68;
                   shot @D@/c4_2620.png; wait 18; surface -39 156 2700 -51 353; wait 68; shot @D@/c5_2700.png;
                   wait 18; surface -39 156 2800 -51 353; wait 68; shot @D@/c6_2800.png; wait 18;
                   surface -39 156 2900 -51 353; wait 68; shot @D@/c7_2900.png; wait 18; surface -39 156 3150 -51 353;
                   wait 68; shot @D@/c8_3150.png; wait 18; surface -39 156 3700 -51 353; wait 68;
                   shot @D@/c9_3700.png; wait 18; surface -39 156 6500 -51 353; wait 68; shot @D@/c10_6500.png;
                   wait 18; surface -39 156 10100 -51 353; wait 68; shot @D@/c11_10100.png; wait 18;
                   surface -39 156 12500 -51 353; wait 68; shot @D@/c12_12500.png; wait 18;
                   surface -39 156 2400 -51 353; wait 68; shot @D@/c13_2400.png; wait 18;'
            ;;
        foamzoom|surfzoom)
            # Fly through a breaker. Freeze it and examine the same shoal at three heights.
            size="${SIZE:-1720x720}"
            if [[ "$scenario" == foamzoom ]]; then export SE_OCEAN_CAPS=1; fi
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; fov 65; date 2026-03-21 09:00:00;
                   select Earth; surface -4.63960 55.479385 0.068 -89.8 0; wait 810; ocean wind 10 236; wait 690;
                   ocean seek here 52 -89.8 0; wait 330; ocean state; shot @D@/a.png; wait 55; shot @D@/b.png;
                   wait 90; ocean state; shot @D@/c.png; wait 36; ocean seek here 19 -42 233; wait 148; ocean state;
                   shot @D@/d.png; wait 35; ocean glide 175 -67 21 -20; wait 187; ocean state; shot @D@/e.png;
                   wait 50; ocean glide 240 67 12 -34; wait 80; shot @D@/f.png; wait 76; ocean state; shot @D@/g.png;
                   wait 87; ocean state; shot @D@/h.png; wait 55; ocean seek here 42 -89.8 0; wait 191; ocean state;
                   shot @D@/i.png; wait 25; pause; ocean seek here 70 -89.8 0; wait 70; shot @D@/j.png; wait 24;
                   ocean seek here 19 -89.8 0; wait 69; shot @D@/k.png; wait 38; ocean seek here 9 -89.8 0; wait 70;
                   shot @D@/l.png; wait 30;'
            ;;
        caps)
            size="1224x768"
            export SE_OCEAN_CAPS=1
            route='vclouds 2; photo 0; hud off; pointer off; timing frame 60; fov 70; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.132 -85 157; wait 1503; ocean seek here 146 -89 157;
                   wait 84; ocean wind 4 265; wait 375; ocean state; ocean sequence 12 39 @D@/w4;
                   ocean glide 468 1790 146 -89 32; wait 480; ocean state; ocean wind 8 265; wait 375; ocean state;
                   ocean sequence 12 39 @D@/w8; ocean glide 468 1790 146 -89 -32; wait 480; ocean state;
                   ocean wind 12 265; wait 375; ocean state; ocean sequence 12 39 @D@/w12;
                   ocean glide 468 1790 146 -89 32; wait 480; ocean state; ocean wind 16 265; wait 375;
                   ocean state; ocean sequence 12 39 @D@/w16; ocean glide 468 1790 146 -89 -32; wait 480;
                   ocean state; ocean wind 20 265; wait 375; ocean state; ocean sequence 12 39 @D@/w20;
                   ocean glide 468 1790 146 -89 32; wait 480; ocean state; ocean wind 24 265; wait 375;
                   ocean state; ocean sequence 12 39 @D@/w24; ocean glide 468 1790 146 -89 -32; wait 480;
                   ocean state; ocean wind 30 265; wait 375; ocean state; ocean sequence 12 39 @D@/w30;
                   ocean glide 468 1790 146 -89 32; wait 480; ocean state; ocean wind 38 265; wait 375;
                   ocean state; ocean sequence 12 39 @D@/w38; ocean glide 468 1790 146 -89 -32; wait 480;
                   ocean state; ocean wind 50 265; wait 375; ocean state; ocean sequence 12 39 @D@/w50;
                   ocean glide 468 1790 146 -89 32; wait 480; ocean state; wait 60;'
            ;;
        altitude)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; fov 76; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.496 -45 285; ocean wind 24 266; wait 1420;
                   ocean seek here 80 -89.8 161; wait 174; ocean state; shot @D@/h80.png; wait 40;
                   ocean seek here 218 -89.8 161; wait 174; ocean state; shot @D@/h218.png; wait 40;
                   ocean seek here 514 -89.8 161; wait 174; ocean state; shot @D@/h514.png; wait 40;
                   ocean seek here 795 -89.8 161; wait 174; ocean state; shot @D@/h795.png; wait 40;
                   ocean seek here 1280 -89.8 161; wait 174; ocean state; shot @D@/h1280.png; wait 40;
                   ocean seek here 2400 -89.8 161; wait 174; ocean state; shot @D@/h2400.png; wait 40;
                   ocean seek here 4400 -89.8 161; wait 174; ocean state; shot @D@/h4400.png; wait 40;
                   ocean seek here 9200 -89.8 161; wait 174; ocean state; shot @D@/h9200.png; wait 40;'
            ;;
        climb)
            size="${SIZE:-2160x1080}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; fov 76; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.496 -45 285; ocean wind 16 256; wait 1452;
                   ocean seek here 10 -13 201; wait 219; ocean state; shot @D@/eye.png; wait 37;
                   ocean seek here 62 -33 225; wait 67; ocean state; shot @D@/up.png; wait 35;
                   ocean seek here 280 -56 275; wait 77; ocean state; shot @D@/medium.png; wait 32;
                   ocean seek here 1010 -47 175; wait 148; ocean state; shot @D@/high.png; wait 41;
                   ocean seek here 3500 -69 284; wait 200; ocean state; shot @D@/higher.png; wait 48;
                   ocean seek here 8100 -51 196; wait 232; ocean state; shot @D@/flight.png; wait 45;'
            ;;
        spindrift)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; vclouds 2; photo 0; fov 79; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.007 -14 78; wait 1210; ocean wind 36 275; wait 820;
                   ocean seek here 3.1 -4 84; wait 77; ocean state; perf squall; wait 340; perf end; ocean state;
                   shot @D@/broken.png; wait 45; ocean seek here 13 -9 102; wait 46; ocean state;
                   shot @D@/crest.png; wait 56; ocean seek here 8 -12 178; wait 25; ocean state; shot @D@/side.png;
                   wait 72; ocean seek here 1.5 -2 218; wait 23; ocean state; shot @D@/wind.png; wait 162;
                   ocean state; shot @D@/wash.png; wait 36; ocean seek here 19 -48 63; wait 27; ocean state;
                   shot @D@/view.png; wait 91; ocean seek here 8 -3 273; wait 17; ocean state; shot @D@/sun.png;
                   wait 150; ocean wind 5.5 16; wait 1040; ocean seek here 2 -7 273; wait 81; ocean state;
                   perf respite; wait 370; perf end; shot @D@/rest.png; wait 35; ocean state;'
            ;;
        pole)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; fov 75; date 2026-06-21 12:00:00;
                   select Earth; surface 89.999790 57.3 0.009 -25 0; wait 1380; ocean kelvin 291; wait 570;
                   ocean seek here 4.5 -20 0; wait 71; ocean state; shot @D@/north.png; wait 28;
                   ocean sequence 192 1 @D@/movie; ocean glide 192 46.8 4.5 -20; wait 37; ocean state; wait 47;
                   ocean state; wait 11; ocean state; wait 3; ocean state; wait 8; ocean state; wait 50;
                   ocean state; wait 85; ocean state; shot @D@/south.png; wait 32; ocean natural; wait 360;
                   ocean state; shot @D@/frozen.png; wait 25;'
            ;;
        dateline)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; fov 75; date 2026-03-21 00:00:00;
                   select Earth; surface -9.5 179.999783 0.01 -26 90; wait 1430; ocean wind 12.4 272; wait 451;
                   ocean seek here 6.0 -21 90; wait 64; ocean state; shot @D@/west.png; wait 17;
                   ocean sequence 192 1 @D@/movie; ocean glide 192 47.6 6.0 -21; wait 64; ocean state; wait 28;
                   ocean state; wait 8; ocean state; wait 30; ocean state; wait 86; ocean state; shot @D@/east.png;
                   wait 14;'
            ;;
        face)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; fov 75; date 2026-03-21 20:30:00;
                   select Earth; surface -6.61 -135.000215 0.01 -26 90; wait 1430; ocean wind 12.4 272; wait 451;
                   ocean seek here 6.0 -21 90; wait 64; ocean state; shot @D@/west.png; wait 17;
                   ocean sequence 192 1 @D@/movie; ocean glide 192 47.6 6.0 -21; wait 64; ocean state; wait 28;
                   ocean state; wait 8; ocean state; wait 30; ocean state; wait 86; ocean state; shot @D@/east.png;
                   wait 14;'
            ;;
        polarice)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; fov 75; date 2026-06-21 12:00:00;
                   select Earth; surface 89.999790 57.3 0.009 -25 0; wait 1380; ocean kelvin 270.82;
                   ocean wind 9.2 256; wait 570; ocean seek here 4.5 -20 0; wait 71; ocean state;
                   shot @D@/north.png; wait 28; ocean sequence 192 1 @D@/movie; ocean glide 192 46.8 4.5 -20;
                   wait 37; ocean state; wait 47; ocean state; wait 11; ocean state; wait 3; ocean state; wait 8;
                   ocean state; wait 50; ocean state; wait 85; ocean state; shot @D@/south.png; wait 32;
                   ocean natural; wait 360; ocean state; shot @D@/frozen.png; wait 25;'
            ;;
        polarwind)
            export SE_OCEAN_VERIFY=12
            route='timing frame 60; photo 0; hud off; pointer off; vclouds 2; fov 75; date 2026-06-21 12:00:00;
                   select Earth; surface 89.999790 57.3 0.009 -25 0; wait 1380; ocean kelvin 291;
                   ocean wind 16.4 145; wait 570; ocean seek here 4.5 -20 0; wait 71; ocean state;
                   shot @D@/north.png; wait 28; ocean sequence 192 1 @D@/movie; ocean glide 192 46.8 4.5 -20;
                   wait 37; ocean state; wait 47; ocean state; wait 11; ocean state; wait 3; ocean state; wait 8;
                   ocean state; wait 50; ocean state; wait 85; ocean state; shot @D@/south.png; wait 32;
                   ocean natural; wait 360; ocean state; shot @D@/frozen.png; wait 25;'
            ;;
        endurance)
            size="${SIZE:-3440x1440}"
            route='vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 11:00:00; select Earth; ocean natural;
                   surface -5.62 49.38 0.003 -9 210; wait 1630; ocean state; perf clear1; wait 751; perf end;
                   ocean wind 31 275; ocean seek here 17 -11 229; wait 367; ocean state; perf storm1;
                   ocean glide 730 420 9 -7 -16; wait 767; perf end; ocean state; shot @D@/gale1.png; wait 34;
                   ocean natural; surface -4.639498 55.479641 0.005 -32 35; wait 914; ocean seek here 2.4 -23 67;
                   wait 370; ocean state; perf reef1; wait 596; perf end; ocean glide 213 0 -1.79 8 159; wait 234;
                   ocean state; perf dive1; wait 620; perf end; ocean state; shot @D@/dive1.png; wait 36;
                   ocean seek here 2.5 -15 293; ocean kelvin 270.8; wait 357; perf ice1; wait 637; perf end;
                   ocean state; shot @D@/ice1.png; wait 31; ocean natural; surface -5.62 49.38 0.003 -9 210;
                   wait 810; ocean state; perf clear2; wait 751; perf end; ocean wind 31 275;
                   ocean seek here 17 -11 229; wait 367; ocean state; perf storm2; ocean glide 730 420 9 -7 -16;
                   wait 767; perf end; ocean state; shot @D@/gale2.png; wait 34; ocean natural;
                   surface -4.639498 55.479641 0.005 -32 35; wait 914; ocean seek here 2.4 -23 67; wait 370;
                   ocean state; perf reef2; wait 596; perf end; ocean glide 213 0 -1.79 8 159; wait 234;
                   ocean state; perf dive2; wait 620; perf end; ocean state; shot @D@/dive2.png; wait 36;
                   ocean seek here 2.5 -15 293; ocean kelvin 270.8; wait 357; perf ice2; wait 637; perf end;
                   ocean state; shot @D@/ice2.png; wait 31; ocean natural; surface -5.62 49.38 0.003 -9 210;
                   wait 810; ocean state; perf clear3; wait 751; perf end; ocean wind 31 275;
                   ocean seek here 17 -11 229; wait 367; ocean state; perf storm3; ocean glide 730 420 9 -7 -16;
                   wait 767; perf end; ocean state; shot @D@/gale3.png; wait 34; ocean natural;
                   surface -4.639498 55.479641 0.005 -32 35; wait 914; ocean seek here 2.4 -23 67; wait 370;
                   ocean state; perf reef3; wait 596; perf end; ocean glide 213 0 -1.79 8 159; wait 234;
                   ocean state; perf dive3; wait 620; perf end; ocean state; shot @D@/dive3.png; wait 36;
                   ocean seek here 2.5 -15 293; ocean kelvin 270.8; wait 357; perf ice3; wait 637; perf end;
                   ocean state; shot @D@/ice3.png; wait 31; ocean natural; surface -5.62 49.38 0.003 -9 210;
                   wait 810; ocean state; perf clear4; wait 751; perf end; ocean wind 31 275;
                   ocean seek here 17 -11 229; wait 367; ocean state; perf storm4; ocean glide 730 420 9 -7 -16;
                   wait 767; perf end; ocean state; shot @D@/gale4.png; wait 34; ocean natural;
                   surface -4.639498 55.479641 0.005 -32 35; wait 914; ocean seek here 2.4 -23 67; wait 370;
                   ocean state; perf reef4; wait 596; perf end; ocean glide 213 0 -1.79 8 159; wait 234;
                   ocean state; perf dive4; wait 620; perf end; ocean state; shot @D@/dive4.png; wait 36;
                   ocean seek here 2.5 -15 293; ocean kelvin 270.8; wait 357; perf ice4; wait 637; perf end;
                   ocean state; shot @D@/ice4.png; wait 31; ocean natural; wait 53;'
            ;;
        reefglide)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; fov 79; date 2026-03-21 11:00:00;
                   select Earth; surface -4.639498 55.479641 0.005 -24 49; wait 1580; ocean seek here 1.42 -21 55;
                   wait 540; ocean state; ocean sequence 270 2 @D@/movie; ocean glide 152 4.3 -1.57 -17 16;
                   wait 168; ocean state; ocean glide 198 4.7 -2.05 51 155; wait 216; ocean state;
                   ocean glide 141 3 1.25 -8 34; wait 198; ocean state;'
            ;;
        northpacific)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; fov 78; switch ShowRain on;
                   select Earth; wait 450; date 2026-01-17 00:00:00; surface 42 169 0.021 -12 248; wait 1440;
                   ocean state; ocean seek here 8.4 -8 241; wait 216; ocean sequence 210 2 @D@/movie;
                   ocean glide 420 39 4 -2 24; wait 452; ocean state;'
            ;;
        suntrack)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 14:35:40;
                   select Earth; surface -5.62 49.38 0.008 -7 267; wait 1550; ocean seek here 2.2 -7 266; wait 280;
                   ocean state; ocean wind 9 257; wait 540; ocean state; ocean sequence 180 2 @D@/movie;
                   ocean glide 360 9 1.03 0 12; wait 409; ocean state;'
            ;;
        lowpass)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280;
                   hero aim 28 -11; hero dist 18; hero cruise 108 1.6; wait 98; ocean state;
                   ocean sequence 215 2 @D@/movie; wait 34; hero aim 58 -8; wait 95; hero cruise 325 1.72; wait 42;
                   hero aim 149 -10; hero dist 40; wait 119; hero cruise 580 2.5; wait 22; ocean state; wait 165;
                   hero cruise off; wait 90;'
            ;;
        westerly)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; fov 79; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.007 -14 78; wait 1210; ocean wind 24 275; wait 705;
                   ocean seek here 14 -11 76; wait 160; ocean state; ocean sequence 192 2 @D@/movie;
                   ocean glide 385 16 7.3 -3 26; wait 445; ocean state;'
            ;;
        windward)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 13:33:00;
                   select Earth; surface -5.62 49.38 0.008 -7 257; wait 1395; ocean wind 15 142; wait 678;
                   ocean seek here 4.61 -9 257; wait 151; ocean state; ocean sequence 227 2 @D@/movie;
                   ocean glide 450 65 2.71 -3 -30; wait 494; ocean state;'
            ;;
        forecast)
            export SE_WIKI_OPEN=1
            size="${SIZE:-1680x900}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-03-21 11:00:00; pause; select Earth;
                   surface -5.62 49.38 0.008 -7 267; wait 1510; ocean seek here 1.6 -6 265; wait 205; ocean state;
                   shot @D@/overview.png; wait 32; uiclick 435 94 down; wait 5; uiclick 435 94 up; wait 65;
                   ocean state; shot @D@/chart.png; wait 39; date 2026-03-21 17:00:00;
                   surface -5.62 49.38 0.004 -7 267; wait 82; ocean state; shot @D@/ahead1.png; wait 28;
                   date 2026-03-21 23:00:00; surface -5.62 49.38 0.004 -7 267; wait 82; ocean state;
                   shot @D@/ahead2.png; wait 28; date 2026-03-22 05:00:00; surface -5.62 49.38 0.004 -7 267;
                   wait 82; ocean state; shot @D@/ahead3.png; wait 28; date 2026-03-22 11:00:00;
                   surface -5.62 49.38 0.004 -7 267; wait 82; ocean state; shot @D@/ahead4.png; wait 28;'
            ;;
        shorttide)
            export SE_WIKI_OPEN=1
            size="${SIZE:-1680x900}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-03-21 11:00:00; pause; select Earth;
                   surface -5.62 49.38 0.008 -7 267; wait 1510; ocean seek here 1.6 -6 265; wait 205; ocean state;
                   shot @D@/overview.png; wait 32; uiclick 435 94 down; wait 5; uiclick 435 94 up; wait 62;
                   uiclick 648 220 down; wait 5; uiclick 648 220 up; wait 53; ocean state; shot @D@/chart.png;
                   wait 39; date 2026-03-21 12:30:00; surface -5.62 49.38 0.004 -7 267; wait 82; ocean state;
                   shot @D@/ahead1.png; wait 28; date 2026-03-21 14:00:00; surface -5.62 49.38 0.004 -7 267;
                   wait 82; ocean state; shot @D@/ahead2.png; wait 28; date 2026-03-21 15:30:00;
                   surface -5.62 49.38 0.004 -7 267; wait 82; ocean state; shot @D@/ahead3.png; wait 28;
                   date 2026-03-21 17:00:00; surface -5.62 49.38 0.004 -7 267; wait 82; ocean state;
                   shot @D@/ahead4.png; wait 28;'
            ;;
        longtide)
            export SE_WIKI_OPEN=1
            size="${SIZE:-1680x900}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-03-21 11:00:00; pause; select Earth;
                   surface -5.62 49.38 0.008 -7 267; wait 1510; ocean seek here 1.6 -6 265; wait 205; ocean state;
                   shot @D@/overview.png; wait 32; uiclick 435 94 down; wait 5; uiclick 435 94 up; wait 62;
                   uiclick 725 220 down; wait 5; uiclick 725 220 up; wait 53; ocean state; shot @D@/chart.png;
                   wait 39; date 2026-03-22 05:00:00; surface -5.62 49.38 0.004 -7 267; wait 82; ocean state;
                   shot @D@/ahead1.png; wait 28; date 2026-03-22 23:00:00; surface -5.62 49.38 0.004 -7 267;
                   wait 82; ocean state; shot @D@/ahead2.png; wait 28; date 2026-03-23 17:00:00;
                   surface -5.62 49.38 0.004 -7 267; wait 82; ocean state; shot @D@/ahead3.png; wait 28;
                   date 2026-03-24 11:00:00; surface -5.62 49.38 0.004 -7 267; wait 82; ocean state;
                   shot @D@/ahead4.png; wait 28;'
            ;;
        titaninfo)
            export SE_WIKI_OPEN=1
            size="${SIZE:-1680x900}"
            route='timing frame 60; photo 0; vclouds 2; pointer off; date 2026-03-21 11:00:00; pause; select Titan;
                   surface 68.575630 45.974360 0.018 -14 166; wait 1610; ocean seek here 4.5 -12 168; wait 90;
                   ocean state; shot @D@/overview.png; wait 40; uiclick 435 94 down; wait 5; uiclick 435 94 up;
                   wait 56; ocean state; shot @D@/chart.png; wait 35; ocean seek here -7.5 38 166; wait 152;
                   ocean state; shot @D@/deep.png; wait 41; select Moon; surface 0 61 0.2 -10 240; wait 730;
                   ocean state; shot @D@/rock.png; wait 23;'
            ;;
        worldinfo)
            export SE_WIKI_OPEN=1
            size="${SIZE:-1680x900}"
            route='timing frame 60; photo 0; pointer off; vclouds 2; date 2026-03-21 12:00:00; pause; wait 880;
                   rs RS 8514-1792-4-961-139; wait 980; select RS 8514-1792-4-961-139 3;
                   surface -14.670048 99.752425 0.009 -12 145; wait 1235; ocean state; shot @D@/overview.png;
                   wait 40; uiclick 435 94 down; wait 5; uiclick 435 94 up; wait 56; ocean state;
                   shot @D@/chart.png; wait 60; ocean seek here -16.5 24 225; wait 150; ocean state;
                   shot @D@/dive.png; wait 48;'
            ;;
        phases)
            size="${SIZE:-1600x900}"
            route='timing frame 60; date 2026-03-21 11:00:00; pause; photo 0; pointer off; vclouds 2; fov 45;
                   select Earth; surface -5.62 49.38 0.004 -9 210; wait 1535; ocean state; shot @D@/earth.png;
                   wait 31; select Titan; surface 68.57563 45.97436 0.018 -14 166; wait 1300;
                   ocean seek here 3.5 -10 169; wait 195; ocean state; shot @D@/titan.png; wait 35;
                   date 2026-12-21 18:05:56; select TRAPPIST-1 d; go 18000; wait 375; switch ShowClouds off;
                   switch ShowAtmospheres off; surface -27.828185 167.118829 1400 -88 20; wait 946; ocean state;
                   shot @D@/rock.png; wait 29; ocean seek sea 230 -61; wait 1011; ocean state; shot @D@/sea.png;
                   wait 27; ocean seek here 3 -12; wait 440; ocean state; shot @D@/low.png; wait 31;
                   surface -27.828185 167.118829 56 -89.99 40; wait 680; ocean state; shot @D@/rim.png; wait 27;
                   select 2MASSW J1338261+414034; wait 230; go 300000000; wait 635;
                   select 2MASSW J1338261+414034 4.3; fov 54; surface 24.047685 -9.425966 71.788 -89.999 0;
                   wait 1190; ocean state; shot @D@/vent.png; wait 31; surface 0 -40 1250 -85 15; wait 705;
                   ocean seek sea 12 -15; wait 876; ocean state; shot @D@/coast.png; wait 26;'
            ;;
        nightsea)
            size="${SIZE:-1600x900}"
            route='timing frame 60; date 2026-12-21 18:05:56; pause; photo 0; hud off; pointer off; vclouds 2;
                   fov 45; select Earth; surface -5.62 49.38 0.004 -9 210; wait 1535; ocean state;
                   shot @D@/earth.png; wait 31; ocean seek here 24 -26 104; wait 159; ocean state;
                   shot @D@/high.png; wait 30; ocean seek here 1.6 -13 253; wait 121; ocean state; shot @D@/low.png;
                   wait 24; ocean seek here -3 32 248; wait 180; ocean state; shot @D@/under.png; wait 24;
                   surface -5.62 49.38 0.004 -9 210; switch ShowClouds off; wait 245; ocean state;
                   shot @D@/cloud.png; wait 24; switch ShowAtmospheres off; wait 120; shot @D@/air.png; wait 24;
                   switch ShowAtmospheres on; switch ShowClouds on; date 2026-12-21 12:05:56; wait 453;
                   shot @D@/day.png; wait 30; date 2026-12-21 15:05:56; wait 453; shot @D@/eve.png; wait 30;
                   date 2026-12-21 16:05:56; wait 333; ocean state; shot @D@/dusk.png; wait 30;'
            ;;
        channel)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; wait 575;
                   select RG 0-6-88941-1144; wait 160; at 14024212.419918576 -82864883.58926128 25577447.89639545;
                   wait 1410; select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 88;
                   surface 16.4646363 38.7251372 0.5 -46 126; wait 920; ocean seek here 1.65 -19 126; wait 262;
                   ocean state; shot @D@/channel.png; wait 33; ocean sequence 276 2 @D@/movie;
                   ocean glide 168 4.9 -1.25 -26 31; wait 176; ocean state; ocean glide 172 1.2 -2.1 51 74;
                   wait 185; ocean state; ocean glide 152 5.3 1.3 -10 21; wait 179; ocean state; wait 65;
                   shot @D@/return.png; wait 27;'
            ;;
        glitter)
            size="${SIZE:-1680x840}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-12-23 05:47:06; pause;
                   wait 960; rs RS 8514-1792-4-961-139; wait 1100; select RS 8514-1792-4-961-139 3;
                   surface -47 49 510 -72 120; wait 1000; ocean state; shot @D@/rsorbit.png; wait 55;
                   ocean seek shore 2300 -60; wait 695; ocean state; shot @D@/bay.png; wait 40;
                   ocean seek shore 85 -29; wait 560; ocean state; shot @D@/slope.png; wait 45;
                   ocean seek shore 2.8 -11; wait 635; ocean seek shore 2.35 -10; wait 490; ocean state;
                   shot @D@/spec.png; wait 29; resume; wait 45; ocean sequence 144 2 @D@/movie;
                   ocean glide 246 4.7 1.8 -8 12; wait 340; ocean state; wait 23;'
            ;;
        snowline)
            export SE_SANDBOX=1 SE_SNOW_TRACE=1
            size="${SIZE:-1600x900}"
            route='timing frame 60; date 2026-12-21 18:05:56; pause; vclouds 2; photo 0; pointer off; hud off;
                   sbx fly; wait 565; select TRAPPIST-1 d; go 18000; wait 441; switch ShowClouds off;
                   switch ShowAtmospheres off; fov 45; surface -27.828185 167.118829 1400 -88 20; wait 946;
                   ocean state; shot @D@/rock.png; wait 24; surface -27.828185 167.118829 56 -89.99 40; wait 680;
                   ocean state; shot @D@/rim.png; wait 27; surface -28.12 167.50 12 -70 40; wait 340; agl 6000;
                   wait 491; ocean state; shot @D@/snow6000.png; wait 26; agl 1650; wait 442; ocean state;
                   shot @D@/snow1650.png; wait 26; agl 350; wait 442; ocean state; shot @D@/snow350.png; wait 26;
                   agl 45; wait 630; ocean state; shot @D@/snow45.png; wait 26; agl off; sbx walk -28.12 167.50 40;
                   wait 1040; sbx look 0 -27; resume; wait 50; sbx where; ocean state; shot @D@/boot.png; wait 29;
                   sbx fly; wait 30; surface -27.828185 167.118829 1100 -89 20; wait 535; ocean seek sea 21 -30;
                   wait 765; ocean state; shot @D@/pack.png; wait 31;'
            ;;
        solvent)
            export SE_SANDBOX=1 SE_SNOW_TRACE=1
            size="${SIZE:-1680x840}"
            route='timing frame 60; date 2026-03-21 12:00:00; photo 0; hud off; vclouds 2; pointer off; pause;
                   sbx fly; wait 712; rs RS 8514-489-8-8290643-206; wait 600; select RS 8514-489-8-8290643-206 5.1;
                   switch ShowClouds off; switch ShowAtmospheres off; fov 50; surface 0 0 3100 -89.99 0; wait 795;
                   ocean state; shot @D@/disc.png; wait 38; ocean seek shore 3600 -60; wait 530; ocean state;
                   shot @D@/shallows.png; wait 55; ocean seek shore 100 -27; wait 510; ocean state;
                   shot @D@/crust.png; wait 41; surface 9.22 -4.34 23 -65 34; wait 310; agl 1800; wait 475;
                   ocean state; shot @D@/valleyair.png; wait 25; agl off; sbx walk 9.22 -4.34 34; wait 1080;
                   sbx look 34 -28; wait 43; sbx where; ocean state; shot @D@/valley.png; wait 35; sbx fly; wait 20;
                   surface 20.5 0.41 23 -65 60; wait 310; agl 1800; wait 475; ocean state; shot @D@/lineair.png;
                   wait 25; agl off; sbx walk 20.5 0.41 60; wait 1080; sbx look 60 -28; wait 43; sbx where;
                   ocean state; shot @D@/line.png; wait 35; sbx fly; wait 20; surface 0 0 23 -65 60; wait 310;
                   agl 1800; wait 475; ocean state; shot @D@/peakair.png; wait 25; agl off; sbx walk 0 0 60;
                   wait 1080; sbx look 60 -28; wait 43; sbx where; ocean state; shot @D@/peak.png; wait 35; sbx fly;
                   wait 20; rs RS 8514-489-6-129541-38; wait 600; select RS 8514-489-6-129541-38 3;
                   switch ShowClouds off; switch ShowAtmospheres off; fov 50; pause; surface 0 0 3100 -89.99 0;
                   wait 795; ocean state; shot @D@/orbit.png; wait 38; surface 0 0 23 -65 60; wait 310; agl 1800;
                   wait 475; ocean state; shot @D@/warmair.png; wait 25; agl off; sbx walk 0 0 60; wait 1080;
                   sbx look 60 -28; wait 43; sbx where; ocean state; shot @D@/warm.png; wait 35; sbx fly; wait 20;'
            ;;
        tidalplain)
            size="${SIZE:-3440x1440}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause; wait 575;
                   select RG 0-6-88941-1144; wait 160; at 14024212.419918576 -82864883.58926128 25577447.89639545;
                   wait 1410; select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 41.25;
                   surface 16.483 38.784 31.334 -89.89 126; wait 1200; ocean state; shot @D@/u0.png; wait 26;
                   surface 16.483 38.784 23.6 -89.89 126; wait 165; ocean state; shot @D@/u1.png; wait 26;
                   surface 16.483 38.784 17.6 -89.89 126; wait 165; ocean state; shot @D@/u2.png; wait 26;
                   surface 16.483 38.784 48 -89.89 126; wait 165; ocean state; shot @D@/u3.png; wait 26;
                   surface 16.483 38.784 28 -89.89 126; wait 165; ocean state; shot @D@/u4.png; wait 26;
                   surface 16.483 38.784 12 -89.89 126; wait 165; ocean state; shot @D@/u5.png; wait 26;
                   surface 16.4827268 38.7843922 0.14 -89.89 126; wait 550; ocean state; shot @D@/anchorage.png;
                   wait 21; surface 16.5280842 38.8201819 0.14 -89.89 126; wait 290; ocean state;
                   shot @D@/flat.png; wait 21; surface 16.3615837 38.7466929 0.14 -89.89 126; wait 290;
                   ocean state; shot @D@/lagoon.png; wait 21; surface 16.4646363 38.7251372 0.14 -89.89 126;
                   wait 290; ocean state; shot @D@/neck.png; wait 21;
                   surface 16.4117455 38.7256292 0.14 -89.89 126; wait 290; ocean state; shot @D@/beach.png;
                   wait 21; surface 16.4081087 38.6730554 0.14 -89.89 126; wait 290; ocean state;
                   shot @D@/bluff.png; wait 21; surface 16.5493241 38.7544307 0.14 -89.89 126; wait 290;
                   ocean state; shot @D@/inlet.png; wait 21; surface 16.5113061 38.790389 0.14 -89.89 126;
                   wait 290; ocean state; shot @D@/sandbar.png; wait 21; date 2026-12-23 21:18:18;
                   surface 16.483 38.784 31.334 -89.89 126; wait 336; ocean state; shot @D@/ebb.png; wait 32;
                   surface 16.4827268 38.7843922 0.14 -89.89 126; wait 530; ocean state; shot @D@/low.png; wait 32;'
            ;;
        icebreak)
            export SE_OCEAN_VERIFY=12
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.018 -44 190; wait 1500; ocean kelvin 253; wait 205;
                   ocean impact 7 18; wait 8; ocean state; shot @D@/pre.png; wait 5; ocean impact 645 18; wait 6;
                   ocean state; shot @D@/hit.png; wait 14; shot @D@/rise.png; wait 31; shot @D@/splash.png;
                   wait 45; shot @D@/rebound.png; wait 51; shot @D@/jet.png; wait 39; shot @D@/fall.png; wait 105;
                   ocean state; shot @D@/lead.png; wait 20; surface -5.62 49.38 0.008 -26 190; wait 310;
                   shot @D@/settled.png; wait 20; ocean seek here -7 20 190; wait 195; ocean state;
                   shot @D@/below.png; wait 27; ocean natural; wait 165; ocean state; shot @D@/melt.png; wait 28;'
            ;;
        icewalk)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 220;
                   sbx walk -5.62 49.38 100; wait 1600; ocean wind 6 160; wait 125; sbx look 0 -15; sbx water;
                   shot @D@/open.png; wait 25; ocean kelvin 271.4; wait 230; ocean state; sbx water;
                   shot @D@/floe.png; wait 50; ocean kelvin 245; wait 220; ocean state; sbx water;
                   shot @D@/ice.png; wait 30; ocean impact 14 0; wait 60; ocean state; sbx water; shot @D@/tap.png;
                   wait 25; ocean impact 460 0; wait 15; ocean state; sbx water; shot @D@/breach.png; wait 160;
                   ocean state; sbx water; shot @D@/fill.png; wait 240; sbx water; shot @D@/rest.png; wait 25;
                   hero keys ctrl 2; wait 148; sbx water; sbx look 0 85; wait 30; ocean state; shot @D@/below.png;
                   wait 55; hero keys space 3.5; wait 243; sbx water; ocean state; shot @D@/back.png; wait 53;
                   ocean kelvin 294; wait 145; ocean state; sbx water; wait 38;'
            ;;
        icefall)
            size="${SIZE:-1920x960}"
            route='timing frame 60; photo 0; vclouds 2; hud off; pointer off; date 2026-03-21 11:00:00;
                   select Earth; surface -5.62 49.38 0.35 -6 180; wait 1400; ocean kelvin 250; wait 205;
                   mods on viltrumite; wait 300; hero aim 105 -17; hero dist 41; hero keys space 2; wait 107;
                   ocean state; ocean sequence 195 2 @D@/movie; wait 20; hero keys ctrl 1.8; wait 41; hero state;
                   wait 6; hero state; wait 5; hero state; wait 3; hero state; ocean state; wait 3; hero state;
                   wait 3; hero state; ocean state; wait 5; hero state; wait 9; hero state; wait 33; hero state;
                   ocean state; wait 132; hero aim 24 -32; wait 157; ocean state; wait 22;'
            ;;
        bayzoom)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; wait 575;
                   select RG 0-6-88941-1144; wait 160; at 14024212.419918576 -82864883.58926128 25577447.89639545;
                   wait 1410; select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 41.25;
                   surface 16.483 38.784 52 -89.89 126; wait 1440; ocean state; ocean glide 243 0 8200 -89.89;
                   ocean sequence 240 2 @D@/movie; wait 244; ocean state; ocean glide 224 0 47500 -89.89; wait 248;
                   ocean state; wait 20;'
            ;;
        baylanding)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; wait 664; sbx fly;
                   wait 40; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off;
                   surface 16.4646363 38.7251372 0.5 -46 126; wait 1410; ocean state; shot @D@/peninsula.png;
                   wait 24; shore 6; wait 320; ocean state; shot @D@/edge.png; wait 25;
                   sbx walk 16.4646363 38.7251372 126; wait 950; sbx look 0 -8; sbx water; ocean state;
                   shot @D@/neck.png; wait 36; hero keys ctrl 1.6; wait 126; sbx water; ocean state;
                   shot @D@/sunk.png; wait 32; date 2026-12-23 21:18:18; wait 350; sbx water; ocean state;
                   shot @D@/bottom.png; wait 30;'
            ;;
        icerock)
            export SE_OCEAN_VERIFY=12
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 220;
                   sbx walk -5.62 49.38 100; wait 1600; ocean wind 6 160; wait 125; sbx look 0 -15; sbx water;
                   shot @D@/open.png; wait 25; ocean kelvin 271.4; wait 230; ocean state; sbx water;
                   shot @D@/floe.png; wait 50; ocean kelvin 245; wait 220; ocean state; sbx water;
                   shot @D@/ice.png; wait 30; ocean impact 14 0; wait 60; ocean state; sbx water; shot @D@/tap.png;
                   wait 25; ocean impact 460 0; wait 15; ocean state; sbx water; shot @D@/breach.png; wait 102;
                   sbx look 0 -22; wait 30; sbx spawn wood_crate001a; wait 102; sbx water; ocean state;
                   shot @D@/crate.png; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; wait 12;
                   sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state;
                   wait 12; sbx water; ocean state; shot @D@/float5.png; wait 12; sbx water; ocean state; wait 12;
                   sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state;
                   wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water;
                   ocean state; shot @D@/float12.png; wait 12; sbx water; ocean state; wait 12; sbx water;
                   ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; wait 12;
                   sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state;
                   wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water;
                   ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state;
                   shot @D@/float24.png; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; wait 12;
                   sbx water; ocean state; wait 12; sbx water; ocean state; wait 12; sbx water; ocean state;
                   wait 12; sbx water; ocean state; wait 12; sbx water; ocean state; shot @D@/float31.png;
                   wait 170; sbx water; ocean state; sbx props; shot @D@/rest.png; wait 26;'
            ;;
        harbour)
            route='timing frame 60; vclouds 2; hud off; pointer off; photo 0; select Earth; switch ShowClouds off;
                   date 2026-03-21 17:00:00; surface 40.706 -74.012 0.55 -50 245; wait 1650; ocean state;
                   shot @D@/edge.png; wait 65; surface 40.749 -73.988 0.34 -48 5; wait 965; ocean state;
                   shot @D@/city.png; wait 65; date 2026-03-21 23:52:00; wait 320; shot @D@/night.png; wait 80;
                   surface -4.63523 55.472 0.13 -54 15; date 2026-03-21 10:00:00; wait 1350; ocean state;
                   shot @D@/bay.png; wait 65;'
            ;;
        shelf)
            route='timing frame 60; vclouds 2; hud off; pointer off; photo 0; select Earth; switch ShowClouds off;
                   date 2026-06-15 20:00:00; surface 39.098 -120.032 17 -89.98 0; wait 1850; ocean state;
                   shot @D@/tahoe.png; wait 60; surface 39.11 -120.16 7.2 -89.9 37; wait 650; ocean state;
                   shot @D@/upland.png; wait 65; surface 39.135 -120.093 3.45 -37 120; wait 750; ocean state;
                   shot @D@/inland.png; wait 85; date 2026-06-15 09:00:00; surface 41.2 50.78 12 -53 293; wait 975;
                   ocean state; shot @D@/caspian.png; wait 65; date 2026-03-21 10:00:00;
                   surface -4.63523 55.472 1700 -89.999 15; wait 710; ocean state; shot @D@/orbit.png; wait 50;
                   surface -4.63523 55.472 78 -89.99 15; wait 510; ocean state; shot @D@/inlet0.png; wait 62;
                   surface -4.63523 55.472 12 -89.99 15; wait 510; ocean state; shot @D@/inlet1.png; wait 62;
                   surface -4.63523 55.472 5 -89.99 15; wait 510; ocean state; shot @D@/inlet2.png; wait 62;
                   surface -4.63523 55.472 1.6 -89.99 15; wait 510; ocean state; shot @D@/inlet3.png; wait 62;
                   surface -4.63523 55.472 0.188 -54 15; wait 840; ocean state; shot @D@/inlet4.png; wait 62;'
            ;;
        tidefilm)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause;
                   switch ShowClouds off; wait 575; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 41.25;
                   surface 16.483 38.784 31.334 -89.89 126; wait 1200; ocean state; rate 1800; resume;
                   ocean sequence 360 2 @D@/movie; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 58; ocean state; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 58; ocean state; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 56; ocean state; pause; wait 52; ocean state; shot @D@/end_ebb.png; wait 40;'
            ;;
        orbital)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause;
                   switch ShowClouds off; wait 575; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 41.24999999999999;
                   surface 16.483 38.784 31.334 -89.89 126; wait 1340; ocean state; shot @D@/o0.png; wait 28;
                   fov 7.495150984636106; surface 16.483 38.784 180 -89.98085649202733 126; wait 315; ocean state;
                   shot @D@/o1.png; wait 28; fov 1.9865644997522707;
                   surface 16.483 38.784 680 -89.99493280783541 126; wait 315; ocean state; shot @D@/o2.png;
                   wait 28; fov 1.228127174728337; surface 16.483 38.784 1100 -89.99686757152338 126; wait 315;
                   ocean state; shot @D@/o3.png; wait 28; fov 0.5514181322002593;
                   surface 16.483 38.784 2450 -89.99859361058617 126; wait 315; ocean state; shot @D@/o4.png;
                   wait 28; fov 0.28028619211836664; surface 16.483 38.784 4820 -89.99928513544634 126; wait 315;
                   ocean state; shot @D@/o5.png; wait 28; fov 0.1876361119824411;
                   surface 16.483 38.784 7200 -89.99952143822422 126; wait 315; ocean state; shot @D@/o6.png;
                   wait 28; fov 0.12394312384667876; surface 16.483 38.784 10900 -89.99968388594851 126; wait 315;
                   ocean state; shot @D@/o7.png; wait 28; fov 0.10722063613279358;
                   surface 16.483 38.784 12600 -89.99972653629091 126; wait 315; ocean state; shot @D@/o8.png;
                   wait 28; fov 0.08829934332887608; surface 16.483 38.784 15300 -89.99977479462405 126; wait 315;
                   ocean state; shot @D@/o9.png; wait 28; fov 0.055142032019059414;
                   surface 16.483 38.784 24500 -89.99985936157525 126; wait 315; ocean state; shot @D@/o10.png;
                   wait 28; wait 20;'
            ;;
        tidemask)
            export SE_OCEAN_MASK=1
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause;
                   switch ShowClouds off; wait 575; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 41.25;
                   surface 16.483 38.784 31.334 -89.89 126; wait 1200; ocean state; rate 1800; resume;
                   ocean sequence 360 2 @D@/movie; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 58; ocean state; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 58; ocean state; wait 58; ocean state; wait 58; ocean state; wait 58;
                   ocean state; wait 56; ocean state; pause; wait 52; ocean state; shot @D@/end_ebb.png; wait 40;'
            ;;
        drying)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause;
                   switch ShowClouds off; wait 575; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 56;
                   surface 16.4646363 38.7251372 1.14 -89.89 126; wait 1400; ocean state; shot @D@/covered.png;
                   wait 21; date 2026-12-23 17:00:48; wait 210; ocean state; shot @D@/new.png; wait 21;
                   date 2026-12-23 18:29:00; wait 210; ocean state; shot @D@/old.png; wait 21;
                   date 2026-12-23 20:29:47; wait 210; ocean state; shot @D@/exposed.png; wait 21;
                   date 2026-12-23 17:00:48; wait 210; ocean state; shot @D@/again.png; wait 21;
                   surface 16.4646363 38.7251372 0.013 -12 126; wait 480; ocean state; shot @D@/newlow.png;
                   wait 24; date 2026-12-23 18:29:00; wait 310; ocean state; shot @D@/oldlow.png; wait 35;'
            ;;
        tidaldock)
            export SE_SANDBOX=1
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; wait 664; sbx fly;
                   wait 40; select RG 0-6-88941-1144; wait 160;
                   at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410;
                   select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off;
                   surface 16.4646363 38.7251372 0.5 -46 126; wait 640; sbx walk 16.4646363 38.7251372 126;
                   wait 920; sbx look 0 -6; sbx water; ocean state; sw spawn; wait 185; sbx water; sw feet;
                   sbx props; shot @D@/fresh.png; wait 490; sw feet; sbx props; ocean state; shot @D@/floating.png;
                   wait 40;'
            ;;
        ripples)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; hud off; pointer off; date 2026-03-21 13:33:00;
                   select Earth; surface -5.62 49.38 0.008 -7 257; wait 1395; ocean wind 7 142; wait 678;
                   ocean seek here 1.9 -12 257; wait 151; ocean state; ocean sequence 208 1 @D@/movie; wait 32;
                   ocean glide 110 200 3.0 -10; wait 230; ocean state; wait 20;'
            ;;
        dome)
            size="${SIZE:-1920x960}"
            route='timing frame 60; vclouds 2; photo 0; pointer off; date 2026-12-23 15:18:18; pause; wait 575;
                   select RG 0-6-88941-1144; wait 160; at 14024212.419918576 -82864883.58926128 25577447.89639545;
                   wait 1410; select RS 0-6-88941-1144-1826-8-2231489-66 A3; hud off; fov 88;
                   surface 16.4646363 38.7251372 0.5 -46 126; wait 920; ocean wind 2 210;
                   ocean seek here 0.133 -6 126; wait 185; ocean state; shot @D@/over.png; wait 36;
                   ocean sequence 144 2 @D@/movie; ocean glide 260 0.018 -0.136 -6; wait 314; ocean state;
                   shot @D@/under.png; wait 22;'
            ;;
        *) echo "Unknown ocean scenario $scenario" >&2; exit 2 ;;
    esac
    mkdir -- "$root/$scenario"
    dir="$(cygpath -am -- "$root/$scenario")"
    mkdir -- "$dir/profile" "$dir/local"
    export APPDATA="$dir/profile" LOCALAPPDATA="$dir/local"
    # GPU timestamp queries entail asynchronous readbacks every frame.
    # Start them only when a route actually records timed segments.
    unset SE_PERF
    if [[ "$route" == *'perf '* ]]; then export SE_PERF="$dir/frame.perf"; fi
    if [[ "$scenario" == save || "$scenario" == restore ]]; then
        export SE_SHIPS_FILE="$(cygpath -am -- "$root/save/fleet.cfg")"
        if [[ "$scenario" == restore && ! -s "$SE_SHIPS_FILE" ]]; then
            echo "Request save and restore together in that order" >&2
            exit 2
        fi
    fi
    if [[ "$scenario" != caps && "$route" == *'ocean sequence '* ]]; then
        export SE_OCEAN_FRAME_WAV="$dir/film.wav"
    else
        export SE_OCEAN_WAV="$dir/listener.wav"
    fi
    route="${route//$'\n'/ }"
    commands="${route//@D@/$dir}"
    echo "Capturing $scenario ($size)"
    bash .audit/tools/runport.sh "$dir/end.png" 15 "$commands" --size "$size"
    "$checker" -I -B .audit/tools/proof/ocean_check.py "$dir" "$scenario" "$route" "$size"
done
