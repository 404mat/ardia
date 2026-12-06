# PR #7171 Wayland floating sidebar proof

- BEFORE: origin/main 3f2da996b7d04200d8958b22ce214fd6f54755ed
- AFTER: pull/7171/head f7b067f6eceeacd445247555a9987ec7d721942e
- Linux engine: 76b572d76787 (published engine, fetched with packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64 through a one-row table that maps each tree's engine key to it)
- Scales: 1, 1.5; sides: left, right
- Compositor: headless sway (wlroots, pixman renderer), Xwayland disabled, no DISPLAY; pointer: a held zwlr virtual pointer moved with swaymsg seat cursor set
- Settings: autoHideTabs true, sidebarSide per run; one tab on a local page of aperiodic coloured stripes with numbered columns
- Builds: scripts/linux/build-gpui.sh app-lib (CARGO_PROFILE_RELEASE_LTO=off to fit the CI time budget), scripts/linux/package.py tarball without plugin launcher

## Method

Each frame is compared with the resting frame (cursor in the middle of the page, sidebar hidden). Rows are sampled every 6 px outside the band holding the column numbers. A frame's page offset is first estimated from the stripe edges in the 40% of the window farthest from the sidebar (edges keyed by the colours on both sides, so the aperiodic stripes match unambiguously), and the resting frame is shifted by that offset before the sidebar is measured. The sidebar's extent is the median distance from the window's leading edge to the last run of pixels that differ from that (shifted) resting page. `page inside sidebar` counts pixels inside that extent that still equal the resting page's saturated stripe colour; it flags at 40+ pixels and over 1% of the sampled sidebar pixels. `shift` matches the stripe edges beyond the sidebar (plus a 48 pt shadow margin) against the resting edges over offsets of up to 400 pt and flags any non-zero best offset that explains at least half the edges.

## Runs

### before-left-scale1

- sway output HEADLESS-1 1280x1024 logical at scale 1
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 1280x1024 logical
- native Wayland: browser pid 28295 maps /tmp/apu-PzWe0r/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 1262x964 CSS px at devicePixelRatio 1
- sidebar out (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2520 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%; page colour over 96.7% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2520 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- recording: 419 frames over 6.70 s (62.4 fps), wf-recorder -D -c ffv1 -x bgr0 -f /home/runner/_work/ardia/ardia/target/proof-full2/raw/before-left-scale1.mkv
- recording timeline (ms from scenario start): recorder spawned (video t=0) 4595, recorder running 5797, glide to edge 6297, at edge 6467, still captured 8290, glide away 8615, at middle 8788, recorder stopped 11338
- frames with the sidebar showing: 0; widest 0 px (0 pt); least page colour left over the expected 240 pt sidebar area in any frame: 96.7%
- largest page shift in any frame: 0 px; lowest share of stripe edges at rest: 100.0%; most page pixels inside the sidebar: 0; most pixels changed beside the sidebar: 0.00%
- **no frame shifted the page or showed page pixels inside the sidebar**
- files: before-left-scale1-rest.png, before-left-scale1-sidebar-out.png, before-left-scale1-after-away.png, before-left-scale1-frames.csv, before-left-scale1.mp4

### before-right-scale1

- sway output HEADLESS-1 1280x1024 logical at scale 1
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 1280x1024 logical
- native Wayland: browser pid 28735 maps /tmp/apu-PzWe0r/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 1262x964 CSS px at devicePixelRatio 1
- sidebar out (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2400 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%; page colour over 96.7% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2400 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- files: before-right-scale1-rest.png, before-right-scale1-sidebar-out.png, before-right-scale1-after-away.png

### before-left-scale1_5

- sway output HEADLESS-1 853x682 logical at scale 1.5
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 853x682 logical
- native Wayland: browser pid 29023 maps /tmp/apu-PzWe0r/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 834x623 CSS px at devicePixelRatio 1.5
- sidebar out (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1624 stripe edges at rest position, shift 0 px; pixels changed beside it 0.21%; page colour over 93.8% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1624 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- files: before-left-scale1_5-rest.png, before-left-scale1_5-sidebar-out.png, before-left-scale1_5-after-away.png

### before-right-scale1_5

- sway output HEADLESS-1 853x682 logical at scale 1.5
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 853x682 logical
- native Wayland: browser pid 29313 maps /tmp/apu-PzWe0r/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 834x623 CSS px at devicePixelRatio 1.5
- sidebar out (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1508 stripe edges at rest position, shift 0 px; pixels changed beside it 0.21%; page colour over 93.5% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1508 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- files: before-right-scale1_5-rest.png, before-right-scale1_5-sidebar-out.png, before-right-scale1_5-after-away.png

### after-left-scale1

- sway output HEADLESS-1 1280x1024 logical at scale 1
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 1280x1024 logical
- native Wayland: browser pid 29606 maps /tmp/apu-YqpwKM/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 1262x964 CSS px at devicePixelRatio 1
- sidebar out (still): sidebar 253 px (253 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2040 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%; page colour over 0.0% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2520 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- recording: 420 frames over 6.72 s (62.3 fps), wf-recorder -D -c ffv1 -x bgr0 -f /home/runner/_work/ardia/ardia/target/proof-full2/raw/after-left-scale1.mkv
- recording timeline (ms from scenario start): recorder spawned (video t=0) 4363, recorder running 5567, glide to edge 6068, at edge 6259, still captured 8081, glide away 8397, at middle 8589, recorder stopped 11129
- frames with the sidebar showing: 160; widest 253 px (253 pt); least page colour left over the expected 240 pt sidebar area in any frame: 0.0%
- largest page shift in any frame: 0 px; lowest share of stripe edges at rest: 100.0%; most page pixels inside the sidebar: 0; most pixels changed beside the sidebar: 0.00%
- **no frame shifted the page or showed page pixels inside the sidebar**
- files: after-left-scale1-rest.png, after-left-scale1-sidebar-out.png, after-left-scale1-after-away.png, after-left-scale1-frames.csv, after-left-scale1.mp4

### after-right-scale1

- sway output HEADLESS-1 1280x1024 logical at scale 1
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 1280x1024 logical
- native Wayland: browser pid 30039 maps /tmp/apu-YqpwKM/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 1262x964 CSS px at devicePixelRatio 1
- sidebar out (still): sidebar 253 px (253 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1800 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%; page colour over 0.0% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 2400 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- recording: 420 frames over 6.72 s (62.3 fps), wf-recorder -D -c ffv1 -x bgr0 -f /home/runner/_work/ardia/ardia/target/proof-full2/raw/after-right-scale1.mkv
- recording timeline (ms from scenario start): recorder spawned (video t=0) 4269, recorder running 5473, glide to edge 5974, at edge 6164, still captured 7987, glide away 8299, at middle 8488, recorder stopped 11033
- frames with the sidebar showing: 160; widest 253 px (253 pt); least page colour left over the expected 240 pt sidebar area in any frame: 0.0%
- largest page shift in any frame: 0 px; lowest share of stripe edges at rest: 100.0%; most page pixels inside the sidebar: 0; most pixels changed beside the sidebar: 0.00%
- **no frame shifted the page or showed page pixels inside the sidebar**
- files: after-right-scale1-rest.png, after-right-scale1-sidebar-out.png, after-right-scale1-after-away.png, after-right-scale1-frames.csv, after-right-scale1.mp4

### after-left-scale1_5

- sway output HEADLESS-1 853x682 logical at scale 1.5
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 853x682 logical
- native Wayland: browser pid 30466 maps /tmp/apu-YqpwKM/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 834x623 CSS px at devicePixelRatio 1.5
- sidebar out (still): sidebar 380 px (253 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1160 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%; page colour over 0.0% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1624 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- files: after-left-scale1_5-rest.png, after-left-scale1_5-sidebar-out.png, after-left-scale1_5-after-away.png

### after-right-scale1_5

- sway output HEADLESS-1 853x682 logical at scale 1.5
- launch env: WAYLAND_DISPLAY=wayland-1, DISPLAY=(unset), XDG_SESSION_TYPE=wayland
- hello -> Ardia 0.3.0
- tabs: http://127.0.0.1:45585/proof (active)
- window dev.ardia.browser (xdg_shell) at 0,0 853x682 logical
- native Wayland: browser pid 30758 maps /tmp/apu-YqpwKM/ardia/lib/ardia/libwayland-client.so.0; DISPLAY in its environment: no
- stderr has no X11 fallback
- page viewport 834x623 CSS px at devicePixelRatio 1.5
- sidebar out (still): sidebar 380 px (253 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1276 stripe edges at rest position, shift 0 px; pixels changed beside it 0.83%; page colour over 0.0% of the expected 240 pt sidebar area
- after sliding away (still): sidebar 0 px (0 pt) from the leading edge; page pixels inside it: 0 (0.00% of sampled sidebar pixels); stripes beside it: 100.0% of 1508 stripe edges at rest position, shift 0 px; pixels changed beside it 0.00%
- files: after-right-scale1_5-rest.png, after-right-scale1_5-sidebar-out.png, after-right-scale1_5-after-away.png

