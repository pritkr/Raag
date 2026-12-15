/**
 * @license
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import React, { useCallback, useEffect, useReducer, useRef, useState } from 'react';
import {
  Download,
  Maximize2,
  Monitor,
  Moon,
  Pause,
  Play,
  RefreshCw,
  Smartphone,
  Sun,
  X,
} from 'lucide-react';
import {
  INITIAL_PREVIEW_STATE,
  clampBackdropBlurPx,
  computeAmbientRampRate,
  computeDragVelocityPxMs,
  computeSheetDismissOffsetPx,
  computeStoryboardCrop,
  computeWaapiProgressSpec,
  formatChapterHoverLabel,
  formatHostError,
  formatScrubTimestamp,
  opticalTypeMetrics,
  overlayAnimationClass,
  previewReducer,
  projectMomentumPx,
  readVideoResumeSecs,
  resolveAmbientPlaybackRate,
  resolveInputHints,
  resolveScrollPolicy,
  resolveStageGlow,
  resolveThemeColor,
  rubberBandOffset,
  shouldDismissSheetWithVelocity,
  shouldShowDelayedSpinner,
  writeVideoResumeSecs,
  type DragSample,
  type NshAmbientPayload,
  type NshBorderSide,
  type NshNode,
  type NshTreeResponse,
  type PreviewDevice,
} from './previewState';

function borderCss(side: NshBorderSide): string | undefined {
  if (side.width > 0 && side.color) {
    return `${side.width}px solid ${side.color}`;
  }
  return undefined;
}

function radiiCss(r: [number, number, number, number]): string | undefined {
  if (r[0] === 0 && r[1] === 0 && r[2] === 0 && r[3] === 0) return undefined;
  return `${r[0]}px ${r[1]}px ${r[2]}px ${r[3]}px`;
}

function collectText(node: NshNode): string {
  if (node.text) return node.text;
  return node.children.map(collectText).filter(Boolean).join(' ').trim();
}

function logicalTextAlign(
  align: NshNode['textAlign'],
): React.CSSProperties['textAlign'] {
  if (align === 'right') return 'end';
  if (align === 'center') return 'center';
  if (align === 'justify') return 'justify';
  return 'start';
}

const IS_HEADLESS_BROWSER =
  typeof navigator !== 'undefined' &&
  (navigator.webdriver === true || /HeadlessChrome/i.test(navigator.userAgent));

const SHEET_OVERLAY_IDS = new Set([
  'track-action-sheet',
  'add-to-playlist-sheet',
  'sleep-timer-sheet',
  'speed-sheet',
  'cast-picker-overlay',
]);

const MICRO_FEEDBACK_BUTTON_IDS = new Set([
  'player-bar-like-btn',
  'np-like-btn',
  'player-bar-play-btn',
  'np-play-btn',
]);

function findCloseButtonId(node: NshNode): number | null {
  if (node.pressable) {
    const label = (node.a11yLabel || collectText(node)).trim().toLowerCase();
    if (label === 'close' || label === 'cancel' || label === 'done') {
      return node.id;
    }
  }
  for (const child of node.children) {
    const found = findCloseButtonId(child);
    if (found !== null) return found;
  }
  return null;
}

function ambientPaletteKey(a: NshAmbientPayload): string {
  return `${a.base}|${a.accent}|${a.complementary}`;
}

function orbGradient(rgb: string, peakAlpha: number, boost: number): string {
  const m = rgb.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/);
  if (!m) {
    return `radial-gradient(closest-side, ${rgb} 0%, transparent 100%)`;
  }
  const [, r, g, b] = m;
  const peak = Math.min(0.96, peakAlpha * boost);
  const a1 = (peak * 0.94).toFixed(3);
  const a2 = (peak * 0.62).toFixed(3);
  const a3 = (peak * 0.24).toFixed(3);
  const a4 = (peak * 0.06).toFixed(3);
  return `radial-gradient(closest-side, rgba(${r},${g},${b},${a1}) 0%, rgba(${r},${g},${b},${a2}) 38%, rgba(${r},${g},${b},${a3}) 68%, rgba(${r},${g},${b},${a4}) 86%, rgba(${r},${g},${b},0) 100%)`;
}


interface AmbientCanvasLayerProps {
  palette: NshAmbientPayload;
  opacity: number;
  layerRef?: React.RefObject<HTMLDivElement | null>;
}

function AmbientCanvasLayer({ palette, opacity, layerRef }: AmbientCanvasLayerProps) {
  const baseMatch = palette.base.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/);
  const isDarkBase = baseMatch
    ? Number(baseMatch[1]) + Number(baseMatch[2]) + Number(baseMatch[3]) < 360
    : true;
  const boost = 1.22;
  const staticMode = Boolean(palette.reducedMotion);

  return (
    <div
      ref={layerRef}
      className="nsh-ambient-layer"
      style={{
        position: 'absolute',
        inset: 0,
        backgroundColor: palette.base,
        opacity,
        overflow: 'hidden',
      }}
    >
      {/* Primary cover-art color bloom — pure source-over alpha (zero blend readback) */}
      <div
        className={staticMode ? undefined : 'nsh-ambient-blob-a'}
        style={{
          position: 'absolute',
          insetInlineStart: '-20%',
          top: '-24%',
          width: '88%',
          height: '96%',
          borderRadius: '9999px',
          background: orbGradient(palette.accent, isDarkBase ? 0.86 : 0.62, boost),
        }}
      />
      {/* Secondary/complementary cover-art color bloom — counter-orbital drift */}
      <div
        className={staticMode ? undefined : 'nsh-ambient-blob-b'}
        style={{
          position: 'absolute',
          insetInlineStart: '22%',
          top: '6%',
          width: '90%',
          height: '98%',
          borderRadius: '9999px',
          background: orbGradient(palette.complementary, isDarkBase ? 0.82 : 0.58, boost),
        }}
      />
      {/* Subtle diagonal accent lift for smooth ytm-rs depth */}
      <div
        className={staticMode ? undefined : 'nsh-ambient-blob-c'}
        style={{
          position: 'absolute',
          insetInlineStart: '-6%',
          top: '28%',
          width: '82%',
          height: '86%',
          borderRadius: '9999px',
          background: orbGradient(palette.accent, isDarkBase ? 0.52 : 0.36, boost),
        }}
      />
      {/* Soft top-right ambient sheen */}
      <div
        className={staticMode ? undefined : 'nsh-ambient-blob-d'}
        style={{
          position: 'absolute',
          insetInlineStart: '36%',
          top: '-22%',
          width: '76%',
          height: '82%',
          borderRadius: '9999px',
          background: orbGradient(palette.complementary, isDarkBase ? 0.56 : 0.40, boost),
        }}
      />
    </div>
  );
}

let cachedDitherTileUrl: string | null | undefined;

function getDitherTileDataUrl(): string | null {
  if (cachedDitherTileUrl !== undefined) return cachedDitherTileUrl;
  if (typeof document === 'undefined') {
    cachedDitherTileUrl = null;
    return null;
  }
  try {
    const size = 96;
    const canvas = document.createElement('canvas');
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      cachedDitherTileUrl = null;
      return null;
    }
    const img = ctx.createImageData(size, size);
    const data = img.data;
    // Deterministic xorshift32 triangular-distribution monochrome dither
    let seed = 0x9e3779b9;
    const nextUnit = () => {
      seed ^= seed << 13;
      seed ^= seed >>> 17;
      seed ^= seed << 5;
      return (seed >>> 0) / 4294967296;
    };
    for (let i = 0; i < data.length; i += 4) {
      const tri = (nextUnit() + nextUnit()) * 0.5;
      const v = Math.round(tri * 255);
      data[i] = v;
      data[i + 1] = v;
      data[i + 2] = v;
      data[i + 3] = 255;
    }
    ctx.putImageData(img, 0, 0);
    cachedDitherTileUrl = canvas.toDataURL('image/png');
  } catch {
    cachedDitherTileUrl = null;
  }
  return cachedDitherTileUrl;
}

interface AmbientBackdropViewProps {
  testId: string;
  baseStyle: React.CSSProperties;
  nodeBg: string | null;
  ambient: NshAmbientPayload;
}

/**
 * ytm-rs-style smooth moving blurred-glass ambient canvas:
 * - Compositor-only opacity cross-fade on track/palette changes (never transitions `background`)
 * - Smooth WAAPI `playbackRate` deceleration when paused/idle (never jumps back to keyframe 0%)
 * - Pre-baked 96px triangular-dither PNG tile to prevent 8-bit dark-mode gradient banding at 0ms/frame
 */
