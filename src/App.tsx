/**
 * @license
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import React, { useCallback, useEffect, useReducer, useRef, useState } from 'react';
import { Download, Monitor, Moon, RefreshCw, Smartphone, Sun } from 'lucide-react';
import {
  INITIAL_PREVIEW_STATE,
  formatHostError,
  previewReducer,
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

interface NodeViewProps {
  node: NshNode;
  ambient?: NshAmbientPayload;
  isRoot?: boolean;
  insideButton?: boolean;
  onPress: (id: number, x?: number, y?: number) => void;
  onFocus: (id: number) => void;
  onInput: (id: number, text: string) => void;
  onSubmit: (id: number, text: string) => void;
  onScroll: (id: number, x: number, y: number) => void;
}

function NshNodeView({
  node,
  ambient,
  isRoot = false,
  insideButton = false,
  onPress,
  onFocus,
  onInput,
  onSubmit,
  onScroll,
}: NodeViewProps) {
  const [draft, setDraft] = useState(node.inputValue);
  const scrollTimer = useRef<number | null>(null);

  useEffect(() => {
    setDraft(node.inputValue);
  }, [node.inputValue]);

  useEffect(() => {
    return () => {
      if (scrollTimer.current !== null) {
        window.clearTimeout(scrollTimer.current);
      }
    };
  }, []);

  const useBackdropBlur = !IS_HEADLESS_BROWSER && node.backdropBlurPx > 0;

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
      ? `blur(${Math.min(node.backdropBlurPx, 20)}px) saturate(1.35)`
      : undefined,
    WebkitBackdropFilter: useBackdropBlur
      ? `blur(${Math.min(node.backdropBlurPx, 20)}px) saturate(1.35)`
      : undefined,
    overflow: node.scrollable
      ? undefined
      : node.overflowHidden
        ? 'hidden'
        : 'visible',
    pointerEvents: node.pointerNone ? 'none' : undefined,
    fontFamily:
      'Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
  };

  if (
    ambient &&
    (node.testId === 'ambient-shell-backdrop' ||
      node.testId === 'ambient-now-playing-backdrop')
  ) {
    if (ambient.dynamicEnabled === false) {
      return (
        <div
          data-testid={node.testId}
          data-ambient-dynamic="false"
          aria-hidden="true"
          style={{
            ...baseStyle,
            backgroundColor: node.bg ?? baseStyle.backgroundColor,
            overflow: 'hidden',
          }}
        />
      );
    }
    const paused = ambient.reducedMotion;
    const calm = !paused && !ambient.isPlaying;
    const blobState = paused
      ? ' nsh-ambient-paused'
      : calm
        ? ' nsh-ambient-calm'
        : '';
    const isNowPlaying = node.testId === 'ambient-now-playing-backdrop';
    const baseMatch = ambient.base.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/);
    const isDarkBase = baseMatch
      ? Number(baseMatch[1]) + Number(baseMatch[2]) + Number(baseMatch[3]) < 360
      : true;
    const boost = isNowPlaying ? 1.24 : 1.08;
    const orbGradient = (rgb: string, peakAlpha: number) => {
      const m = rgb.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/);
      if (!m) {
        return `radial-gradient(closest-side, ${rgb} 0%, transparent 100%)`;
      }
      const [, r, g, b] = m;
      const peak = Math.min(0.98, peakAlpha * boost);
      const a1 = (peak * 0.96).toFixed(3);
      const a2 = (peak * 0.62).toFixed(3);
      const a3 = (peak * 0.24).toFixed(3);
      return `radial-gradient(closest-side, rgba(${r},${g},${b},${a1}) 0%, rgba(${r},${g},${b},${a2}) 42%, rgba(${r},${g},${b},${a3}) 74%, rgba(${r},${g},${b},0) 100%)`;
    };
    const sheenColor = (rgb: string, alpha: number) => {
      const m = rgb.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/);
      if (!m) return 'transparent';
      return `rgba(${m[1]},${m[2]},${m[3]},${alpha.toFixed(3)})`;
    };
    return (
      <div
        data-testid={node.testId}
        data-ambient-dynamic="true"
        data-ambient-accent={ambient.accent}
        data-ambient-playing={ambient.isPlaying ? 'true' : 'false'}
        aria-hidden="true"
        style={{
          ...baseStyle,
          backgroundColor: ambient.base,
          overflow: 'hidden',
          transition: paused ? undefined : 'background-color 650ms ease',
        }}
      >
        <div
          className={`nsh-ambient-sheen${blobState}`}
          style={{
            position: 'absolute',
            inset: '-45%',
            background: `conic-gradient(from 0deg at 50% 50%, transparent 0deg, ${sheenColor(
              ambient.accent,
              isDarkBase ? 0.34 : 0.22,
            )} 90deg, transparent 180deg, ${sheenColor(
              ambient.complementary,
              isDarkBase ? 0.30 : 0.20,
            )} 270deg, transparent 360deg)`,
            filter: 'blur(42px)',
          }}
        />
        <div
          className={`nsh-ambient-blob-a${blobState}`}
          style={{
            position: 'absolute',
            insetInlineStart: '-24%',
            top: '-28%',
            width: '96%',
            height: '104%',
            borderRadius: '9999px',
            background: orbGradient(ambient.accent, isDarkBase ? 0.90 : 0.68),
          }}
        />
        <div
          className={`nsh-ambient-blob-b${blobState}`}
          style={{
            position: 'absolute',
            insetInlineStart: '20%',
            top: '4%',
            width: '98%',
            height: '106%',
            borderRadius: '9999px',
            background: orbGradient(
              ambient.complementary,
              isDarkBase ? 0.86 : 0.62,
            ),
            mixBlendMode: isDarkBase ? 'screen' : 'normal',
          }}
        />
        <div
          className={`nsh-ambient-blob-c${blobState}`}
          style={{
            position: 'absolute',
            insetInlineStart: '-8%',
            top: '32%',
            width: '88%',
            height: '94%',
            borderRadius: '9999px',
            background: orbGradient(ambient.accent, isDarkBase ? 0.68 : 0.48),
          }}
        />
        <div
          className={`nsh-ambient-blob-d${blobState}`}
          style={{
            position: 'absolute',
            insetInlineStart: '42%',
            top: '-24%',
            width: '82%',
            height: '90%',
            borderRadius: '9999px',
            background: orbGradient(
              ambient.complementary,
              isDarkBase ? 0.64 : 0.44,
            ),
            mixBlendMode: isDarkBase ? 'screen' : 'normal',
          }}
        />
        <div
          className={`nsh-ambient-blob-e${blobState}`}
          style={{
            position: 'absolute',
            insetInlineStart: '12%',
            top: '18%',
            width: '72%',
            height: '78%',
            borderRadius: '9999px',
            background: orbGradient(ambient.accent, isDarkBase ? 0.46 : 0.34),
            mixBlendMode: isDarkBase ? 'screen' : 'normal',
          }}
        />
      </div>
    );
  }

  if (node.isInput) {
    const inputFontRem = Math.max(1, (node.inputFontSize || 16) / 16);
    return (
      <input
        type="text"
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
      <img
        src={node.imageUri}
        alt={node.a11yLabel ?? ''}
        data-testid={node.testId ?? undefined}
        style={{ ...baseStyle, objectFit: 'cover', display: 'block' }}
      />
    );
  }

  if (node.kind === 'text') {
    const firstSpan = node.spans[0];
    const baseFontPx = firstSpan?.fontSize || 14;
    const computedLineHeight = firstSpan?.lineHeight
      ? Number(Math.max(1.3, firstSpan.lineHeight / baseFontPx).toFixed(3))
      : 1.4;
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
          lineHeight: node.maxLines > 1 ? Math.min(computedLineHeight, 1.32) : computedLineHeight,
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

  const renderChildren = () =>
    node.children.map((child) => (
      <NshNodeView
        key={child.id}
        node={child}
        ambient={ambient}
        insideButton={insideButton || node.pressable}
        onPress={onPress}
        onFocus={onFocus}
        onInput={onInput}
        onSubmit={onSubmit}
        onScroll={onScroll}
      />
    ));

  if (node.scrollable) {
    return (
      <div
        data-testid={node.testId ?? undefined}
        className="nsh-scroll"
        onScroll={(e) => {
          const el = e.currentTarget;
          const sx = el.scrollLeft;
          const sy = el.scrollTop;
          if (scrollTimer.current !== null) {
            window.clearTimeout(scrollTimer.current);
          }
          scrollTimer.current = window.setTimeout(() => {
            onScroll(node.id, sx, sy);
          }, 90);
        }}
        style={{
          ...baseStyle,
          overflowX: node.scrollHorizontal ? 'auto' : 'hidden',
          overflowY: node.scrollHorizontal ? 'hidden' : 'auto',
          overscrollBehavior: 'contain',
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
          transitionProperty: 'opacity',
          transitionDuration: '120ms',
          transitionTimingFunction: 'ease',
        }}
        className={`nsh-pressable host-transition hover:brightness-110 active:opacity-80${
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

  return (
    <div
      data-testid={node.testId ?? undefined}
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
      className={node.pressable ? 'nsh-pressable' : undefined}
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
  const busy = preview.inFlightCount > 0;
  const inFlightRef = useRef(preview.inFlightCount);
  const treeVersionRef = useRef<number>(tree?.version ?? -1);
  inFlightRef.current = preview.inFlightCount;
  treeVersionRef.current = tree?.version ?? -1;

  // Keep live playback clock, synced lyrics, and auto-advance transitions in sync
  // while a song is playing, without dispatching redundant state updates or racing inputs.
  const isPlayingLive = Boolean(tree?.ambient?.isPlaying);
  useEffect(() => {
    if (!isPlayingLive) return;
    let cancelled = false;
    const poll = async () => {
      if (cancelled || inFlightRef.current > 0) return;
      const seq = ++reqSeqRef.current;
      try {
        const res = await fetch('/api/nsh/tree');
        if (!res.ok || cancelled) return;
        const data: NshTreeResponse = await res.json();
        if (cancelled) return;
        if (data.version !== treeVersionRef.current) {
          dispatch({ type: 'tree_received', seq, tree: data });
        }
      } catch {
        // Transient network hiccup; ignore on background poll
      }
    };
    const timer = window.setInterval(() => {
      void poll();
    }, 300);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [isPlayingLive]);

  const device: PreviewDevice = tree?.device ?? 'android';
  const isPhone = device === 'android' || device === 'compact';
  const scheme = tree?.scheme ?? 'dark';
  const apkMb = tree?.apkSizeBytes
    ? (tree.apkSizeBytes / (1024 * 1024)).toFixed(2)
    : null;
  const nextThemeLabel = scheme === 'dark' ? 'Light theme' : 'Dark theme';

  return (
    <div className="min-h-screen w-full bg-[var(--host-bg)] text-[var(--host-fg)] flex flex-col">
      {/* Slim Pure-Rust NSH Host Control Bar */}
      <header className="w-full border-b border-[var(--host-border)] bg-[var(--host-surface)] px-4 py-2.5 flex flex-wrap items-center justify-between gap-3">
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
            <h1 className="text-sm font-semibold leading-snug text-[var(--host-fg)]">
              Raag — Pure Rust NSH Live Host
            </h1>
            <div className="text-xs text-[var(--host-muted-fg)]">
              {tree?.engine ?? 'Connecting to Rust nsh-engine 0.7.0…'}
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
                  className={`flex items-center gap-1.5 px-2.5 py-2 rounded-md text-xs font-medium tabular-nums host-focus host-transition transition-colors duration-150 cursor-pointer ${
                    active
                      ? 'bg-[var(--host-primary)] text-[var(--host-primary-fg)] font-semibold'
                      : 'text-[var(--host-muted-fg)] hover:text-[var(--host-fg)] hover:bg-[var(--host-elevated-hover)]'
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
            className="flex items-center gap-1.5 px-3 py-2 rounded-lg border border-[var(--host-border)] bg-[var(--host-elevated)] text-xs font-medium text-[var(--host-fg)] hover:bg-[var(--host-elevated-hover)] host-focus host-transition transition-colors duration-150 cursor-pointer"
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
            className="flex items-center justify-center p-2 rounded-lg border border-[var(--host-border)] bg-[var(--host-elevated)] text-xs text-[var(--host-muted-fg)] hover:text-[var(--host-fg)] hover:bg-[var(--host-elevated-hover)] host-focus host-transition transition-colors duration-150 cursor-pointer"
          >
            <RefreshCw
              className={`w-3.5 h-3.5 ${busy ? 'animate-spin host-spin' : ''}`}
              aria-hidden="true"
            />
          </button>

          {tree?.apkAvailable && (
            <a
              href="/raag-arm64-debug.apk"
              download="raag-arm64-debug.apk"
              className="flex items-center gap-1.5 px-3 py-2 rounded-lg bg-[var(--host-primary)] hover:bg-[var(--host-primary-hover)] text-[var(--host-primary-fg)] text-xs font-semibold tabular-nums host-focus host-transition transition-colors duration-150"
            >
              <Download className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              Download APK {apkMb ? `(${apkMb} MB)` : '(arm64-v8a)'}
            </a>
          )}
        </div>
      </header>

      {/* Live NSH Native View Surface */}
      <main className="flex-1 flex items-center justify-center p-2 md:p-3 overflow-auto">
        {error ? (
          <div
            role="status"
            aria-live="polite"
            className="max-w-md w-full rounded-xl border border-[var(--host-border-strong)] bg-[var(--host-elevated)] p-5 text-center space-y-3"
          >
            <h2 className="text-sm font-semibold text-[var(--host-fg)]">
              Waiting for Pure Rust NSH Engine
            </h2>
            <p className="text-xs leading-relaxed text-[var(--host-muted-fg)] break-words">
              {error}
            </p>
            <button
              type="button"
              onClick={() => void fetchTree()}
              className="px-4 py-2 rounded-lg bg-[var(--host-primary)] hover:bg-[var(--host-primary-hover)] text-[var(--host-primary-fg)] text-xs font-semibold host-focus host-transition transition-colors duration-150 cursor-pointer"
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
              style={{
                width: tree.width,
                height: tree.height,
                position: 'relative',
                overflow: 'hidden',
                borderRadius: isPhone ? '27px' : '9px',
                backgroundColor:
                  scheme === 'dark'
                    ? 'var(--host-viewport-dark)'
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
            Booting Pure Rust NSH Engine…
          </div>
        )}
      </main>
    </div>
  );
}
