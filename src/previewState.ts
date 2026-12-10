/**
 * @license
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

export interface NshBorderSide {
  width: number;
  color: string | null;
}

export interface NshSpan {
  text: string;
  color: string | null;
  fontSize: number;
  fontWeight: number;
  italic: boolean;
  tabularNums: boolean;
  lineHeight: number;
}

export interface NshNode {
  id: number;
  kind: 'view' | 'text' | 'scroll' | 'input' | 'image';
  x: number;
  y: number;
  w: number;
  h: number;
  bg: string | null;
  radii: [number, number, number, number];
  borders: [NshBorderSide, NshBorderSide, NshBorderSide, NshBorderSide];
  opacity: number;
  backdropBlurPx: number;
  overflowHidden: boolean;
  text: string | null;
  spans: NshSpan[];
  textAlign: 'left' | 'center' | 'right' | 'justify';
  maxLines: number;
  contentX: number;
  contentY: number;
  contentW: number;
  contentH: number;
  imageUri: string | null;
  pressable: boolean;
  scrollable: boolean;
  scrollHorizontal: boolean;
  scrollContentW: number;
  scrollContentH: number;
  scrollX: number;
  scrollY: number;
  isInput: boolean;
  inputValue: string;
  inputPlaceholder: string;
  inputColor: string | null;
  inputPlaceholderColor: string | null;
  inputFontSize: number;
  testId: string | null;
  a11yLabel: string | null;
  a11yRole?: string | null;
  a11yLive?: string | null;
  disabled?: boolean;
  pointerNone: boolean;
  children: NshNode[];
}

export type PreviewDevice = 'compact' | 'android' | 'desktop';

export interface NshAmbientPayload {
  base: string;
  accent: string;
  complementary: string;
  dynamicEnabled?: boolean;
  immersiveStage?: boolean;
  reducedMotion: boolean;
  isPlaying: boolean;
}

export interface NshPlaybackTelemetry {
  positionMs: number;
  durationMs: number;
  rate: number;
  isPlaying: boolean;
  serverTimeMs: number;
  hasToast: boolean;
  toastKey: string | null;
}

export interface NshVideoChapter {
  startSecs: number;
  title: string;
}

export interface NshStoryboardSpec {
  templateUrl: string;
  frameWidth: number;
  frameHeight: number;
  cols: number;
  rows: number;
  intervalMs: number;
  frameCount: number;
}

export interface NshVideoSponsorSegment {
  category: string;
  startSecs: number;
  endSecs: number;
}

export interface NshVideoPlayerTelemetry {
  appMode: 'video' | 'music';
  videoTab:
    | 'home'
    | 'subscriptions'
    | 'shorts'
    | 'trending'
    | 'watch'
    | 'channel'
    | 'search'
    | 'library';
  videoId: string | null;
  isPlaying: boolean;
  positionMs: number;
  durationMs: number;
  bufferedMs: number;
  baseRate: number;
  effectiveRate: number;
  isHolding2x: boolean;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  isPip: boolean;
  audioOnly: boolean;
  activeQuality: string;
  activeCaptionLang: string | null;
  loadingStartedAtMs: number | null;
  chapters: NshVideoChapter[];
  storyboard: NshStoryboardSpec | null;
  sponsorSegments: NshVideoSponsorSegment[];
  videoThemePreset?: string;
  title?: string | null;
  channelName?: string | null;
  thumbnailUrl?: string | null;
}

export interface NshTreeResponse {
  version: number;
  engine: string;
  device: PreviewDevice;
  scheme: 'dark' | 'light';
  width: number;
  height: number;
  apkAvailable: boolean;
  apkSizeBytes: number;
  ambient?: NshAmbientPayload;
  playback?: NshPlaybackTelemetry;
  videoPlayer?: NshVideoPlayerTelemetry;
  root: NshNode | null;
}

/**
 * Formats HTTP or network errors from the NSH preview proxy into clean,
 * recoverable human-readable copy without exposing raw JSON or HTML payloads.
 */