function AmbientBackdropView({
  testId,
  baseStyle,
  nodeBg,
  ambient,
}: AmbientBackdropViewProps) {
  const isImmersive =
    Boolean(ambient.immersiveStage) || testId === 'ambient-now-playing-backdrop';
  const containerRef = useRef<HTMLDivElement | null>(null);
  const currLayerRef = useRef<HTMLDivElement | null>(null);
  const phaseTimesRef = useRef<Record<string, number>>({});
  const currentRateRef = useRef<number>(
    resolveAmbientPlaybackRate(ambient.isPlaying, ambient.reducedMotion, isImmersive),
  );
  const [layers, setLayers] = useState<{
    prev: NshAmbientPayload | null;
    prevOpacity: number;
    curr: NshAmbientPayload;
    currKey: string;
    currVisible: boolean;
  }>(() => ({
    prev: null,
    prevOpacity: 1,
    curr: ambient,
    currKey: ambientPaletteKey(ambient),
    currVisible: true,
  }));

  const nextKey = ambientPaletteKey(ambient);

  useEffect(() => {
    setLayers((state) => {
      if (state.currKey === nextKey) {
        return { ...state, curr: ambient };
      }
      // Snapshot current orbital animation phases & live opacity so rapid track skips
      // never snap half-faded layers to opacity 1 or restart blobs out of phase.
      const currEl = currLayerRef.current;
      let liveOpacity = 1;
      if (currEl) {
        const parsed = Number.parseFloat(window.getComputedStyle(currEl).opacity);
        if (Number.isFinite(parsed)) {
          liveOpacity = Math.max(0.25, Math.min(1, parsed));
        }
        if (typeof currEl.getAnimations === 'function') {
          const nextPhases: Record<string, number> = {};
          for (const anim of currEl.getAnimations({ subtree: true })) {
            if (anim instanceof CSSAnimation && typeof anim.currentTime === 'number') {
              nextPhases[anim.animationName] = anim.currentTime;
            }
          }
          if (Object.keys(nextPhases).length > 0) {
            phaseTimesRef.current = nextPhases;
          }
        }
      }
      return {
        prev: state.curr,
        prevOpacity: state.currVisible ? liveOpacity : 0.65,
        curr: ambient,
        currKey: nextKey,
        currVisible: false,
      };
    });
  }, [nextKey, ambient]);

  useEffect(() => {
    if (layers.currVisible) return;
    // Phase-lock newly mounted curr blobs to prev's exact orbital timestamps before fading in
    const currEl = currLayerRef.current;
    if (currEl && typeof currEl.getAnimations === 'function') {
      const saved = phaseTimesRef.current;
      for (const anim of currEl.getAnimations({ subtree: true })) {
        if (anim instanceof CSSAnimation) {
          const phase = saved[anim.animationName];
          if (typeof phase === 'number' && Number.isFinite(phase)) {
            anim.currentTime = phase;
          }
          anim.playbackRate = currentRateRef.current;
        }
      }
    }
    let settledTimer: number | null = null;
    const raf = window.requestAnimationFrame(() => {
      setLayers((s) => ({ ...s, currVisible: true }));
      settledTimer = window.setTimeout(() => {
        setLayers((s) => (s.currVisible ? { ...s, prev: null, prevOpacity: 1 } : s));
      }, 280);
    });
    return () => {
      window.cancelAnimationFrame(raf);
      if (settledTimer !== null) window.clearTimeout(settledTimer);
    };
  }, [layers.currKey, layers.currVisible]);

  // Refresh-rate-independent WAAPI playbackRate ramp (1.0 playing <-> 0 paused / browse / reduced motion)
  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof el.getAnimations !== 'function') return;
    const targetRate = resolveAmbientPlaybackRate(
      ambient.isPlaying,
      ambient.reducedMotion,
      isImmersive,
    );
    const animations = el
      .getAnimations({ subtree: true })
      .filter((anim): anim is CSSAnimation => anim instanceof CSSAnimation);
    if (animations.length === 0) return;

    const applyRate = (rate: number) => {
      for (const anim of animations) {
        anim.playbackRate = rate;
      }
    };

    if (ambient.reducedMotion || !isImmersive || IS_HEADLESS_BROWSER) {
      const effective = IS_HEADLESS_BROWSER ? 0 : targetRate;
      currentRateRef.current = effective;
      applyRate(effective);
      return;
    }

    let rafId = 0;
    let lastTs = performance.now();
    const step = (now: number) => {
      const dtMs = Math.max(0, now - lastTs);
      lastTs = now;
      const nextRate = computeAmbientRampRate(currentRateRef.current, targetRate, dtMs, 110);
      currentRateRef.current = nextRate;
      applyRate(nextRate);
      if (nextRate === targetRate) return;
      rafId = window.requestAnimationFrame(step);
    };
    rafId = window.requestAnimationFrame(step);
    return () => window.cancelAnimationFrame(rafId);
  }, [ambient.isPlaying, ambient.reducedMotion, isImmersive, layers.currKey]);

  if (ambient.dynamicEnabled === false) {
    return (
      <div
        data-testid={testId}
        data-ambient-dynamic="false"
        aria-hidden="true"
        style={{
          ...baseStyle,
          backgroundColor: nodeBg ?? baseStyle.backgroundColor,
          overflow: 'hidden',
        }}
      />
    );
  }

  const ditherTileUrl = getDitherTileDataUrl();

  return (
    <div
      ref={containerRef}
      data-testid={testId}
      data-ambient-dynamic="true"
      data-ambient-accent={ambient.accent}
      data-ambient-playing={ambient.isPlaying ? 'true' : 'false'}
      data-ambient-immersive={isImmersive ? 'true' : 'false'}
      aria-hidden="true"
      style={{
        ...baseStyle,
        backgroundColor: ambient.base,
        overflow: 'hidden',
      }}
    >
      <div
        className="nsh-ambient-stage-intensity"
        style={{
          position: 'absolute',
          inset: 0,
          opacity: isImmersive ? 1 : 0.86,
          pointerEvents: 'none',
        }}
      >
        {layers.prev && (
          <AmbientCanvasLayer
            key={`prev-${ambientPaletteKey(layers.prev)}`}
            palette={layers.prev}
            opacity={layers.prevOpacity}
          />
        )}
        <AmbientCanvasLayer
          key={`curr-${layers.currKey}`}
          layerRef={currLayerRef}
          palette={layers.curr}
          opacity={layers.currVisible ? 1 : 0}
        />
      </div>
      {ditherTileUrl && (
        <div
          aria-hidden="true"
          style={{
            position: 'absolute',
            inset: 0,
            backgroundImage: `url("${ditherTileUrl}")`,
            backgroundRepeat: 'repeat',
            backgroundSize: '96px 96px',
            opacity: 0.026,
            pointerEvents: 'none',
          }}
        />
      )}
    </div>
  );
}

interface PreviewImageProps {
  node: NshNode;
  baseStyle: React.CSSProperties;
  microFeedbackIcon: boolean;
}

/**
 * Thumbnail img hardening: lazy + async decode, 160ms fade-in on load,
 * and self-hide on error so the gradient/monogram underlay painted by
 * sibling nodes shows through instead of a broken-image box. Icons keep
 * their class-driven morph behaviour untouched.
 */
function PreviewImage({ node, baseStyle, microFeedbackIcon }: PreviewImageProps) {
  const [failed, setFailed] = useState(false);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    setFailed(false);
    setLoaded(false);
  }, [node.imageUri]);

  if (failed || !node.imageUri) {
    return null;
  }

  return (
    <img
      key={node.imageUri}
      src={node.imageUri}
      alt={node.a11yLabel ?? ''}
      data-testid={node.testId ?? undefined}
      className={microFeedbackIcon ? 'nsh-icon-morph' : undefined}
      loading="lazy"
      decoding="async"
      onLoad={() => setLoaded(true)}
      onError={() => setFailed(true)}
      style={{
        ...baseStyle,
        objectFit: 'cover',
        display: 'block',
        opacity: microFeedbackIcon || loaded ? 1 : 0,
        transition: microFeedbackIcon
          ? undefined
          : 'opacity 160ms cubic-bezier(0.23, 1, 0.32, 1)',
      }}
    />
  );
}

interface NodeViewProps {
  node: NshNode;
  ambient?: NshAmbientPayload;
  isPhoneViewport?: boolean;
  isRoot?: boolean;
  insideButton?: boolean;
  microFeedbackIcon?: boolean;
  onPress: (id: number, x?: number, y?: number) => void;
  onFocus: (id: number) => void;
  onInput: (id: number, text: string) => void;
  onSubmit: (id: number, text: string) => void;
  onScroll: (id: number, x: number, y: number) => void;
}

