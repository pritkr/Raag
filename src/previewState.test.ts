/**
 * @license
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  clampBackdropBlurPx,
  computeAmbientRampRate,
  computeDragVelocityPxMs,
  computeSheetDismissOffsetPx,
  computeStoryboardCrop,
  computeWaapiProgressSpec,
  extrapolateProgressRatio,
  formatChapterHoverLabel,
  formatHostError,
  formatScrubTimestamp,
  INITIAL_PREVIEW_STATE,
  opticalTypeMetrics,
  overlayAnimationClass,
  previewReducer,
  readVideoResumeSecs,
  resolveAmbientPlaybackRate,
  resolveInputHints,
  resolveScrollPolicy,
  resolveStageGlow,
  resolveThemeColor,
  rubberBandOffset,
  shouldDismissSheetSwipe,
  shouldDismissSheetWithVelocity,
  shouldShowDelayedSpinner,
  writeVideoResumeSecs,
  type NshTreeResponse,
} from './previewState';

function makeTree(version: number): NshTreeResponse {
  return {
    version,
    engine: 'nsh-0.9.0',
    device: 'android',
    scheme: 'dark',
    width: 390,
    height: 844,
    apkAvailable: false,
    apkSizeBytes: 0,
    root: null,
  };
}

test('formatHostError converts 503 JSON payload into friendly recoverable copy', () => {
  const raw = JSON.stringify({
    error: 'Pure Rust NSH Preview Engine is starting up',
    detail: 'fetch failed',
  });
  const msg = formatHostError(503, raw);
  assert.ok(msg.includes('starting up'), `expected startup guidance, got: ${msg}`);
  assert.ok(msg.includes('Retry Connection'), `expected retry CTA reference, got: ${msg}`);
  assert.ok(!msg.includes('{'), `must not leak raw JSON braces: ${msg}`);
  assert.ok(!msg.includes('}'), `must not leak raw JSON braces: ${msg}`);
  assert.ok(!msg.includes('fetch failed'), `must not leak raw fetch error: ${msg}`);
});

test('formatHostError extracts clean error message from non-503 JSON payloads', () => {
  const msg = formatHostError(500, '{"error":"Engine layout pass crashed..."}');
  assert.equal(msg, 'Engine layout pass crashed. Select Retry Connection to try again.');
});

test('formatHostError strips raw HTML error bodies to clean HTTP status copy', () => {
  const msg = formatHostError(502, '<html><body><h1>502 Bad Gateway</h1></body></html>');
  assert.ok(msg.includes('HTTP 502'));
  assert.ok(msg.includes('Retry Connection'));
  assert.ok(!msg.includes('<html'));
});

test('formatHostError handles network unreachable status 0 cleanly', () => {
  const msg = formatHostError(0, 'TypeError: Failed to fetch');
  assert.ok(msg.includes('Could not reach'));
  assert.ok(msg.includes('Retry Connection'));
  assert.ok(!msg.includes('TypeError'));
});

test('previewReducer fences out-of-order tree responses and stale failures', () => {
  let state = INITIAL_PREVIEW_STATE;
  state = previewReducer(state, { type: 'request_started' });
  assert.equal(state.inFlightCount, 1);

  // Newer response arrives first (seq 2, version 10)
  state = previewReducer(state, {
    type: 'tree_received',
    seq: 2,
    tree: makeTree(10),
  });
  assert.equal(state.status, 'ready');
  assert.equal(state.tree?.version, 10);
  assert.equal(state.lastAppliedSeq, 2);

  // Stale older response arrives late (seq 1, version 8) -> ignored
  state = previewReducer(state, { type: 'request_started' });
  state = previewReducer(state, {
    type: 'tree_received',
    seq: 1,
    tree: makeTree(8),
  });
  assert.equal(state.status, 'ready');
  assert.equal(state.tree?.version, 10);

  // Stale request failure (seq 1 < lastAppliedSeq 2) -> ignored
  state = previewReducer(state, { type: 'request_started' });
  state = previewReducer(state, {
    type: 'request_failed',
    seq: 1,
    message: 'stale error',
  });
  assert.equal(state.status, 'ready');
  assert.equal(state.error, null);

  // Newer failure (seq 3 >= lastAppliedSeq 2) -> transitions to error
  state = previewReducer(state, { type: 'request_started' });
  state = previewReducer(state, {
    type: 'request_failed',
    seq: 3,
    message: 'Engine unreachable',
  });
  assert.equal(state.status, 'error');
  assert.equal(state.error, 'Engine unreachable');
  assert.equal(state.lastAppliedSeq, 3);
});

test('clampBackdropBlurPx enforces < 20px glass blur budget', () => {
  assert.equal(clampBackdropBlurPx(0), 0);
  assert.equal(clampBackdropBlurPx(-5), 0);
  assert.equal(clampBackdropBlurPx(14), 14);
  assert.equal(clampBackdropBlurPx(18), 18);
  assert.equal(clampBackdropBlurPx(28), 18);
  assert.equal(clampBackdropBlurPx(42), 18);
});

test('resolveAmbientPlaybackRate drifts only on immersive stage while playing', () => {
  assert.equal(resolveAmbientPlaybackRate(true, false, true), 1.0);
  assert.equal(resolveAmbientPlaybackRate(false, false, true), 0);
  assert.equal(resolveAmbientPlaybackRate(true, false, false), 0);
  assert.equal(resolveAmbientPlaybackRate(true, true, true), 0);
  assert.equal(resolveAmbientPlaybackRate(false, true, false), 0);
});

test('shouldDismissSheetSwipe honors velocity > 0.11 px/ms and 96px distance', () => {
  assert.equal(shouldDismissSheetSwipe(0, 100), false);
  assert.equal(shouldDismissSheetSwipe(40, 500), false); // 0.08 px/ms
  assert.equal(shouldDismissSheetSwipe(30, 200), true); // 0.15 px/ms flick
  assert.equal(shouldDismissSheetSwipe(110, 2000), true); // distance > 96px
});

test('overlayAnimationClass applies origin-aware popovers, anchored volume popover, mobile drawers, and gentle reduced-motion fades', () => {
  assert.equal(
    overlayAnimationClass('shortcuts-popover', false, false),
    'nsh-popover-enter nsh-popover-from-top-right',
  );
  assert.equal(
    overlayAnimationClass('volume-popover', false, false),
    'nsh-popover-enter nsh-popover-from-bottom-right',
  );
  assert.equal(
    overlayAnimationClass('floating-miniplayer', false, false),
    'nsh-popover-enter nsh-popover-from-bottom-right',
  );
  assert.equal(
    overlayAnimationClass('search-suggestions-dropdown', false, false),
    undefined,
  );
  assert.equal(
    overlayAnimationClass('modal-sheet-panel', true, false),
    'nsh-drawer-mobile',
  );
  assert.equal(
    overlayAnimationClass('modal-sheet-panel', false, false),
    'nsh-popover-enter nsh-popover-from-center',
  );
  assert.equal(overlayAnimationClass('global-status-toast', false, false), 'nsh-toast-enter');
  assert.equal(overlayAnimationClass('modal-sheet-panel', true, true), 'nsh-reduced-fade');
  assert.equal(overlayAnimationClass('volume-popover', false, true), 'nsh-reduced-fade');
  assert.equal(overlayAnimationClass('global-status-toast', false, true), 'nsh-reduced-fade');
});

test('resolveInputHints maps search, url, and room inputs to native mobile keyboards', () => {
  const search = resolveInputHints({
    testId: 'search-input',
    inputPlaceholder: 'Search songs, albums, artists',
    a11yLabel: 'Search library',
  });
  assert.equal(search.type, 'search');
  assert.equal(search.inputMode, 'search');
  assert.equal(search.enterKeyHint, 'search');
  assert.equal(search.autoCapitalize, 'none');
  assert.equal(search.autoCorrect, 'off');

  const url = resolveInputHints({
    testId: 'relay-url-input',
    inputPlaceholder: 'https://relay.example.com',
    a11yLabel: 'Relay URL',
  });
  assert.equal(url.type, 'url');
  assert.equal(url.enterKeyHint, 'go');

  const room = resolveInputHints({
    testId: 'room-code-input',
    inputPlaceholder: 'Enter room code',
    a11yLabel: null,
  });
  assert.equal(room.enterKeyHint, 'send');
  assert.equal(room.autoCapitalize, 'none');
});

test('resolveThemeColor syncs status bar to scheme and live cover-art ambient base', () => {
  assert.equal(resolveThemeColor('dark'), '#09090b');
  assert.equal(resolveThemeColor('light'), '#faf9f7');
  assert.equal(
    resolveThemeColor('dark', { base: 'rgb(28, 16, 42)', dynamicEnabled: true }),
    '#1c102a',
  );
  assert.equal(
    resolveThemeColor('light', { base: 'rgb(28, 16, 42)', dynamicEnabled: false }),
    '#faf9f7',
  );
});

test('resolveScrollPolicy isolates horizontal carousels with pan-y touch-action', () => {
  const horiz = resolveScrollPolicy(true);
  assert.equal(horiz.touchAction, 'pan-y');
  assert.equal(horiz.overscrollBehaviorX, 'contain');
  assert.ok(horiz.className.includes('nsh-scroll-x'));

  const vert = resolveScrollPolicy(false);
  assert.equal(vert.touchAction, 'pan-y');
  assert.equal(vert.overscrollBehaviorY, 'contain');
  assert.ok(vert.className.includes('nsh-scroll-y'));
});

test('resolveStageGlow emits subtle dual-orb radial aura when dynamic ambient is active', () => {
  const glow = resolveStageGlow('dark', {
    accent: 'rgb(235, 122, 60)',
    complementary: 'rgb(88, 130, 224)',
    dynamicEnabled: true,
  });
  assert.ok(glow && glow.includes('radial-gradient'));
  assert.ok(glow && glow.includes('235, 122, 60'));
  assert.equal(
    resolveStageGlow('dark', {
      accent: 'rgb(235, 122, 60)',
      complementary: 'rgb(88, 130, 224)',
      dynamicEnabled: false,
    }),
    undefined,
  );
});

test('rubberBandOffset tracks 1:1 downward and applies asymptotic resistance upward', () => {
  assert.equal(rubberBandOffset(0, 320), 0);
  assert.equal(rubberBandOffset(48, 320), 48);
  const pullUpSmall = rubberBandOffset(-40, 320);
  const pullUpLarge = rubberBandOffset(-400, 320);
  assert.ok(pullUpSmall < 0 && Math.abs(pullUpSmall) < 40);
  assert.ok(pullUpLarge < pullUpSmall && Math.abs(pullUpLarge) < 320);
});

test('computeDragVelocityPxMs and shouldDismissSheetWithVelocity reflect release flick momentum', () => {
  // Slow drag followed by a sharp downward flick in the last 50ms
  const flickSamples = [
    { y: 100, t: 0 },
    { y: 105, t: 300 },
    { y: 140, t: 350 },
  ];
  const velocity = computeDragVelocityPxMs(flickSamples);
  assert.ok(velocity > 0.4, `expected flick velocity > 0.4 px/ms, got ${velocity}`);
  assert.equal(shouldDismissSheetWithVelocity(40, velocity), true);

  // Small drift released slowly should snap back
  assert.equal(shouldDismissSheetWithVelocity(40, 0.05), false);
  // Committed distance > 96px dismisses even when released stationary
  assert.equal(shouldDismissSheetWithVelocity(110, 0), true);
  // Upward pull never dismisses
  assert.equal(shouldDismissSheetWithVelocity(-20, 0.5), false);
});

test('opticalTypeMetrics applies inverse leading and size-tiered tracking', () => {
  const hero = opticalTypeMetrics(32);
  const heading = opticalTypeMetrics(22);
  const body = opticalTypeMetrics(14);
  const caption = opticalTypeMetrics(11);

  assert.ok(hero.lineHeight < heading.lineHeight && heading.lineHeight < body.lineHeight);
  assert.equal(hero.letterSpacing, '-0.025em');
  assert.equal(heading.letterSpacing, '-0.015em');
  assert.equal(body.letterSpacing, '0em');
  assert.equal(caption.letterSpacing, '0.015em');
});

test('formatScrubTimestamp formats mm:ss and h:mm:ss cleanly for seek tooltips', () => {
  assert.equal(formatScrubTimestamp(0), '0:00');
  assert.equal(formatScrubTimestamp(-500), '0:00');
  assert.equal(formatScrubTimestamp(65_000), '1:05');
  assert.equal(formatScrubTimestamp(102_000), '1:42');
  assert.equal(formatScrubTimestamp(3_661_000), '1:01:01');
});

test('extrapolateProgressRatio projects smooth 60fps progress while playing and freezes when paused', () => {
  const playing = {
    positionMs: 30_000,
    durationMs: 120_000,
    rate: 1.5,
    isPlaying: true,
    serverTimeMs: 0,
    hasToast: false,
    toastKey: null,
  };
  // After 2000ms at 1.5x -> 33_000 / 120_000 = 0.275
  assert.ok(Math.abs(extrapolateProgressRatio(playing, 2000) - 0.275) < 1e-6);
  // Safety-capped to max 5000ms extrapolation if server sync pauses (37_500 / 120_000 = 0.3125)
  assert.ok(Math.abs(extrapolateProgressRatio(playing, 200_000) - 0.3125) < 1e-6);
  // Clamped to 1.0 at end of track
  const nearEnd = { ...playing, positionMs: 118_000 };
  assert.equal(extrapolateProgressRatio(nearEnd, 3000), 1);

  const paused = { ...playing, isPlaying: false };
  assert.equal(extrapolateProgressRatio(paused, 5000), 0.25);
});

test('overlayAnimationClass mounts desktop-side-panel immediately without slide delay', () => {
  assert.equal(
    overlayAnimationClass('desktop-side-panel', false, false),
    undefined,
  );
  assert.equal(
    overlayAnimationClass('desktop-side-panel', false, true),
    undefined,
  );
});

test('computeAmbientRampRate is refresh-rate-independent across 60Hz and 120Hz', () => {
  // Two 8.33ms steps (120Hz) should equal one 16.67ms step (60Hz)
  const one60Hz = computeAmbientRampRate(0, 1, 16.6667, 110);
  const step1 = computeAmbientRampRate(0, 1, 8.33335, 110);
  const two120Hz = computeAmbientRampRate(step1, 1, 8.33335, 110);
  assert.ok(Math.abs(one60Hz - two120Hz) < 1e-4, `expected 60Hz (${one60Hz}) == 120Hz (${two120Hz})`);
  // Snaps cleanly to target once within epsilon
  assert.equal(computeAmbientRampRate(0.995, 1, 16.67, 110), 1);
  assert.equal(computeAmbientRampRate(0.005, 0, 16.67, 110), 0);
});

test('computeSheetDismissOffsetPx clears sheet panel off-screen downward', () => {
  assert.equal(computeSheetDismissOffsetPx(320), 352);
  assert.equal(computeSheetDismissOffsetPx(100), 272);
  assert.equal(computeSheetDismissOffsetPx(Number.NaN), 392);
});

test('computeWaapiProgressSpec computes bounded compositor scaleX animation and skips paused tracks', () => {
  const spec = computeWaapiProgressSpec({
    positionMs: 30_000,
    durationMs: 120_000,
    rate: 1.5,
    isPlaying: true,
  });
  assert.ok(spec);
  assert.equal(spec.startRatio, 0.25);
  assert.equal(spec.durationMs, 5000);
  // 30_000 + 5000 * 1.5 = 37_500 -> ratio 0.3125 -> scale = 0.3125 / 0.25 = 1.25
  assert.ok(Math.abs(spec.endScale - 1.25) < 1e-6);

  // Near track end caps duration to remaining track wall time and never overshoots 100%
  const nearEnd = computeWaapiProgressSpec({
    positionMs: 118_000,
    durationMs: 120_000,
    rate: 1.0,
    isPlaying: true,
  });
  assert.ok(nearEnd);
  assert.equal(nearEnd.durationMs, 2000);
  assert.ok(nearEnd.startRatio * nearEnd.endScale <= 1 + 1e-6);

  // Paused returns null
  assert.equal(
    computeWaapiProgressSpec({
      positionMs: 30_000,
      durationMs: 120_000,
      rate: 1.0,
      isPlaying: false,
    }),
    null,
  );
});

test('computeStoryboardCrop maps hover timestamps across sheets and tiles safely', () => {
  const spec = {
    templateUrl: 'https://i.ytimg.com/sb/abc/storyboard3_L2/M$M.jpg',
    frameWidth: 160,
    frameHeight: 90,
    cols: 5,
    rows: 5,
    intervalMs: 2000,
    frameCount: 60,
  };
  const first = computeStoryboardCrop(spec, 0);
  assert.ok(first);
  assert.equal(first.sheetIndex, 0);
  assert.equal(first.xPx, 0);
  assert.equal(first.yPx, 0);
  assert.equal(first.sheetUrl, 'https://i.ytimg.com/sb/abc/storyboard3_L2/M0.jpg');

  // Frame 26 (52s) lands on sheet 1, index 1 -> col 1, row 0
  const sheet1 = computeStoryboardCrop(spec, 52_000);
  assert.ok(sheet1);
  assert.equal(sheet1.sheetIndex, 1);
  assert.equal(sheet1.frameIndex, 26);
  assert.equal(sheet1.xPx, 160);
  assert.equal(sheet1.yPx, 0);
  assert.equal(sheet1.sheetUrl, 'https://i.ytimg.com/sb/abc/storyboard3_L2/M1.jpg');

  // Invalid specs return null
  assert.equal(computeStoryboardCrop(null, 5000), null);
  assert.equal(computeStoryboardCrop({ ...spec, cols: 0 }, 5000), null);
});

test('formatChapterHoverLabel pairs timestamp with matching chapter title', () => {
  const chapters = [
    { startSecs: 0, title: 'Intro' },
    { startSecs: 90, title: 'Chorus' },
    { startSecs: 240, title: 'Outro' },
  ];
  assert.equal(formatChapterHoverLabel(15_000, chapters), '0:15 · Intro');
  assert.equal(formatChapterHoverLabel(102_000, chapters), '1:42 · Chorus');
  assert.equal(formatChapterHoverLabel(300_000, chapters), '5:00 · Outro');
  assert.equal(formatChapterHoverLabel(45_000, []), '0:45');
});

test('shouldShowDelayedSpinner gates buffering indicator strictly past delay threshold', () => {
  assert.equal(shouldShowDelayedSpinner(null, 1000), false);
  assert.equal(shouldShowDelayedSpinner(1000, 1200, 300), false);
  assert.equal(shouldShowDelayedSpinner(1000, 1300, 300), false);
  assert.equal(shouldShowDelayedSpinner(1000, 1301, 300), true);
  assert.equal(shouldShowDelayedSpinner(Number.NaN, 1500, 300), false);
});

test('readVideoResumeSecs and writeVideoResumeSecs safely no-op outside browser or on unsafe IDs', () => {
  assert.equal(readVideoResumeSecs('dQw4w9WgXcQ'), 0);
  assert.equal(readVideoResumeSecs('../bad-id'), 0);
  assert.doesNotThrow(() => writeVideoResumeSecs('dQw4w9WgXcQ', 42, 300));
  assert.doesNotThrow(() => writeVideoResumeSecs('bad/id', 42, 300));
});