export function formatHostError(status: number, rawBody: string): string {
  const trimmed = rawBody.trim();
  if (trimmed.startsWith('{')) {
    try {
      const parsed = JSON.parse(trimmed) as { error?: string; detail?: string };
      if (status === 503) {
        return 'Raag is still starting up. Wait a moment or select Retry Connection.';
      }
      if (parsed.error && typeof parsed.error === 'string') {
        const clean = parsed.error.trim().replace(/\.+$/, '');
        return `${clean}. Select Retry Connection to try again.`;
      }
    } catch {
      // Fall through to status-based messaging
    }
  }
  if (status === 503) {
    return 'The Pure Rust NSH preview engine is still starting up. Wait a moment or select Retry Connection.';
  }
  if (status >= 400) {
    return `Preview engine returned HTTP ${status}. Check that nsh_preview is running and select Retry Connection.`;
  }
  return 'Could not reach the Pure Rust NSH preview engine. Wait a moment or select Retry Connection.';
}

/**
 * Explicit finite state machine for the Pure-Rust NSH web preview host.
 * Replaces the implicit `(tree, error, busy)` product state and adds monotonic
 * request sequence fencing so out-of-order HTTP responses never clobber newer UI state.
 */
export type PreviewState =
  | {
      status: 'booting';
      tree: null;
      error: null;
      inFlightCount: number;
      lastAppliedSeq: number;
    }
  | {
      status: 'ready';
      tree: NshTreeResponse;
      error: null;
      inFlightCount: number;
      lastAppliedSeq: number;
    }
  | {
      status: 'error';
      tree: null;
      error: string;
      inFlightCount: number;
      lastAppliedSeq: number;
    };

export type PreviewAction =
  | { type: 'request_started' }
  | { type: 'tree_received'; seq: number; tree: NshTreeResponse }
  | { type: 'request_failed'; seq: number; message: string }
  | { type: 'request_settled' };

export const INITIAL_PREVIEW_STATE: PreviewState = {
  status: 'booting',
  tree: null,
  error: null,
  inFlightCount: 0,
  lastAppliedSeq: 0,
};

export function previewReducer(
  state: PreviewState,
  action: PreviewAction,
): PreviewState {
  switch (action.type) {
    case 'request_started':
      return {
        ...state,
        inFlightCount: state.inFlightCount + 1,
      };

    case 'tree_received': {
      const nextInFlight = Math.max(0, state.inFlightCount - 1);
      const isNewer =
        state.tree === null ||
        action.tree.version > state.tree.version ||
        (action.tree.version === state.tree.version && action.seq >= state.lastAppliedSeq);
      if (!isNewer) {
        return {
          ...state,
          inFlightCount: nextInFlight,
        };
      }
      return {
        status: 'ready',
        tree: action.tree,
        error: null,
        inFlightCount: nextInFlight,
        lastAppliedSeq: Math.max(state.lastAppliedSeq, action.seq),
      };
    }

    case 'request_failed': {
      const nextInFlight = Math.max(0, state.inFlightCount - 1);
      if (action.seq < state.lastAppliedSeq) {
        return {
          ...state,
          inFlightCount: nextInFlight,
        };
      }
      return {
        status: 'error',
        tree: null,
        error: action.message,
        inFlightCount: nextInFlight,
        lastAppliedSeq: action.seq,
      };
    }

    case 'request_settled':
      return {
        ...state,
        inFlightCount: Math.max(0, state.inFlightCount - 1),
      };
  }
}

/** Strictly cap glass backdrop blur below 20px for crisp 60/120fps compositing. */
export const MAX_BACKDROP_BLUR_PX = 18;

/** Flick-to-dismiss velocity threshold in px/ms (emil-design-eng drawer rule). */
export const SHEET_DISMISS_VELOCITY_PX_MS = 0.11;