function NshNodeView({
  node,
  ambient,
  isPhoneViewport = false,
  isRoot = false,
  insideButton = false,
  microFeedbackIcon = false,
  onPress,
  onFocus,
  onInput,
  onSubmit,
  onScroll,
}: NodeViewProps) {
  const [draft, setDraft] = useState(node.inputValue);
  const scrollRaf = useRef<number | null>(null);
  const dismissTimerRef = useRef<number | null>(null);
  const sheetOverlayRef = useRef<HTMLDivElement | null>(null);
  const dragStateRef = useRef<{
    pointerId: number;
    startY: number;
    panelHeight: number;
    committed: boolean;
    samples: DragSample[];
  } | null>(null);

  useEffect(() => {
    setDraft(node.inputValue);
  }, [node.inputValue]);

  useEffect(() => {
    return () => {
      if (scrollRaf.current !== null) {
        window.cancelAnimationFrame(scrollRaf.current);
      }
      if (dismissTimerRef.current !== null) {
        window.clearTimeout(dismissTimerRef.current);
      }
    };
  }, []);

  const useBackdropBlur = !IS_HEADLESS_BROWSER && node.backdropBlurPx > 0;
  const clampedBlurPx = clampBackdropBlurPx(node.backdropBlurPx);

  const baseStyle: React.CSSProperties = {
    position: isRoot ? 'relative' : 'absolute',
    insetInlineStart: isRoot ? 0 : node.x,
    top: isRoot ? 0 : node.y,
    width: node.w,
    height: node.h,
    boxSizing: 'border-box',
    backgroundColor: node.bg ?? 'transparent',
    borderRadius: radiiCss(node.radii),
    borderTop: borderCss(node.borders[0]),
    borderInlineEnd: borderCss(node.borders[1]),
    borderBottom: borderCss(node.borders[2]),
    borderInlineStart: borderCss(node.borders[3]),
    opacity: node.opacity,
    backdropFilter: useBackdropBlur
      ? `blur(${clampedBlurPx}px) saturate(180%)`
      : undefined,
    WebkitBackdropFilter: useBackdropBlur
      ? `blur(${clampedBlurPx}px) saturate(180%)`
      : undefined,
    boxShadow: useBackdropBlur
      ? 'inset 0 1px 0 rgba(255, 255, 255, 0.11)'
      : undefined,
    overflow: node.scrollable
      ? undefined
      : node.overflowHidden
        ? 'hidden'
        : 'visible',
    pointerEvents: node.pointerNone ? 'none' : undefined,
    fontFamily: 'var(--font-raag-sans)',
  };

  if (
    ambient &&
    (node.testId === 'ambient-shell-backdrop' ||
      node.testId === 'ambient-now-playing-backdrop')
  ) {
    return (
      <AmbientBackdropView
        testId={node.testId}
        baseStyle={baseStyle}
        nodeBg={node.bg}
        ambient={ambient}
      />
    );
  }

  if (node.isInput) {
    const inputFontRem = Math.max(1, (node.inputFontSize || 16) / 16);
    const hints = resolveInputHints(node);
    return (
      <input
        type={hints.type}
        inputMode={hints.inputMode}
        enterKeyHint={hints.enterKeyHint}
        autoCapitalize={hints.autoCapitalize}
        autoCorrect={hints.autoCorrect}
        spellCheck={hints.spellCheck}
        className="nsh-input"
        value={draft}
        placeholder={node.inputPlaceholder}
        aria-label={node.a11yLabel ?? node.inputPlaceholder ?? 'Text input'}
        data-testid={node.testId ?? undefined}
        onFocus={() => onFocus(node.id)}
        onChange={(e) => {
          const val = e.target.value;
          setDraft(val);
          onInput(node.id, val);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            onSubmit(node.id, draft);
          }
        }}
        style={{
          ...baseStyle,
          color: node.inputColor ?? 'var(--host-fg)',
          fontSize: `${inputFontRem}rem`,
          paddingInlineStart: Math.max(10, node.contentX),
          paddingInlineEnd: 10,
        }}
      />
    );
  }

  if (node.kind === 'image' && node.imageUri) {
    return (
      <PreviewImage
        node={node}
        baseStyle={baseStyle}
        microFeedbackIcon={microFeedbackIcon}
      />
    );
  }

  if (node.kind === 'text') {
    const firstSpan = node.spans[0];
    const baseFontPx = firstSpan?.fontSize || 14;
    const optical = opticalTypeMetrics(baseFontPx);
    const computedLineHeight = firstSpan?.lineHeight
      ? Number(
          Math.max(optical.lineHeight, firstSpan.lineHeight / baseFontPx).toFixed(3),
        )
      : optical.lineHeight;
    const rawText = (node.text ?? '').trim();
    const isShortControlLabel =
      node.maxLines === 1 &&
      rawText.length > 0 &&
      rawText.length <= 20 &&
      node.w > 0 &&
      node.w <= 148 &&
      !rawText.includes('•') &&
      (insideButton || !rawText.includes(' '));
    const clampStyle: React.CSSProperties =
      node.maxLines === 1
        ? isShortControlLabel
          ? {
              whiteSpace: 'nowrap',
              overflow: 'visible',
            }
          : {
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }
        : node.maxLines > 1
          ? {
              height: 'auto',
              minHeight: node.h,
              maxHeight: Math.ceil(node.h + 4),
              display: '-webkit-box',
              WebkitLineClamp: node.maxLines,
              WebkitBoxOrient: 'vertical',
              overflow: 'hidden',
            }
          : {
              whiteSpace: 'pre-wrap',
              wordBreak: 'break-word',
            };

    const lyricBlurClass = node.testId?.startsWith('np-lyric-inactive-')
      ? 'nsh-lyric-inactive'
      : undefined;

    return (
      <div
        data-testid={node.testId ?? undefined}
        className={lyricBlurClass}
        style={{
          ...baseStyle,
          display: node.maxLines > 1 ? '-webkit-box' : 'flex',
          alignItems: node.maxLines > 1 ? undefined : 'center',
          justifyContent:
            node.textAlign === 'center'
              ? 'center'
              : node.textAlign === 'right'
                ? 'flex-end'
                : 'flex-start',
          textAlign: logicalTextAlign(node.textAlign),
          lineHeight:
            node.maxLines > 1
              ? Math.min(computedLineHeight, Math.max(optical.lineHeight, 1.28))
              : computedLineHeight,
          letterSpacing: optical.letterSpacing,
          fontOpticalSizing: 'auto',
          textWrap: baseFontPx >= 20 ? 'balance' : undefined,
          ...clampStyle,
        }}
      >
        {node.spans.length > 0 ? (
          <span
            style={{
              width: isShortControlLabel ? 'auto' : '100%',
              overflow:
                node.maxLines >= 1 && !isShortControlLabel ? 'hidden' : 'visible',
              textOverflow:
                node.maxLines === 1 && !isShortControlLabel ? 'ellipsis' : undefined,
              whiteSpace: node.maxLines === 1 ? 'nowrap' : undefined,
            }}
          >
            {node.spans.map((s, i) => (
              <span
                key={i}
                style={{
                  color: s.color ?? 'inherit',
                  fontSize: `${(s.fontSize || 14) / 16}rem`,
                  fontWeight: s.fontWeight || 400,
                  fontStyle: s.italic ? 'italic' : 'normal',
                  fontVariantNumeric: s.tabularNums ? 'tabular-nums' : undefined,
                }}
              >
                {s.text}
              </span>
            ))}
          </span>
        ) : (
          <span>{node.text}</span>
        )}
      </div>
    );
  }

  const isMicroFeedbackBranch =
    microFeedbackIcon ||
    Boolean(node.testId && MICRO_FEEDBACK_BUTTON_IDS.has(node.testId));

  const renderChildren = () =>
    node.children.map((child) => (
      <NshNodeView
        key={child.id}
        node={child}
        ambient={ambient}
        isPhoneViewport={isPhoneViewport}
        insideButton={insideButton || node.pressable}
        microFeedbackIcon={isMicroFeedbackBranch}
        onPress={onPress}
        onFocus={onFocus}
        onInput={onInput}
        onSubmit={onSubmit}
        onScroll={onScroll}
      />
    ));

  if (node.scrollable) {
    const scrollPolicy = resolveScrollPolicy(node.scrollHorizontal);
    return (
      <div
        data-testid={node.testId ?? undefined}
        data-frosted-glass={useBackdropBlur ? 'true' : undefined}
        className={scrollPolicy.className}
        onScroll={(e) => {
          const el = e.currentTarget;
          const sx = el.scrollLeft;
          const sy = el.scrollTop;
          if (scrollRaf.current !== null) {
            window.cancelAnimationFrame(scrollRaf.current);
          }
          scrollRaf.current = window.requestAnimationFrame(() => {
            scrollRaf.current = null;
            onScroll(node.id, sx, sy);
          });
        }}
        style={{
          ...baseStyle,
          overflowX: node.scrollHorizontal ? 'auto' : 'hidden',
          overflowY: node.scrollHorizontal ? 'hidden' : 'auto',
          touchAction: scrollPolicy.touchAction,
          overscrollBehavior: 'contain',
          overscrollBehaviorX: scrollPolicy.overscrollBehaviorX,
          overscrollBehaviorY: scrollPolicy.overscrollBehaviorY,
          WebkitOverflowScrolling: 'touch',
        }}
      >
        <div
          style={{
            position: 'relative',
            width: Math.max(node.w, node.scrollContentW),
            height: Math.max(node.h, node.scrollContentH),
          }}
        >
          {renderChildren()}
        </div>
      </div>
    );
  }

  if (node.pressable && !insideButton) {
    const label = node.a11yLabel || collectText(node) || `Action ${node.id}`;
    return (
      <button
        type="button"
        disabled={node.disabled ?? false}
        aria-label={label}
        data-testid={node.testId ?? undefined}
        onClick={(e) => {
          e.stopPropagation();
          if (node.testId === 'video-surface-tap-target' && e.detail !== 0) {
            return;
          }
          const rect = e.currentTarget.getBoundingClientRect();
          const x = Math.max(0, Math.min(rect.width, e.clientX - rect.left));
          const y = Math.max(0, Math.min(rect.height, e.clientY - rect.top));
          onPress(node.id, x, y);
        }}
        style={{
          ...baseStyle,
          padding: 0,
          margin: 0,
          cursor: node.disabled ? 'not-allowed' : 'pointer',
          textAlign: 'start',
          appearance: 'none',
        }}
        className={`nsh-pressable host-transition${
          node.testId?.startsWith('np-lyric-inactive-') ? ' nsh-lyric-inactive' : ''
        }`}
      >
        {renderChildren()}
      </button>
    );
  }

  const isStatusRegion = node.testId === 'global-status-region';
  const livePoliteness =
    isStatusRegion
      ? 'polite'
      : node.a11yLive === 'polite' || node.a11yLive === 'assertive'
        ? node.a11yLive
        : undefined;
  const animClass = overlayAnimationClass(
    node.testId,
    isPhoneViewport,
    Boolean(ambient?.reducedMotion),
  );
  const isSwipeableSheet =
    isPhoneViewport && Boolean(node.testId && SHEET_OVERLAY_IDS.has(node.testId));

  const classNames = [
    node.pressable ? 'nsh-pressable' : null,
    animClass ?? null,
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <div
      ref={isSwipeableSheet ? sheetOverlayRef : undefined}
      data-testid={node.testId ?? undefined}
      data-frosted-glass={useBackdropBlur ? 'true' : undefined}
      role={
        node.pressable
          ? 'button'
          : isStatusRegion
            ? 'status'
            : (node.a11yRole ?? undefined)
      }
      tabIndex={node.pressable ? 0 : undefined}
      aria-label={
        node.pressable
          ? (node.a11yLabel || collectText(node) || `Action ${node.id}`)
          : (node.a11yLabel ?? undefined)
      }
      aria-live={livePoliteness}
      aria-atomic={isStatusRegion ? true : undefined}
      className={classNames || undefined}
      onPointerDown={
        isSwipeableSheet
          ? (e) => {
              if (dragStateRef.current) return;
              if (e.button !== 0 && e.pointerType === 'mouse') return;
              const target = e.target as HTMLElement | null;
              if (target?.closest('button, input, textarea, select, a, [role="button"]')) {
                return;
              }
              const overlayEl = sheetOverlayRef.current;
              const panelEl = overlayEl?.querySelector<HTMLElement>(
                '[data-testid="modal-sheet-panel"]',
              );
              try {
                e.currentTarget.setPointerCapture(e.pointerId);
              } catch {
                // Synthetic pointer events may not support capture
              }
              if (panelEl) {
                panelEl.style.transition = 'none';
              }
              if (overlayEl) {
                overlayEl.style.transition = 'none';
              }
              const now = performance.now();
              const panelHeight = Math.max(
                240,
                panelEl?.getBoundingClientRect().height || node.h * 0.55,
              );
              dragStateRef.current = {
                pointerId: e.pointerId,
                startY: e.clientY,
                panelHeight,
                committed: false,
                samples: [{ y: e.clientY, t: now }],
              };
            }
          : undefined
      }
      onPointerMove={
        isSwipeableSheet
          ? (e) => {
              const st = dragStateRef.current;
              if (!st || st.pointerId !== e.pointerId) return;
              const rawDelta = e.clientY - st.startY;
              if (!st.committed && Math.abs(rawDelta) < 8) return;
              st.committed = true;

              const now = performance.now();
              st.samples.push({ y: e.clientY, t: now });
              if (st.samples.length > 6) {
                st.samples.shift();
              }
              const offsetY = rubberBandOffset(rawDelta, st.panelHeight);
              const overlayEl = sheetOverlayRef.current;
              const panelEl = overlayEl?.querySelector<HTMLElement>(
                '[data-testid="modal-sheet-panel"]',
              );
              if (panelEl) {
                panelEl.style.transform = `translate3d(0, ${offsetY.toFixed(1)}px, 0)`;
              } else if (overlayEl) {
                overlayEl.style.transform = `translate3d(0, ${offsetY.toFixed(1)}px, 0)`;
              }
              if (overlayEl && offsetY > 0) {
                const scrimAlpha = Math.max(
                  0.35,
                  1 - offsetY / (st.panelHeight * 1.15),
                );
                overlayEl.style.opacity = scrimAlpha.toFixed(3);
              }
            }
          : undefined
      }
      onPointerUp={
        isSwipeableSheet
          ? (e) => {
              const st = dragStateRef.current;
              if (!st || st.pointerId !== e.pointerId) return;
              dragStateRef.current = null;
              try {
                if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                  e.currentTarget.releasePointerCapture(e.pointerId);
                }
              } catch {
                // Ignore if capture was already released
              }
              const rawDelta = e.clientY - st.startY;
              const velocity = computeDragVelocityPxMs([
                ...st.samples,
                { y: e.clientY, t: performance.now() },
              ]);
              const projectedY =
                Math.max(0, rawDelta) + projectMomentumPx(Math.max(0, velocity), 0.998);
              const shouldDismiss =
                st.committed &&
                (shouldDismissSheetWithVelocity(rawDelta, velocity) ||
                  projectedY > st.panelHeight * 0.42);

              const overlayEl = sheetOverlayRef.current;
              const panelEl = overlayEl?.querySelector<HTMLElement>(
                '[data-testid="modal-sheet-panel"]',
              );
              if (shouldDismiss) {
                const closeId = findCloseButtonId(node);
                const dismissOffset = computeSheetDismissOffsetPx(st.panelHeight);
                const reduced = Boolean(ambient?.reducedMotion);
                if (panelEl) {
                  panelEl.style.transition = reduced
                    ? 'none'
                    : 'transform 220ms var(--ease-drawer)';
                  panelEl.style.transform = `translate3d(0, ${dismissOffset}px, 0)`;
                } else if (overlayEl) {
                  overlayEl.style.transition = reduced
                    ? 'opacity 140ms ease'
                    : 'transform 220ms var(--ease-drawer), opacity 200ms var(--ease-out)';
                  overlayEl.style.transform = `translate3d(0, ${dismissOffset}px, 0)`;
                }
                if (overlayEl) {
                  overlayEl.style.pointerEvents = 'none';
                  overlayEl.style.transition = panelEl
                    ? reduced
                      ? 'opacity 140ms ease'
                      : 'opacity 200ms var(--ease-out)'
                    : reduced
                      ? 'opacity 140ms ease'
                      : 'transform 220ms var(--ease-drawer), opacity 200ms var(--ease-out)';
                  overlayEl.style.opacity = '0';
                }
                if (closeId !== null) {
                  if (reduced || IS_HEADLESS_BROWSER) {
                    onPress(closeId);
                  } else {
                    if (dismissTimerRef.current !== null) {
                      window.clearTimeout(dismissTimerRef.current);
                    }
                    dismissTimerRef.current = window.setTimeout(() => {
                      dismissTimerRef.current = null;
                      onPress(closeId);
                    }, 170);
                  }
                }
                return;
              }
              if (panelEl) {
                panelEl.style.transition = 'transform 260ms var(--ease-drawer)';
                panelEl.style.transform = '';
              }
              if (overlayEl) {
                overlayEl.style.transition =
                  'transform 260ms var(--ease-drawer), opacity 220ms var(--ease-out)';
                overlayEl.style.opacity = String(node.opacity);
                overlayEl.style.transform = '';
              }
            }
          : undefined
      }
      onPointerCancel={
        isSwipeableSheet
          ? (e) => {
              const st = dragStateRef.current;
              if (!st || st.pointerId !== e.pointerId) return;
              dragStateRef.current = null;
              const overlayEl = sheetOverlayRef.current;
              const panelEl = overlayEl?.querySelector<HTMLElement>(
                '[data-testid="modal-sheet-panel"]',
              );
              if (panelEl) {
                panelEl.style.transition = 'transform 260ms var(--ease-drawer)';
                panelEl.style.transform = '';
              }
              if (overlayEl) {
                overlayEl.style.transition =
                  'transform 260ms var(--ease-drawer), opacity 220ms var(--ease-out)';
                overlayEl.style.opacity = String(node.opacity);
                overlayEl.style.transform = '';
              }
            }
          : undefined
      }
      onClick={
        node.pressable
          ? (e) => {
              e.stopPropagation();
              const rect = e.currentTarget.getBoundingClientRect();
              const x = Math.max(0, Math.min(rect.width, e.clientX - rect.left));
              const y = Math.max(0, Math.min(rect.height, e.clientY - rect.top));
              onPress(node.id, x, y);
            }
          : undefined
      }
      onKeyDown={
        node.pressable
          ? (e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                e.stopPropagation();
                onPress(node.id);
              }
            }
          : undefined
      }
      style={{
        ...baseStyle,
        cursor: node.pressable ? 'pointer' : undefined,
        touchAction: isSwipeableSheet ? 'none' : undefined,
      }}
    >
      {renderChildren()}
    </div>
  );
}