export function clampBackdropBlurPx(blurPx: number): number {
  if (!Number.isFinite(blurPx) || blurPx <= 0) return 0;
  return Math.min(blurPx, MAX_BACKDROP_BLUR_PX);
}

export function resolveAmbientPlaybackRate(
  isPlaying: boolean,
  reducedMotion: boolean,
  isImmersive = true,
): number {
  if (reducedMotion || !isPlaying || !isImmersive) return 0;
  return 1.0;
}

/**
 * Refresh-rate-independent exponential damping step for WAAPI ambient `playbackRate`
 * transitions (`tauMs = 110ms` matches calm physical deceleration on 60Hz/120Hz/240Hz displays).
 */
export function computeAmbientRampRate(
  current: number,
  target: number,
  dtMs: number,
  tauMs = 110,
): number {
  if (!Number.isFinite(current) || !Number.isFinite(target)) return 0;
  const clampedDt = Math.max(0, Math.min(100, Number.isFinite(dtMs) ? dtMs : 16.67));
  const safeTau = Math.max(1, Number.isFinite(tauMs) ? tauMs : 110);
  const alpha = 1 - Math.exp(-clampedDt / safeTau);
  const next = current + (target - current) * alpha;
  return Math.abs(target - next) < 0.012 ? target : next;
}

/**
 * Off-screen downward travel target (in px) for a dismissed mobile sheet so release
 * continues smoothly out of view instead of snapping back up while awaiting unmount.
 */
export function computeSheetDismissOffsetPx(panelHeight: number): number {
  const safeHeight = Number.isFinite(panelHeight) ? Math.max(240, panelHeight) : 360;
  return Math.ceil(safeHeight + 32);
}

export function shouldDismissSheetSwipe(deltaY: number, elapsedMs: number): boolean {
  if (deltaY <= 0) return false;
  const velocity = deltaY / Math.max(1, elapsedMs);
  return deltaY > 96 || velocity > SHEET_DISMISS_VELOCITY_PX_MS;
}

export interface DragSample {
  y: number;
  t: number;
}

/**
 * Apple rubber-band resistance curve (`c = 0.55`) for mobile sheets:
 * - Downward drag (`deltaY >= 0`) tracks the pointer 1:1.
 * - Upward pull past the top detent (`deltaY < 0`) yields with asymptotic resistance.
 */
export function rubberBandOffset(deltaY: number, dimension = 320): number {
  if (!Number.isFinite(deltaY) || deltaY === 0) return 0;
  if (deltaY > 0) return deltaY;
  const d = Math.abs(deltaY);
  const dim = Math.max(64, Number.isFinite(dimension) ? dimension : 320);
  const c = 0.55;
  return -((c * d * dim) / (dim + c * d));
}

/**
 * Computes instantaneous downward pointer velocity in px/ms over a recent rolling window
 * (up to 100ms) so flick gestures reflect release momentum rather than whole-drag average speed.
 */
export function computeDragVelocityPxMs(samples: readonly DragSample[]): number {
  if (samples.length < 2) return 0;
  const latest = samples[samples.length - 1];
  let anchor = samples[samples.length - 2];
  for (let i = samples.length - 2; i >= 0; i--) {
    const candidate = samples[i];
    if (latest.t - candidate.t > 100) break;
    anchor = candidate;
  }
  const dt = latest.t - anchor.t;
  if (dt <= 0) return 0;
  return (latest.y - anchor.y) / dt;
}

/**
 * Apple WWDC exponential deceleration projection (`d = 0.998` default, `v` in px/ms).
 */
export function projectMomentumPx(velocityPxMs: number, decel = 0.998): number {
  if (!Number.isFinite(velocityPxMs) || velocityPxMs === 0) return 0;
  return (velocityPxMs * decel) / (1 - decel);
}

/**
 * Decides whether releasing a pointer-captured sheet drag should dismiss it based on
 * either committed travel distance (> 96px) or deliberate downward flick velocity (> 0.11 px/ms).
 */
export function shouldDismissSheetWithVelocity(
  deltaY: number,
  velocityPxMs: number,
): boolean {
  if (deltaY <= 0) return false;
  return deltaY > 96 || (deltaY > 24 && velocityPxMs > SHEET_DISMISS_VELOCITY_PX_MS);
}

export function overlayAnimationClass(
  testId: string | null | undefined,
  isPhoneViewport: boolean,
  reducedMotion: boolean,
): string | undefined {
  if (!testId) return undefined;
  const isAnimatedOverlay =
    testId === 'shortcuts-popover' ||
    testId === 'volume-popover' ||
    testId === 'floating-miniplayer' ||
    testId === 'global-status-toast' ||
    testId === 'modal-sheet-panel';
  if (!isAnimatedOverlay) return undefined;
  if (reducedMotion) {
    // Reduced motion drops spatial movement/scale while preserving a gentle opacity crossfade
    return 'nsh-reduced-fade';
  }
  switch (testId) {
    case 'shortcuts-popover':
      return 'nsh-popover-enter nsh-popover-from-top-right';
    case 'volume-popover':
      return 'nsh-popover-enter nsh-popover-from-bottom-right';
    case 'floating-miniplayer':
      return 'nsh-popover-enter nsh-popover-from-bottom-right';
    case 'global-status-toast':
      return 'nsh-toast-enter';
    case 'modal-sheet-panel':
      return isPhoneViewport
        ? 'nsh-drawer-mobile'
        : 'nsh-popover-enter nsh-popover-from-center';
    default:
      return undefined;
  }
}

export interface MobileInputHints {
  type: 'search' | 'email' | 'url' | 'text';
  inputMode: 'search' | 'email' | 'url' | 'text';
  enterKeyHint: 'search' | 'send' | 'go' | 'done';
  autoCapitalize: 'none' | 'sentences';
  autoCorrect: 'off' | 'on';
  spellCheck: boolean;
}

/**
 * Infers native mobile keyboard hints (type, inputMode, enterKeyHint, autocapitalize)
 * from an NSH input node's testId, placeholder, and accessibility label without
 * hardcoding app screen state into the host shell.
 */
export function resolveInputHints(
  node: Pick<NshNode, 'testId' | 'inputPlaceholder' | 'a11yLabel'>,
): MobileInputHints {
  const signature = `${node.testId ?? ''} ${node.inputPlaceholder ?? ''} ${node.a11yLabel ?? ''}`.toLowerCase();
  if (signature.includes('search') || signature.includes('query') || signature.includes('filter')) {
    return {
      type: 'search',
      inputMode: 'search',
      enterKeyHint: 'search',
      autoCapitalize: 'none',
      autoCorrect: 'off',
      spellCheck: false,
    };
  }
  if (signature.includes('url') || signature.includes('http') || signature.includes('relay') || signature.includes('endpoint')) {
    return {
      type: 'url',
      inputMode: 'url',
      enterKeyHint: 'go',
      autoCapitalize: 'none',
      autoCorrect: 'off',
      spellCheck: false,
    };
  }
  if (signature.includes('email')) {
    return {
      type: 'email',
      inputMode: 'email',
      enterKeyHint: 'done',
      autoCapitalize: 'none',
      autoCorrect: 'off',
      spellCheck: false,
    };
  }
  if (signature.includes('chat') || signature.includes('message') || signature.includes('room') || signature.includes('code')) {
    return {
      type: 'text',
      inputMode: 'text',
      enterKeyHint: 'send',
      autoCapitalize: signature.includes('code') ? 'none' : 'sentences',
      autoCorrect: signature.includes('code') ? 'off' : 'on',
      spellCheck: !signature.includes('code'),
    };
  }
  return {
    type: 'text',
    inputMode: 'text',
    enterKeyHint: 'done',
    autoCapitalize: 'sentences',
    autoCorrect: 'on',
    spellCheck: true,
  };
}