const DEVICE_PRESETS: Array<{
  id: PreviewDevice;
  label: string;
  isDesktop: boolean;
}> = [
  { id: 'compact', label: 'Compact 320×640', isDesktop: false },
  { id: 'android', label: 'Android 390×844', isDesktop: false },
  { id: 'desktop', label: 'Desktop', isDesktop: true },
];

export default function App() {
  const [preview, dispatch] = useReducer(previewReducer, INITIAL_PREVIEW_STATE);
  const reqSeqRef = useRef(0);

  const fetchTree = useCallback(async () => {
    const seq = ++reqSeqRef.current;
    dispatch({ type: 'request_started' });
    try {
      const res = await fetch('/api/nsh/tree');
      if (!res.ok) {
        const msg = await res.text();
        dispatch({
          type: 'request_failed',
          seq,
          message: formatHostError(res.status, msg),
        });
        return;
      }
      const data: NshTreeResponse = await res.json();
      dispatch({ type: 'tree_received', seq, tree: data });
    } catch (e) {
      dispatch({
        type: 'request_failed',
        seq,
        message: formatHostError(0, e instanceof Error ? e.message : String(e)),
      });
    }
  }, []);

  useEffect(() => {
    void fetchTree();
  }, [fetchTree]);

  useEffect(() => {
    if (preview.status !== 'error') return;
    const timer = window.setTimeout(() => {
      void fetchTree();
    }, 2000);
    return () => window.clearTimeout(timer);
  }, [preview.status, preview.error, fetchTree]);

  const sendAction = useCallback(
    async (endpoint: string, payload: Record<string, unknown>) => {
      const seq = ++reqSeqRef.current;
      dispatch({ type: 'request_started' });
      try {
        const res = await fetch(endpoint, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(payload),
        });
        if (res.ok) {
          const data: NshTreeResponse = await res.json();
          dispatch({ type: 'tree_received', seq, tree: data });
        } else {
          dispatch({ type: 'request_settled' });
        }
      } catch {
        dispatch({ type: 'request_settled' });
      }
    },
    [],
  );

  const tree = preview.tree;
  const error = preview.error;
  const inFlightRef = useRef(preview.inFlightCount);
  const treeVersionRef = useRef<number>(tree?.version ?? -1);
  const stageRootRef = useRef<HTMLDivElement | null>(null);
  const scrubTooltipRef = useRef<HTMLDivElement | null>(null);
  const treeReceivedAtRef = useRef<number>(
    typeof performance !== 'undefined' ? performance.now() : 0,
  );
  inFlightRef.current = preview.inFlightCount;
  if (tree && tree.version !== treeVersionRef.current) {
    treeReceivedAtRef.current =
      typeof performance !== 'undefined' ? performance.now() : 0;
  }
  treeVersionRef.current = tree?.version ?? -1;

  // Replace blind 300ms HTTP polling with live Server-Sent Events push from nsh_preview.
  useEffect(() => {
    if (typeof EventSource === 'undefined') return;
    let cancelled = false;
    let es: EventSource | null = null;
    let reconnectTimer: number | null = null;

    const pullLatest = async () => {
      if (cancelled || inFlightRef.current > 0) return;
      const seq = ++reqSeqRef.current;
      try {
        const res = await fetch('/api/nsh/tree');
        if (!res.ok || cancelled) return;
        const data: NshTreeResponse = await res.json();
        if (cancelled) return;
        if (data.version !== treeVersionRef.current) {
          treeReceivedAtRef.current = performance.now();
          dispatch({ type: 'tree_received', seq, tree: data });
        }
      } catch {
        // Ignore transient reconnect fetch failures
      }
    };

    const connect = () => {
      if (cancelled) return;
      es = new EventSource('/api/nsh/events');
      es.onmessage = (event) => {
        if (cancelled) return;
        try {
          const msg = JSON.parse(event.data) as {
            version?: number;
            refresh?: boolean;
          };
          if (
            msg.refresh ||
            (typeof msg.version === 'number' && msg.version !== treeVersionRef.current)
          ) {
            void pullLatest();
          }
        } catch {
          void pullLatest();
        }
      };
      es.onerror = () => {
        es?.close();
        es = null;
        if (!cancelled && reconnectTimer === null) {
          reconnectTimer = window.setTimeout(() => {
            reconnectTimer = null;
            connect();
          }, 2500);
        }
      };
    };

    connect();
    return () => {
      cancelled = true;
      es?.close();
      if (reconnectTimer !== null) {
        window.clearTimeout(reconnectTimer);
      }
    };
  }, []);

  // Sync browser prefers-reduced-motion automatically with the Pure Rust NSH store (#19).
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return;
    }
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const syncReduced = (matches: boolean) => {
      void sendAction('/api/nsh/config', { reducedMotion: matches });
    };
    if (mq.matches) {
      syncReduced(true);
    }
    const onChange = (e: MediaQueryListEvent) => syncReduced(e.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, [sendAction]);

  // 4000ms auto-dismiss timer for global status toasts, paused while hovered (#18).
  const toastKey = tree?.playback?.toastKey ?? null;
  useEffect(() => {
    if (!toastKey) return;
    let remainingMs = 4000;
    let startedAt = performance.now();
    let timerId: number | null = null;
    let hovered = false;

    const schedule = () => {
      startedAt = performance.now();
      timerId = window.setTimeout(() => {
        timerId = null;
        void sendAction('/api/nsh/dismiss-toast', {});
      }, remainingMs);
    };

    const onPointerOver = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      if (!hovered && target?.closest('[data-testid="global-status-toast"]')) {
        hovered = true;
        if (timerId !== null) {
          window.clearTimeout(timerId);
          timerId = null;
          remainingMs = Math.max(400, remainingMs - (performance.now() - startedAt));
        }
      }
    };
    const onPointerOut = (e: PointerEvent) => {
      const related = e.relatedTarget as HTMLElement | null;
      if (hovered && !related?.closest('[data-testid="global-status-toast"]')) {
        hovered = false;
        schedule();
      }
    };

    schedule();
    document.addEventListener('pointerover', onPointerOver);
    document.addEventListener('pointerout', onPointerOut);
    return () => {
      if (timerId !== null) window.clearTimeout(timerId);
      document.removeEventListener('pointerover', onPointerOver);
      document.removeEventListener('pointerout', onPointerOut);
    };
  }, [toastKey, sendAction]);

  const device: PreviewDevice = tree?.device ?? 'android';
  const isPhone = device === 'android' || device === 'compact';
  const scheme = tree?.scheme ?? 'dark';
  const apkMb = tree?.apkSizeBytes
    ? (tree.apkSizeBytes / (1024 * 1024)).toFixed(2)
    : null;
  const nextThemeLabel = scheme === 'dark' ? 'Light theme' : 'Dark theme';
  const stageGlow = resolveStageGlow(scheme, tree?.ambient);

  // Compositor-only WAAPI linear scaleX progress extrapolation (zero per-frame JS rAF loop).
  const playback = tree?.playback;
  const reducedMotionActive = Boolean(tree?.ambient?.reducedMotion);
  useEffect(() => {
    const rootEl = stageRootRef.current;
    if (!rootEl || reducedMotionActive || IS_HEADLESS_BROWSER) {
      return;
    }
    const spec = computeWaapiProgressSpec(playback);
    if (!spec) {
      return;
    }
    const fills = rootEl.querySelectorAll<HTMLElement>(
      isPhone
        ? '[data-testid="floating-miniplayer-progress-fill"], [data-testid="mini-player-progress"]'
        : '[data-testid="floating-miniplayer-progress-fill"]',
    );
    const activeAnims: Animation[] = [];
    for (const el of fills) {
      if (typeof el.animate !== 'function') continue;
      el.style.transformOrigin = 'left center';
      const anim = el.animate(
        [
          { transform: 'scaleX(1)' },
          { transform: `scaleX(${spec.endScale.toFixed(4)})` },
        ],
        {
          duration: spec.durationMs,
          easing: 'linear',
          fill: 'forwards',
        },
      );
      activeAnims.push(anim);
    }
    return () => {
      for (const anim of activeAnims) {
        anim.cancel();
      }
    };
  }, [playback, isPhone, reducedMotionActive]);

  // 1:1 floating hover/scrub timestamp tooltip on desktop seek bar — zero React re-renders (#8).
  useEffect(() => {
    const rootEl = stageRootRef.current;
    const tipEl = scrubTooltipRef.current;
    if (!rootEl || !tipEl) return;

    const durationMs = playback?.durationMs ?? 0;
    const hide = () => {
      tipEl.style.opacity = '0';
    };

    const onMove = (e: PointerEvent) => {
      if (isPhone || durationMs <= 0) {
        hide();
        return;
      }
      const target = e.target as HTMLElement | null;
      const bar = target?.closest<HTMLElement>('[data-testid="mini-player-progress"]');
      if (!bar) {
        hide();
        return;
      }
      const rect = bar.getBoundingClientRect();
      if (rect.width <= 0) {
        hide();
        return;
      }
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      const hoverMs = ratio * durationMs;
      tipEl.textContent = formatScrubTimestamp(hoverMs);
      const clampedX = Math.max(rect.left + 26, Math.min(rect.right - 26, e.clientX));
      tipEl.style.transform = `translate3d(${clampedX.toFixed(1)}px, ${(rect.top - 30).toFixed(1)}px, 0) translateX(-50%)`;
      tipEl.style.opacity = '1';
    };

    rootEl.addEventListener('pointermove', onMove);
    rootEl.addEventListener('pointerleave', hide);
    return () => {
      rootEl.removeEventListener('pointermove', onMove);
      rootEl.removeEventListener('pointerleave', hide);
      hide();
    };
  }, [playback?.durationMs, isPhone]);

  // Thin-bridge YouTube video player keyboard interactions (hold Space for 2x, arrows, f, i, j/k Shorts).
  const videoPlayer = tree?.videoPlayer;
  const isVideoMode = videoPlayer?.appMode === 'video';
  const videoTab = videoPlayer?.videoTab ?? 'home';
  const activeVideoId = videoPlayer?.videoId ?? null;
  const videoDurationMs = videoPlayer?.durationMs ?? 0;
  const videoPositionRef = useRef(0);
  const videoDurationRef = useRef(0);
  videoPositionRef.current = videoPlayer?.positionMs ?? 0;
  videoDurationRef.current = videoDurationMs;

  useEffect(() => {
    if (!isVideoMode) return;
    let spaceHeld = false;
    let hold2xTimer: number | null = null;

    const isEditableTarget = (target: EventTarget | null): boolean => {
      const el = target as HTMLElement | null;
      if (!el) return false;
      const tag = el.tagName;
      return tag === 'INPUT' || tag === 'TEXTAREA' || el.isContentEditable;
    };

    const clearHoldTimer = () => {
      if (hold2xTimer !== null) {
        window.clearTimeout(hold2xTimer);
        hold2xTimer = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (isEditableTarget(e.target) || e.metaKey || e.ctrlKey || e.altKey) return;
      const onWatch = videoTab === 'watch';
      const onShorts = videoTab === 'shorts';
      if (!onWatch && !onShorts) return;

      if (e.code === 'Space' && onWatch) {
        e.preventDefault();
        if (e.repeat || spaceHeld) return;
        spaceHeld = true;
        const startMs = Date.now();
        void sendAction('/api/nsh/video-event', { action: 'hold2xStart', nowMs: startMs });
        clearHoldTimer();
        hold2xTimer = window.setTimeout(() => {
          hold2xTimer = null;
          if (spaceHeld) {
            void sendAction('/api/nsh/video-event', {
              action: 'hold2xCheck',
              nowMs: Date.now(),
            });
          }
        }, 225);
        return;
      }

      if (e.key === 'ArrowUp') {
        e.preventDefault();
        if (onShorts) {
          void sendAction('/api/nsh/video-event', { action: 'stepShort', delta: -1 });
        } else {
          void sendAction('/api/nsh/video-event', {
            action: 'volumeArrow',
            increase: true,
            nowMs: Date.now(),
          });
        }
        return;
      }

      if (e.key === 'ArrowDown') {
        e.preventDefault();
        if (onShorts) {
          void sendAction('/api/nsh/video-event', { action: 'stepShort', delta: 1 });
        } else {
          void sendAction('/api/nsh/video-event', {
            action: 'volumeArrow',
            increase: false,
            nowMs: Date.now(),
          });
        }
        return;
      }

      if (onShorts && (e.key === 'j' || e.key === 'J')) {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', { action: 'stepShort', delta: 1 });
        return;
      }
      if (onShorts && (e.key === 'k' || e.key === 'K')) {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', { action: 'stepShort', delta: -1 });
        return;
      }

      if (!onWatch) return;

      if (e.key === 'ArrowRight') {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', {
          action: 'arrowSkip',
          forward: true,
          nowMs: Date.now(),
        });
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', {
          action: 'arrowSkip',
          forward: false,
          nowMs: Date.now(),
        });
      } else if (e.key === 'f' || e.key === 'F') {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', { action: 'toggleFullscreen' });
        const stageEl = stageRootRef.current?.querySelector<HTMLElement>(
          '[data-testid="video-player-stage"]',
        );
        if (document.fullscreenElement) {
          void document.exitFullscreen?.().catch(() => {});
        } else if (stageEl?.requestFullscreen) {
          void stageEl.requestFullscreen().catch(() => {});
        }
      } else if (e.key === 'i' || e.key === 'I') {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', { action: 'togglePip' });
      } else if (e.key === 'm' || e.key === 'M') {
        e.preventDefault();
        void sendAction('/api/nsh/video-event', { action: 'toggleMute' });
      } else if (e.key === 'Escape') {
        if (document.fullscreenElement) {
          void document.exitFullscreen?.().catch(() => {});
          void sendAction('/api/nsh/video-event', { action: 'toggleFullscreen' });
        } else {
          void sendAction('/api/nsh/video-event', { action: 'closeMenus' });
        }
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code !== 'Space' || !spaceHeld) return;
      e.preventDefault();
      spaceHeld = false;
      clearHoldTimer();
      void sendAction('/api/nsh/video-event', {
        action: 'hold2xEnd',
        nowMs: Date.now(),
        toggleShortTap: true,
      });
    };

    const onBlur = () => {
      if (!spaceHeld) return;
      spaceHeld = false;
      clearHoldTimer();
      void sendAction('/api/nsh/video-event', {
        action: 'hold2xEnd',
        nowMs: Date.now(),
        toggleShortTap: false,
      });
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('blur', onBlur);
    return () => {
      clearHoldTimer();
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('blur', onBlur);
    };
  }, [isVideoMode, videoTab, sendAction]);

  // Video stage pointer hold-2x, desktop double-click fullscreen, mobile left/center/right tap,
  // and storyboard/chapter hover scrub preview on [data-testid="video-seek-bar"].
  const videoChaptersRef = useRef(videoPlayer?.chapters ?? []);
  videoChaptersRef.current = videoPlayer?.chapters ?? [];
  const videoStoryboardRef = useRef(videoPlayer?.storyboard ?? null);
  videoStoryboardRef.current = videoPlayer?.storyboard ?? null;
  const storyboardCardRef = useRef<HTMLDivElement | null>(null);
  const storyboardTileRef = useRef<HTMLDivElement | null>(null);
  const storyboardLabelRef = useRef<HTMLDivElement | null>(null);

  const [delayedSpinnerVisible, setDelayedSpinnerVisible] = useState(false);
  const loadingStartedAtMs = videoPlayer?.loadingStartedAtMs ?? null;
  useEffect(() => {
    if (loadingStartedAtMs === null) {
      setDelayedSpinnerVisible(false);
      return;
    }
    const now = Date.now();
    if (shouldShowDelayedSpinner(loadingStartedAtMs, now, 300)) {
      setDelayedSpinnerVisible(true);
      return;
    }
    setDelayedSpinnerVisible(false);
    const remaining = Math.max(0, 300 - (now - loadingStartedAtMs));
    const timer = window.setTimeout(() => {
      setDelayedSpinnerVisible(true);
    }, remaining);
    return () => window.clearTimeout(timer);
  }, [loadingStartedAtMs]);

  useEffect(() => {
    const rootEl = stageRootRef.current;
    const tipEl = scrubTooltipRef.current;
    const cardEl = storyboardCardRef.current;
    const tileEl = storyboardTileRef.current;
    const labelEl = storyboardLabelRef.current;
    if (!rootEl || !isVideoMode || videoTab !== 'watch') return;

    let pointerHeld = false;
    let holdEngaged = false;
    let holdTimer: number | null = null;
    let lastScrubSentAt = 0;
    let scrubActive = false;

    const clearHold = () => {
      if (holdTimer !== null) {
        window.clearTimeout(holdTimer);
        holdTimer = null;
      }
    };

    const isInteractiveControl = (target: HTMLElement | null): boolean => {
      const interactive = target?.closest<HTMLElement>(
        'button, input, [role="button"], [role="slider"], [data-testid="video-seek-bar"]',
      );
      if (!interactive) return false;
      return interactive.dataset.testid !== 'video-surface-tap-target';
    };

    const onPointerDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const target = e.target as HTMLElement | null;
      const stage = target?.closest<HTMLElement>('[data-testid="video-player-stage"]');
      if (!stage || isInteractiveControl(target)) return;

      pointerHeld = true;
      holdEngaged = false;
      const now = Date.now();
      void sendAction('/api/nsh/video-event', { action: 'hold2xStart', nowMs: now });
      clearHold();
      holdTimer = window.setTimeout(() => {
        holdTimer = null;
        if (pointerHeld) {
          holdEngaged = true;
          void sendAction('/api/nsh/video-event', {
            action: 'hold2xCheck',
            nowMs: Date.now(),
          });
        }
      }, 225);
    };

    const onPointerUp = (e: PointerEvent) => {
      if (!pointerHeld) return;
      const wasEngaged = holdEngaged;
      pointerHeld = false;
      holdEngaged = false;
      clearHold();

      const target = e.target as HTMLElement | null;
      const stage = target?.closest<HTMLElement>('[data-testid="video-player-stage"]');

      if (wasEngaged) {
        void sendAction('/api/nsh/video-event', {
          action: 'hold2xEnd',
          nowMs: Date.now(),
          toggleShortTap: false,
        });
        return;
      }

      if ((isPhone || e.pointerType === 'touch') && stage) {
        const rect = stage.getBoundingClientRect();
        const rel = rect.width > 0 ? (e.clientX - rect.left) / rect.width : 0.5;
        const side = rel < 0.33 ? 'left' : rel > 0.67 ? 'right' : 'center';
        void sendAction('/api/nsh/video-event', {
          action: 'hold2xEnd',
          nowMs: Date.now(),
          toggleShortTap: false,
        });
        void sendAction('/api/nsh/video-event', {
          action: 'mobileTap',
          side,
          nowMs: Date.now(),
        });
      } else {
        void sendAction('/api/nsh/video-event', {
          action: 'hold2xEnd',
          nowMs: Date.now(),
          toggleShortTap: true,
        });
      }
    };

    const onPointerCancel = () => {
      if (!pointerHeld) return;
      pointerHeld = false;
      holdEngaged = false;
      clearHold();
      void sendAction('/api/nsh/video-event', {
        action: 'hold2xEnd',
        nowMs: Date.now(),
        toggleShortTap: false,
      });
    };

    const onDoubleClick = (e: MouseEvent) => {
      if (isPhone) return;
      const target = e.target as HTMLElement | null;
      const stage = target?.closest<HTMLElement>('[data-testid="video-player-stage"]');
      if (!stage || isInteractiveControl(target)) return;
      e.preventDefault();
      void sendAction('/api/nsh/video-event', { action: 'toggleFullscreen' });
    };

    const clearScrub = () => {
      if (tipEl) tipEl.style.opacity = '0';
      if (cardEl) cardEl.style.opacity = '0';
      rootEl.removeAttribute('data-host-storyboard-active');
      if (scrubActive) {
        scrubActive = false;
        void sendAction('/api/nsh/video-event', { action: 'scrubHover', hoverMs: null });
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      const bar = target?.closest<HTMLElement>('[data-testid="video-seek-bar"]');
      const durMs = videoDurationRef.current;
      if (!bar || durMs <= 0) {
        if (scrubActive) clearScrub();
        return;
      }
      const rect = bar.getBoundingClientRect();
      if (rect.width <= 0) return;
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      const hoverMs = Math.round(ratio * durMs);
      scrubActive = true;

      const label = formatChapterHoverLabel(hoverMs, videoChaptersRef.current);
      const crop = computeStoryboardCrop(videoStoryboardRef.current, hoverMs);
      if (crop && cardEl && tileEl && labelEl) {
        const scale = 160 / crop.widthPx;
        const tileH = Math.max(64, Math.round(crop.heightPx * scale));
        tileEl.style.width = '160px';
        tileEl.style.height = `${tileH}px`;
        tileEl.style.backgroundImage = `url("${crop.sheetUrl}")`;
        tileEl.style.backgroundSize = `${Math.round(crop.sheetWidthPx * scale)}px ${Math.round(crop.sheetHeightPx * scale)}px`;
        tileEl.style.backgroundPosition = `-${Math.round(crop.xPx * scale)}px -${Math.round(crop.yPx * scale)}px`;
        labelEl.textContent = label;
        const clampedX = Math.max(rect.left + 90, Math.min(rect.right - 90, e.clientX));
        cardEl.style.transform = `translate3d(${clampedX.toFixed(1)}px, ${(rect.top - tileH - 38).toFixed(1)}px, 0) translateX(-50%)`;
        cardEl.style.opacity = '1';
        rootEl.setAttribute('data-host-storyboard-active', 'true');
        if (tipEl) tipEl.style.opacity = '0';
      } else if (tipEl) {
        if (cardEl) cardEl.style.opacity = '0';
        rootEl.removeAttribute('data-host-storyboard-active');
        tipEl.textContent = label;
        const clampedX = Math.max(rect.left + 44, Math.min(rect.right - 44, e.clientX));
        tipEl.style.transform = `translate3d(${clampedX.toFixed(1)}px, ${(rect.top - 32).toFixed(1)}px, 0) translateX(-50%)`;
        tipEl.style.opacity = '1';
      }

      const now = performance.now();
      if (now - lastScrubSentAt >= 85) {
        lastScrubSentAt = now;
        void sendAction('/api/nsh/video-event', { action: 'scrubHover', hoverMs });
      }
    };

    rootEl.addEventListener('pointerdown', onPointerDown);
    rootEl.addEventListener('pointerup', onPointerUp);
    rootEl.addEventListener('pointercancel', onPointerCancel);
    rootEl.addEventListener('dblclick', onDoubleClick);
    rootEl.addEventListener('pointermove', onPointerMove);
    rootEl.addEventListener('pointerleave', clearScrub);
    return () => {
      clearHold();
      rootEl.removeEventListener('pointerdown', onPointerDown);
      rootEl.removeEventListener('pointerup', onPointerUp);
      rootEl.removeEventListener('pointercancel', onPointerCancel);
      rootEl.removeEventListener('dblclick', onDoubleClick);
      rootEl.removeEventListener('pointermove', onPointerMove);
      rootEl.removeEventListener('pointerleave', clearScrub);
      clearScrub();
    };
  }, [isVideoMode, videoTab, isPhone, sendAction]);

  // Auto-resume saved video progress on open & throttled 2s/unload persistence.
  useEffect(() => {
    if (!isVideoMode || !activeVideoId) return;
    const saved = readVideoResumeSecs(activeVideoId);
    if (saved >= 5) {
      void sendAction('/api/nsh/video-event', {
        action: 'restoreResume',
        videoId: activeVideoId,
        savedSecs: saved,
      });
    }

    const persistNow = (syncServer: boolean) => {
      const posSecs = Math.floor(videoPositionRef.current / 1000);
      const durSecs = Math.floor(videoDurationRef.current / 1000);
      writeVideoResumeSecs(activeVideoId, posSecs, durSecs);
      if (syncServer && posSecs >= 5) {
        void sendAction('/api/nsh/video-event', {
          action: 'saveProgress',
          videoId: activeVideoId,
          savedSecs: posSecs,
        });
      }
    };

    const intervalId = window.setInterval(() => persistNow(true), 2000);
    const onHide = () => persistNow(false);
    const onVisibility = () => {
      if (document.visibilityState === 'hidden') {
        persistNow(false);
      }
    };
    window.addEventListener('pagehide', onHide);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.clearInterval(intervalId);
      window.removeEventListener('pagehide', onHide);
      document.removeEventListener('visibilitychange', onVisibility);
      persistNow(false);
    };
  }, [isVideoMode, activeVideoId, sendAction]);

  // Keep mobile browser status bar & color-scheme synced with live theme and cover-art ambient base
  useEffect(() => {
    const isMaterialBlack =
      scheme === 'dark' && videoPlayer?.videoThemePreset === 'material-black';
    const targetColor = isMaterialBlack ? '#000000' : resolveThemeColor(scheme, tree?.ambient);
    document.documentElement.style.colorScheme = scheme;
    let liveMeta = document.querySelector<HTMLMetaElement>(
      'meta[name="theme-color"][data-raag-live="true"]',
    );
    if (!liveMeta) {
      liveMeta = document.createElement('meta');
      liveMeta.name = 'theme-color';
      liveMeta.dataset.raagLive = 'true';
      document.head.appendChild(liveMeta);
    }
    liveMeta.content = targetColor;
  }, [
    scheme,
    tree?.ambient?.base,
    tree?.ambient?.dynamicEnabled,
    videoPlayer?.videoThemePreset,
  ]);

  return (
    <div className="host-shell min-h-screen w-full bg-[var(--host-bg)] text-[var(--host-fg)] flex flex-col">
      {/* Slim Pure-Rust NSH Host Control Bar */}
      <header className="host-header w-full border-b border-[var(--host-border)] bg-[var(--host-surface)] px-4 py-2.5 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <svg
            viewBox="0 0 48 48"
            className="w-7 h-7 shrink-0"
            aria-hidden="true"
            focusable="false"
          >
            <defs>
              <linearGradient id="raag-grad" x1="0%" y1="0%" x2="100%" y2="100%">
                <stop offset="0%" stopColor="#a8490b" />
                <stop offset="100%" stopColor="#eb7a3c" />
              </linearGradient>
            </defs>
            <rect x="2" y="2" width="44" height="44" rx="13" fill="url(#raag-grad)" />
            <path
              d="M13 30c0-6.1 4.9-11 11-11s11 4.9 11 11"
              fill="none"
              stroke="#FFFFFF"
              strokeWidth="2.6"
              strokeLinecap="round"
              opacity="0.45"
            />
            <path
              d="M18 30c0-3.3 2.7-6 6-6s6 2.7 6 6"
              fill="none"
              stroke="#FFFFFF"
              strokeWidth="2.8"
              strokeLinecap="round"
              opacity="0.8"
            />
            <rect x="22" y="13" width="4" height="19" rx="2" fill="#FFFFFF" />
            <rect x="15" y="19" width="3.5" height="13" rx="1.75" fill="#FFFFFF" opacity="0.9" />
            <rect x="29.5" y="17" width="3.5" height="15" rx="1.75" fill="#FFFFFF" opacity="0.9" />
          </svg>
          <div className="min-w-0">
            <h1 className="text-sm font-semibold leading-snug tracking-tight text-[var(--host-fg)]">
              Raag
            </h1>
            <div className="text-xs text-[var(--host-muted-fg)]">
              {tree ? 'Live Preview' : 'Starting playback engine…'}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          <div
            role="group"
            aria-label="Viewport preset"
            className="flex items-center flex-wrap rounded-lg border border-[var(--host-border)] bg-[var(--host-elevated)] p-0.5"
          >
            {DEVICE_PRESETS.map((preset) => {
              const active = device === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => sendAction('/api/nsh/config', { device: preset.id })}
                  className={`flex items-center gap-1.5 px-2.5 py-2 rounded-md text-xs font-medium tabular-nums host-focus host-transition host-btn cursor-pointer ${
                    active
                      ? 'bg-[var(--host-primary)] text-[var(--host-primary-fg)] font-semibold'
                      : 'text-[var(--host-muted-fg)] host-btn-ghost'
                  }`}
                >
                  {preset.isDesktop ? (
                    <Monitor className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                  ) : (
                    <Smartphone className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                  )}
                  {preset.label}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            aria-label={`Switch to ${nextThemeLabel}`}
            onClick={() =>
              sendAction('/api/nsh/config', {
                scheme: scheme === 'dark' ? 'light' : 'dark',
              })
            }
            className="flex items-center gap-1.5 px-3 py-2 rounded-lg border border-[var(--host-border)] bg-[var(--host-elevated)] text-xs font-medium text-[var(--host-fg)] host-btn host-btn-elevated host-focus host-transition cursor-pointer"
          >
            {scheme === 'dark' ? (
              <Sun className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            ) : (
              <Moon className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            )}
            {nextThemeLabel}
          </button>

          <button
            type="button"
            aria-label="Refresh preview frame"
            onClick={() => void fetchTree()}
            className="flex items-center justify-center p-2 rounded-lg border border-[var(--host-border)] bg-[var(--host-elevated)] text-xs text-[var(--host-muted-fg)] host-btn host-btn-ghost host-focus host-transition cursor-pointer"
          >
            <RefreshCw
              className="w-3.5 h-3.5"
              aria-hidden="true"
            />
          </button>

          {tree?.apkAvailable && (
            <a
              href="/raag-arm64-debug.apk"
              download="raag-arm64-debug.apk"
              className="flex items-center gap-1.5 px-3 py-2 rounded-lg bg-[var(--host-primary)] host-btn host-btn-primary text-[var(--host-primary-fg)] text-xs font-semibold tabular-nums host-focus host-transition"
            >
              <Download className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              Download APK {apkMb ? `(${apkMb} MB)` : '(arm64-v8a)'}
            </a>
          )}
        </div>
      </header>

      {/* Live NSH Native View Surface */}
      <main
        className="host-main flex-1 flex items-center justify-center p-2 md:p-3 overflow-auto"
        style={stageGlow ? { backgroundImage: stageGlow } : undefined}
      >
        {error ? (
          <div
            role="status"
            aria-live="polite"
            className="max-w-md w-full rounded-xl border border-[var(--host-border-strong)] bg-[var(--host-elevated)] p-5 text-center space-y-3"
          >
            <h2 className="text-sm font-semibold text-[var(--host-fg)]">
              Connecting to Raag…
            </h2>
            <p className="text-xs leading-relaxed text-[var(--host-muted-fg)] break-words">
              {error}
            </p>
            <button
              type="button"
              onClick={() => void fetchTree()}
              className="px-4 py-2 rounded-lg bg-[var(--host-primary)] host-btn host-btn-primary text-[var(--host-primary-fg)] text-xs font-semibold host-focus host-transition cursor-pointer"
            >
              Retry Connection
            </button>
          </div>
        ) : tree?.root ? (
          <div
            data-testid="nsh-viewport-frame"
            className={
              isPhone
                ? 'rounded-[38px] p-2.5 bg-[var(--host-elevated)] border border-[var(--host-border-strong)] shadow-[0_24px_80px_rgba(0,0,0,0.65)]'
                : 'rounded-2xl p-1.5 bg-[var(--host-elevated)] border border-[var(--host-border-strong)] shadow-[0_24px_80px_rgba(0,0,0,0.65)]'
            }
          >
            <div
              ref={stageRootRef}
              style={{
                width: tree.width,
                height: tree.height,
                position: 'relative',
                overflow: 'hidden',
                borderRadius: isPhone ? '27px' : '9px',
                backgroundColor:
                  scheme === 'dark'
                    ? videoPlayer?.videoThemePreset === 'material-black'
                      ? '#000000'
                      : 'var(--host-viewport-dark)'
                    : 'var(--host-viewport-light)',
              }}
            >
              {/* Decorative Android status bar safe-area indicator */}
              {isPhone && (
                <div
                  aria-hidden="true"
                  className="pointer-events-none absolute top-0 left-0 right-0 h-6 z-20 flex items-center justify-between px-5 text-xs font-semibold tabular-nums"
                  style={{
                    color:
                      scheme === 'dark'
                        ? 'var(--host-status-dark)'
                        : 'var(--host-status-light)',
                  }}
                >
                  <span>9:41</span>
                  <div className="w-16 h-3.5 rounded-full bg-black/50" />
                  <span>5G 100%</span>
                </div>
              )}

              <NshNodeView
                node={tree.root}
                ambient={tree.ambient}
                isPhoneViewport={isPhone}
                isRoot
                onPress={(id, x, y) =>
                  void sendAction(
                    '/api/nsh/press',
                    x !== undefined && y !== undefined ? { id, x, y } : { id },
                  )
                }
                onFocus={(id) => void sendAction('/api/nsh/focus', { id })}
                onInput={(id, text) =>
                  void sendAction('/api/nsh/input', { id, text })
                }
                onSubmit={(id, text) =>
                  void sendAction('/api/nsh/submit', { id, text })
                }
                onScroll={(id, x, y) =>
                  void sendAction('/api/nsh/scroll', { id, x, y })
                }
              />

              {/* Delayed 300ms buffering spinner indicator (fallback only if NSH spinner not mounted) */}
              {delayedSpinnerVisible &&
                isVideoMode &&
                videoTab === 'watch' &&
                !stageRootRef.current?.querySelector('[data-testid="video-loading-spinner"]') && (
                  <div
                    aria-hidden="true"
                    data-testid="preview-delayed-spinner"
                    className="pointer-events-none absolute inset-x-0 top-24 z-30 flex justify-center"
                  >
                    <div className="nsh-buffering-ring" />
                  </div>
                )}

              {/* Floating Picture-in-Picture (i) mini-video overlay */}
              {videoPlayer?.isPip && videoPlayer?.videoId && (
                <aside
                  aria-label="Picture-in-Picture player"
                  data-testid="video-pip-overlay"
                  className="nsh-pip-overlay"
                >
                  <div
                    className="relative w-full h-32 bg-black flex items-end overflow-hidden"
                    style={
                      videoPlayer.thumbnailUrl
                        ? {
                            backgroundImage: `url("${videoPlayer.thumbnailUrl}")`,
                            backgroundSize: 'cover',
                            backgroundPosition: 'center',
                          }
                        : undefined
                    }
                  >
                    <div className="absolute inset-0 bg-gradient-to-t from-black/85 via-black/25 to-black/35" />
                    <div className="relative z-10 w-full px-3 pb-2.5 flex items-end justify-between gap-2">
                      <div className="min-w-0 flex-1">
                        <div className="text-xs font-semibold truncate text-white">
                          {videoPlayer.title || 'Now Watching'}
                        </div>
                        <div className="text-xs truncate text-white/75 tabular-nums">
                          {videoPlayer.channelName ? `${videoPlayer.channelName} · ` : ''}
                          {formatScrubTimestamp(videoPlayer.positionMs)} /{' '}
                          {formatScrubTimestamp(videoPlayer.durationMs)}
                        </div>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        <button
                          type="button"
                          aria-label={videoPlayer.isPlaying ? 'Pause PiP video' : 'Play PiP video'}
                          onClick={() =>
                            void sendAction('/api/nsh/video-event', {
                              action: 'togglePlayPause',
                            })
                          }
                          className="w-7 h-7 rounded-full bg-white/15 hover:bg-white/25 text-white flex items-center justify-center cursor-pointer"
                        >
                          {videoPlayer.isPlaying ? (
                            <Pause className="w-3.5 h-3.5" aria-hidden="true" />
                          ) : (
                            <Play className="w-3.5 h-3.5" aria-hidden="true" />
                          )}
                        </button>
                        <button
                          type="button"
                          aria-label="Return to Watch screen"
                          onClick={() => {
                            void sendAction('/api/nsh/video-event', { action: 'togglePip' });
                            void sendAction('/api/nsh/video-event', { action: 'openWatch' });
                          }}
                          className="w-7 h-7 rounded-full bg-white/15 hover:bg-white/25 text-white flex items-center justify-center cursor-pointer"
                        >
                          <Maximize2 className="w-3.5 h-3.5" aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          aria-label="Close Picture-in-Picture"
                          onClick={() =>
                            void sendAction('/api/nsh/video-event', { action: 'togglePip' })
                          }
                          className="w-7 h-7 rounded-full bg-white/15 hover:bg-white/25 text-white flex items-center justify-center cursor-pointer"
                        >
                          <X className="w-3.5 h-3.5" aria-hidden="true" />
                        </button>
                      </div>
                    </div>
                  </div>
                  <div className="w-full h-1 bg-white/15">
                    <div
                      className="h-full bg-[#eb7a3c]"
                      style={{
                        width: `${
                          videoPlayer.durationMs > 0
                            ? Math.min(
                                100,
                                Math.max(0, (videoPlayer.positionMs / videoPlayer.durationMs) * 100),
                              )
                            : 0
                        }%`,
                      }}
                    />
                  </div>
                </aside>
              )}

              {/* Decorative Android gesture pill indicator in bottom safe-area */}
              {isPhone && (
                <div
                  aria-hidden="true"
                  className="pointer-events-none absolute bottom-1.5 left-0 right-0 z-20 flex justify-center"
                >
                  <div
                    className="w-28 h-1 rounded-full"
                    style={{
                      backgroundColor:
                        scheme === 'dark'
                          ? 'var(--host-pill-dark)'
                          : 'var(--host-pill-light)',
                    }}
                  />
                </div>
              )}
            </div>
          </div>
        ) : (
          <div
            role="status"
            aria-live="polite"
            className="text-xs text-[var(--host-muted-fg)]"
          >
            Starting Raag…
          </div>
        )}
        <div
          ref={scrubTooltipRef}
          className="nsh-scrub-tooltip"
          aria-hidden="true"
          data-testid="seek-scrub-tooltip"
        />
        <div
          ref={storyboardCardRef}
          className="nsh-storyboard-card"
          aria-hidden="true"
          data-testid="video-storyboard-hover-card"
        >
          <div ref={storyboardTileRef} className="nsh-storyboard-tile" />
          <div ref={storyboardLabelRef} className="nsh-storyboard-label" />
        </div>
      </main>
    </div>
  );
}