/**
 * Parses an `rgb(r, g, b)` color string into a 3-tuple of clamped 0..255 channels.
 */
export function parseRgbTuple(value: string | null | undefined): [number, number, number] | null {
  if (!value) return null;
  const match = value.match(/rgb\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)/i);
  if (!match) return null;
  const clamp = (n: number) => Math.max(0, Math.min(255, n));
  return [clamp(Number(match[1])), clamp(Number(match[2])), clamp(Number(match[3]))];
}

function rgbToHex([r, g, b]: [number, number, number]): string {
  const hex = (n: number) => n.toString(16).padStart(2, '0');
  return `#${hex(r)}${hex(g)}${hex(b)}`;
}

/**
 * Computes the browser/OS status-bar `<meta name="theme-color">` value matching
 * the active color scheme and live ambient cover-art base tone.
 */
export function resolveThemeColor(
  scheme: 'dark' | 'light',
  ambient?: Pick<NshAmbientPayload, 'base' | 'dynamicEnabled'>,
): string {
  if (ambient && ambient.dynamicEnabled !== false) {
    const rgb = parseRgbTuple(ambient.base);
    if (rgb) {
      return rgbToHex(rgb);
    }
  }
  return scheme === 'light' ? '#faf9f7' : '#09090b';
}

export interface ScrollAxisPolicy {
  className: string;
  touchAction: 'pan-y';
  overscrollBehaviorX: 'contain' | 'none';
  overscrollBehaviorY: 'contain' | 'auto';
}

/**
 * Returns touch-action and overscroll isolation rules for horizontal carousels vs vertical feeds.
 * Horizontal carousels keep `touch-action: pan-y` so vertical page scroll never locks up on mobile.
 */
export function resolveScrollPolicy(scrollHorizontal: boolean): ScrollAxisPolicy {
  if (scrollHorizontal) {
    return {
      className: 'nsh-scroll nsh-scroll-x',
      touchAction: 'pan-y',
      overscrollBehaviorX: 'contain',
      overscrollBehaviorY: 'auto',
    };
  }
  return {
    className: 'nsh-scroll nsh-scroll-y',
    touchAction: 'pan-y',
    overscrollBehaviorX: 'none',
    overscrollBehaviorY: 'contain',
  };
}

/**
 * Builds a subtle ytm-rs ambient aura radial gradient for the host stage behind the viewport frame.
 */
export function resolveStageGlow(
  scheme: 'dark' | 'light',
  ambient?: Pick<NshAmbientPayload, 'accent' | 'complementary' | 'dynamicEnabled'>,
): string | undefined {
  if (!ambient || ambient.dynamicEnabled === false) return undefined;
  const accent = parseRgbTuple(ambient.accent);
  const comp = parseRgbTuple(ambient.complementary);
  if (!accent || !comp) return undefined;
  const a1 = scheme === 'dark' ? 0.22 : 0.14;
  const a2 = scheme === 'dark' ? 0.16 : 0.10;
  return `radial-gradient(62% 54% at 22% 18%, rgba(${accent[0]}, ${accent[1]}, ${accent[2]}, ${a1}) 0%, transparent 72%), radial-gradient(58% 52% at 80% 82%, rgba(${comp[0]}, ${comp[1]}, ${comp[2]}, ${a2}) 0%, transparent 74%)`;
}

export interface OpticalTypeMetrics {
  lineHeight: number;
  letterSpacing: string;
}

/**
 * Apple optical typography scale: tighter leading & negative tracking for display/karaoke titles,
 * balanced leading for body text, and slight positive tracking for small metadata captions.
 */
export function opticalTypeMetrics(fontPx: number): OpticalTypeMetrics {
  if (fontPx >= 28) return { lineHeight: 1.12, letterSpacing: '-0.025em' };
  if (fontPx >= 20) return { lineHeight: 1.2, letterSpacing: '-0.015em' };
  if (fontPx >= 16) return { lineHeight: 1.34, letterSpacing: '-0.008em' };
  if (fontPx >= 13) return { lineHeight: 1.45, letterSpacing: '0em' };
  return { lineHeight: 1.35, letterSpacing: '0.015em' };
}

/**
 * Formats a scrub hover/drag preview position in milliseconds into crisp tabular `m:ss` or `h:mm:ss`.
 */
export function formatScrubTimestamp(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '0:00';
  const totalSeconds = Math.floor(ms / 1000);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
  }
  return `${minutes}:${String(seconds).padStart(2, '0')}`;
}

/**
 * Extrapolates live playback progress ratio `[0, 1]` smoothly between server ticks
 * so progress bars animate via GPU `scaleX()` at 60/120fps without React state churn.
 */
export function extrapolateProgressRatio(
  playback: Pick<NshPlaybackTelemetry, 'positionMs' | 'durationMs' | 'rate' | 'isPlaying'> | null | undefined,
  elapsedSinceSyncMs: number,
): number {
  if (!playback || playback.durationMs <= 0) return 0;
  const clampedElapsed = Math.max(0, Math.min(5000, elapsedSinceSyncMs));
  const rate = playback.isPlaying ? Math.max(0.25, Math.min(3.0, playback.rate || 1)) : 0;
  const estMs = playback.positionMs + clampedElapsed * rate;
  return Math.max(0, Math.min(1, estMs / playback.durationMs));
}

export interface WaapiProgressSpec {
  startRatio: number;
  endScale: number;
  durationMs: number;
}

/**
 * Computes a bounded compositor-only WAAPI `scaleX` extrapolation spec between server ticks,
 * avoiding per-frame JS `requestAnimationFrame` loops on progress bars.
 */
export function computeWaapiProgressSpec(
  playback: Pick<NshPlaybackTelemetry, 'positionMs' | 'durationMs' | 'rate' | 'isPlaying'> | null | undefined,
  maxExtrapolateMs = 5000,
): WaapiProgressSpec | null {
  if (!playback || !playback.isPlaying || playback.durationMs <= 0) return null;
  const rate = Math.max(0.25, Math.min(3.0, playback.rate || 1));
  const startRatio = Math.max(0, Math.min(1, playback.positionMs / playback.durationMs));
  if (startRatio <= 0.001 || startRatio >= 1) return null;
  const remainingTrackMs = Math.max(0, playback.durationMs - playback.positionMs);
  const remainingWallMs = remainingTrackMs / rate;
  const durationMs = Math.min(maxExtrapolateMs, remainingWallMs);
  if (durationMs < 50) return null;
  const endPositionMs = Math.min(playback.durationMs, playback.positionMs + durationMs * rate);
  const endRatio = Math.min(1, endPositionMs / playback.durationMs);
  const endScale = Math.max(1, endRatio / startRatio);
  return { startRatio, endScale, durationMs };
}

export const VIDEO_RESUME_STORAGE_PREFIX = 'raag:video-resume:';

function isSafeStorageVideoId(videoId: string): boolean {
  return /^[A-Za-z0-9_-]{1,64}$/.test(videoId);
}

/**
 * Reads a persisted resume timestamp (in whole seconds) for a given video ID.
 * Returns `0` when absent, malformed, or unavailable in the current environment.
 */
export function readVideoResumeSecs(videoId: string): number {
  if (!isSafeStorageVideoId(videoId) || typeof window === 'undefined') return 0;
  try {
    const raw = window.localStorage.getItem(`${VIDEO_RESUME_STORAGE_PREFIX}${videoId}`);
    if (!raw) return 0;
    const parsed = Number.parseInt(raw, 10);
    return Number.isFinite(parsed) && parsed >= 5 ? parsed : 0;
  } catch {
    return 0;
  }
}

/**
 * Persists a video playback resume position to localStorage.
 * Automatically clears completed videos (>= 95%) and ignores positions < 5s.
 */
export function writeVideoResumeSecs(
  videoId: string,
  positionSecs: number,
  durationSecs: number,
): void {
  if (!isSafeStorageVideoId(videoId) || typeof window === 'undefined') return;
  try {
    const key = `${VIDEO_RESUME_STORAGE_PREFIX}${videoId}`;
    const cleanPos = Math.max(0, Math.floor(positionSecs));
    const cleanDur = Math.max(0, Math.floor(durationSecs));
    if (cleanDur > 0 && cleanPos / cleanDur >= 0.95) {
      window.localStorage.removeItem(key);
      return;
    }
    if (cleanPos < 5) {
      return;
    }
    window.localStorage.setItem(key, String(cleanPos));
  } catch {
    // Ignore storage quota or privacy-mode failures
  }
}

export interface StoryboardCropResult {
  sheetUrl: string;
  sheetIndex: number;
  frameIndex: number;
  xPx: number;
  yPx: number;
  widthPx: number;
  heightPx: number;
  sheetWidthPx: number;
  sheetHeightPx: number;
}

/**
 * Resolves the exact storyboard sprite sheet URL and tile crop coordinates for a hover timestamp.
 */
export function computeStoryboardCrop(
  spec: NshStoryboardSpec | null | undefined,
  hoverMs: number,
): StoryboardCropResult | null {
  if (
    !spec ||
    spec.cols <= 0 ||
    spec.rows <= 0 ||
    spec.frameWidth <= 0 ||
    spec.frameHeight <= 0 ||
    !Number.isFinite(hoverMs)
  ) {
    return null;
  }
  const interval = Math.max(1000, spec.intervalMs);
  const clampedHover = Math.max(0, hoverMs);
  const maxIdx = Math.max(0, spec.frameCount - 1);
  const frameIndex = Math.min(maxIdx, Math.floor(clampedHover / interval));
  const framesPerSheet = Math.max(1, spec.cols * spec.rows);
  const sheetIndex = Math.floor(frameIndex / framesPerSheet);
  const inSheet = frameIndex % framesPerSheet;
  const col = inSheet % spec.cols;
  const row = Math.floor(inSheet / spec.cols);
  const sheetUrl = spec.templateUrl.replace('$M', String(sheetIndex));
  return {
    sheetUrl,
    sheetIndex,
    frameIndex,
    xPx: col * spec.frameWidth,
    yPx: row * spec.frameHeight,
    widthPx: spec.frameWidth,
    heightPx: spec.frameHeight,
    sheetWidthPx: spec.cols * spec.frameWidth,
    sheetHeightPx: spec.rows * spec.frameHeight,
  };
}

/**
 * Formats a video scrub timestamp paired with the active chapter title (if any).
 */
export function formatChapterHoverLabel(
  hoverMs: number,
  chapters: readonly NshVideoChapter[],
): string {
  const ts = formatScrubTimestamp(hoverMs);
  if (!chapters.length) return ts;
  const hoverSecs = Math.max(0, Math.floor(hoverMs / 1000));
  let activeTitle: string | null = null;
  for (const ch of chapters) {
    if (hoverSecs >= ch.startSecs) {
      activeTitle = ch.title;
    } else {
      break;
    }
  }
  return activeTitle ? `${ts} · ${activeTitle}` : ts;
}

/**
 * Returns true strictly when buffering has persisted beyond the delayed-spinner threshold (default 300ms).
 */
export function shouldShowDelayedSpinner(
  loadingStartedMs: number | null | undefined,
  nowMs: number,
  delayMs = 300,
): boolean {
  if (loadingStartedMs === null || loadingStartedMs === undefined) return false;
  if (!Number.isFinite(loadingStartedMs) || !Number.isFinite(nowMs)) return false;
  return nowMs - loadingStartedMs > delayMs;
}




