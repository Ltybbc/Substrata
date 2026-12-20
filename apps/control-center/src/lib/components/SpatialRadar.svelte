<script lang="ts">
  import Icons, { type IconName } from './Icons.svelte';
  import { t } from '../i18n/index.svelte';
  import type { AudioSourceConfig } from '../types';

  let {
    sources,
    selectedId,
    audioEnergy,
    masterMuted,
    onSelect,
    onMove,
  }: {
    sources: AudioSourceConfig[];
    selectedId: string | null;
    audioEnergy: number;
    masterMuted: boolean;
    onSelect: (id: string) => void;
    onMove: (source: AudioSourceConfig, commit: boolean) => void;
  } = $props();

  const SIZE = 460;
  const CENTER = SIZE / 2;
  const MAX_RADIUS = 148;
  const OUTSIDE_WINDOW_RATIO = 0.65;
  const OUTSIDE_WINDOW_DIST = 1.35;

  function radialToDistance(radial: number): number {
    const r = Math.max(0, Math.min(1.42, radial));
    if (r <= OUTSIDE_WINDOW_RATIO) {
      return Math.round((0.45 + r * (0.9 / OUTSIDE_WINDOW_RATIO)) * 100) / 100;
    }
    return Math.round(Math.min(3.8, OUTSIDE_WINDOW_DIST + (r - OUTSIDE_WINDOW_RATIO) * 3.5) * 100) / 100;
  }

  let svgEl: SVGSVGElement | null = $state(null);
  let draggingId = $state<string | null>(null);
  let lastEmitMs = 0;

  function sourceToSvg(src: AudioSourceConfig): { cx: number; cy: number } {
    const x = Math.max(-1, Math.min(1, src.x));
    const y = Math.max(-1, Math.min(1, src.y));
    return {
      cx: CENTER + x * MAX_RADIUS,
      cy: CENTER - y * MAX_RADIUS,
    };
  }

  function sourceColor(src: AudioSourceConfig): string {
    if (src.muted) return '#64748b';
    switch (src.type) {
      case 'procedural_rain':
        return '#38bdf8';
      case 'procedural_wind':
        return '#2dd4bf';
      case 'procedural_fire':
        return '#fb923c';
      case 'procedural_ambience':
        return '#34d399';
      case 'ambient_pad':
        return '#a78bfa';
      case 'audio_file':
        return '#fbbf24';
    }
  }

  function sourceIcon(src: AudioSourceConfig): IconName {
    switch (src.type) {
      case 'procedural_rain':
        return 'rain';
      case 'procedural_wind':
        return 'wind';
      case 'procedural_fire':
        return 'fire';
      case 'procedural_ambience':
        return 'nature';
      case 'ambient_pad':
        return 'pad';
      case 'audio_file':
        return 'audio-file';
    }
  }

  function shortName(src: AudioSourceConfig): string {
    if (src.type === 'audio_file') {
      const parts = src.path.split(/[\\/]/);
      return parts[parts.length - 1] ?? src.id;
    }
    return src.id;
  }

  function clientToCoords(clientX: number, clientY: number): { x: number; y: number } | null {
    if (!svgEl) return null;
    const ctm = svgEl.getScreenCTM();
    let sx: number;
    let sy: number;
    if (ctm) {
      const pt = svgEl.createSVGPoint();
      pt.x = clientX;
      pt.y = clientY;
      const svgPt = pt.matrixTransform(ctm.inverse());
      sx = svgPt.x;
      sy = svgPt.y;
    } else {
      const rect = svgEl.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return null;
      const side = Math.min(rect.width, rect.height);
      const ox = rect.left + (rect.width - side) * 0.5;
      const oy = rect.top + (rect.height - side) * 0.5;
      sx = ((clientX - ox) / side) * SIZE;
      sy = ((clientY - oy) / side) * SIZE;
    }
    const x = Math.max(-1, Math.min(1, (sx - CENTER) / MAX_RADIUS));
    const y = Math.max(-1, Math.min(1, (CENTER - sy) / MAX_RADIUS));
    return {
      x: Math.round(x * 1000) / 1000,
      y: Math.round(y * 1000) / 1000,
    };
  }

  function handlePointerDown(e: PointerEvent, src: AudioSourceConfig) {
    e.stopPropagation();
    onSelect(src.id);
    draggingId = src.id;
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
  }

  function handlePointerMove(e: PointerEvent, src: AudioSourceConfig) {
    if (draggingId !== src.id) return;
    const coords = clientToCoords(e.clientX, e.clientY);
    if (!coords) return;

    const now = performance.now();
    const shouldSend = now - lastEmitMs >= 16;
    if (!shouldSend) return;
    lastEmitMs = now;

    // Couple radial position smoothly with perceived distance, aligning 0.65 radius with 1.35 m window edge.
    const radial = Math.hypot(coords.x, coords.y);
    const nextDist = radialToDistance(radial);
    onMove(
      {
        ...src,
        x: coords.x,
        y: coords.y,
        distance: nextDist,
      },
      false
    );
  }

  function handlePointerUp(e: PointerEvent, src: AudioSourceConfig) {
    if (draggingId !== src.id) return;
    draggingId = null;
    const coords = clientToCoords(e.clientX, e.clientY);
    if (coords) {
      const radial = Math.hypot(coords.x, coords.y);
      const nextDist = radialToDistance(radial);
      onMove(
        {
          ...src,
          x: coords.x,
          y: coords.y,
          distance: nextDist,
        },
        true
      );
    }
  }
</script>

<div class="relative flex aspect-square w-full items-center justify-center overflow-hidden p-1">
  <svg
    bind:this={svgEl}
    viewBox="0 0 {SIZE} {SIZE}"
    preserveAspectRatio="xMidYMid meet"
    class="aspect-square h-full max-h-full w-full max-w-full select-none"
    role="img"
    aria-label={t('soundscape.radarAria')}
  >
    <defs>
      <radialGradient id="radar-room-bg" cx="50%" cy="54%" r="55%">
        <stop offset="0%" stop-color="rgba(251, 191, 36, 0.085)" />
        <stop offset="65%" stop-color="rgba(30, 41, 59, 0.42)" />
        <stop offset="100%" stop-color="rgba(15, 23, 42, 0.85)" />
      </radialGradient>
      <linearGradient id="radar-outside-sky" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#0b1530" />
        <stop offset="45%" stop-color="#112244" />
        <stop offset="100%" stop-color="#091326" />
      </linearGradient>
      <linearGradient id="radar-glass-pane" x1="0%" y1="0%" x2="100%" y2="100%">
        <stop offset="0%" stop-color="rgba(186, 230, 253, 0.58)" />
        <stop offset="50%" stop-color="rgba(56, 189, 248, 0.22)" />
        <stop offset="100%" stop-color="rgba(186, 230, 253, 0.52)" />
      </linearGradient>
      <clipPath id="outside-ring-clip">
        <circle cx={CENTER} cy={CENTER} r={MAX_RADIUS} />
      </clipPath>
      <filter id="node-glow" x="-60%" y="-60%" width="220%" height="220%">
        <feGaussianBlur stdDeviation="4.5" result="blur" />
        <feMerge>
          <feMergeNode in="blur" />
          <feMergeNode in="SourceGraphic" />
        </feMerge>
      </filter>
    </defs>

    <!-- Atmospheric Night Street Panorama ("Outside Window" zone, distance > 1.35 m) -->
    <g clip-path="url(#outside-ring-clip)">
      <rect
        x={CENTER - MAX_RADIUS}
        y={CENTER - MAX_RADIUS}
        width={MAX_RADIUS * 2}
        height={MAX_RADIUS * 2}
        fill="url(#radar-outside-sky)"
      />
      <!-- Soft night clouds -->
      <ellipse cx={CENTER - 68} cy={CENTER - 118} rx="34" ry="11" fill="rgba(148, 163, 184, 0.14)" />
      <ellipse cx={CENTER + 58} cy={CENTER - 122} rx="42" ry="12" fill="rgba(148, 163, 184, 0.12)" />
      <ellipse cx={CENTER - 116} cy={CENTER - 36} rx="26" ry="9" fill="rgba(148, 163, 184, 0.10)" />
      <ellipse cx={CENTER + 112} cy={CENTER + 16} rx="30" ry="10" fill="rgba(148, 163, 184, 0.09)" />
      <!-- Subtle stars in upper night sky -->
      {#each [[-92, -104, 1.3], [-42, -126, 1.0], [18, -134, 1.4], [86, -110, 1.1], [116, -68, 1.0], [-122, -62, 1.1], [44, -108, 0.9]] as [sx, sy, sr]}
        <circle cx={CENTER + sx} cy={CENTER + sy} r={sr} fill="rgba(224, 242, 254, 0.65)" />
      {/each}
      <!-- Crescent moon outside the window -->
      <g transform="translate({CENTER + 86}, {CENTER - 98})">
        <circle r="11" fill="rgba(224, 242, 254, 0.78)" />
        <circle cx="4.5" cy="-2.5" r="9.5" fill="#0d1b38" />
      </g>
      <!-- Subtle diagonal rain streaks outdoors -->
      <g stroke="rgba(125, 211, 252, 0.24)" stroke-width="1" stroke-linecap="round">
        <line x1={CENTER - 102} y1={CENTER - 96} x2={CENTER - 108} y2={CENTER - 74} />
        <line x1={CENTER - 74} y1={CENTER - 122} x2={CENTER - 80} y2={CENTER - 100} />
        <line x1={CENTER - 36} y1={CENTER - 134} x2={CENTER - 42} y2={CENTER - 110} />
        <line x1={CENTER + 10} y1={CENTER - 132} x2={CENTER + 4} y2={CENTER - 108} />
        <line x1={CENTER + 52} y1={CENTER - 124} x2={CENTER + 46} y2={CENTER - 102} />
        <line x1={CENTER + 114} y1={CENTER - 48} x2={CENTER + 108} y2={CENTER - 26} />
        <line x1={CENTER - 124} y1={CENTER - 20} x2={CENTER - 130} y2={CENTER + 4} />
        <line x1={CENTER - 118} y1={CENTER + 34} x2={CENTER - 124} y2={CENTER + 56} />
        <line x1={CENTER + 118} y1={CENTER + 34} x2={CENTER + 112} y2={CENTER + 58} />
      </g>
    </g>
    <circle
      cx={CENTER}
      cy={CENTER}
      r={MAX_RADIUS}
      fill="none"
      stroke="rgba(125, 211, 252, 0.34)"
      stroke-width="1.4"
    />

    <!-- Cozy indoor room interior (r <= 0.65 * MAX_RADIUS) -->
    <circle
      cx={CENTER}
      cy={CENTER}
      r={MAX_RADIUS * OUTSIDE_WINDOW_RATIO}
      fill="url(#radar-room-bg)"
      stroke="rgba(148, 163, 184, 0.36)"
      stroke-width="2.2"
    />
    <!-- Subtle circular rug / cozy interior ring -->
    <circle
      cx={CENTER}
      cy={CENTER}
      r={MAX_RADIUS * 0.42}
      fill="rgba(251, 191, 36, 0.03)"
      stroke="rgba(253, 230, 138, 0.14)"
      stroke-width="1"
      stroke-dasharray="4 4"
    />
    <!-- Curved glass window frame along the top (front) wall -->
    <path
      d="M {CENTER - 76} {CENTER - 60} A {MAX_RADIUS * OUTSIDE_WINDOW_RATIO} {MAX_RADIUS * OUTSIDE_WINDOW_RATIO} 0 0 1 {CENTER + 76} {CENTER - 60}"
      fill="none"
      stroke="url(#radar-glass-pane)"
      stroke-width="8.5"
      stroke-linecap="round"
    />
    <path
      d="M {CENTER - 76} {CENTER - 60} A {MAX_RADIUS * OUTSIDE_WINDOW_RATIO} {MAX_RADIUS * OUTSIDE_WINDOW_RATIO} 0 0 1 {CENTER + 76} {CENTER - 60}"
      fill="none"
      stroke="rgba(224, 242, 254, 0.72)"
      stroke-width="1.3"
      stroke-linecap="round"
    />
    <!-- Window frame mullions dividing the curved glass -->
    <line x1={CENTER - 34} y1={CENTER - 86} x2={CENTER - 37} y2={CENTER - 94} stroke="rgba(224, 242, 254, 0.72)" stroke-width="2" stroke-linecap="round" />
    <line x1={CENTER} y1={CENTER - 92} x2={CENTER} y2={CENTER - 101} stroke="rgba(224, 242, 254, 0.72)" stroke-width="2" stroke-linecap="round" />
    <line x1={CENTER + 34} y1={CENTER - 86} x2={CENTER + 37} y2={CENTER - 94} stroke="rgba(224, 242, 254, 0.72)" stroke-width="2" stroke-linecap="round" />

    <text
      x={CENTER}
      y={CENTER - MAX_RADIUS * OUTSIDE_WINDOW_RATIO - 16}
      text-anchor="middle"
      fill="rgba(186, 230, 253, 0.88)"
      font-size="8.5"
      font-weight="600"
      letter-spacing="0.14em"
    >
      {t('soundscape.radarOutsideWindow')}
    </text>
    <text
      x={CENTER}
      y={CENTER + MAX_RADIUS * OUTSIDE_WINDOW_RATIO - 14}
      text-anchor="middle"
      fill="rgba(253, 230, 138, 0.50)"
      font-size="7.5"
      font-weight="600"
      letter-spacing="0.14em"
    >
      {t('soundscape.radarInsideRoom')}
    </text>

    <!-- Concentric distance rings -->
    {#each [0.25, 0.5, 0.75, 1.0] as ratio, idx}
      <circle
        cx={CENTER}
        cy={CENTER}
        r={MAX_RADIUS * ratio}
        fill="none"
        stroke="var(--border-subtle)"
        stroke-width={idx === 3 ? '1.1' : '0.9'}
        stroke-dasharray={idx === 3 ? undefined : '3 4'}
      />
    {/each}

    <!-- Crosshair axes -->
    <line
      x1={CENTER - MAX_RADIUS - 8}
      y1={CENTER}
      x2={CENTER + MAX_RADIUS + 8}
      y2={CENTER}
      stroke="var(--border-subtle)"
      stroke-width="1"
    />
    <line
      x1={CENTER}
      y1={CENTER - MAX_RADIUS - 8}
      x2={CENTER}
      y2={CENTER + MAX_RADIUS + 8}
      stroke="var(--border-subtle)"
      stroke-width="1"
    />

    <!-- Cardinal labels -->
    <text
      x={CENTER}
      y={CENTER - MAX_RADIUS - 14}
      text-anchor="middle"
      fill="var(--text-muted)"
      font-size="10"
      font-weight="600"
      letter-spacing="0.08em"
    >
      {t('soundscape.radarFront')}
    </text>
    <text
      x={CENTER}
      y={CENTER + MAX_RADIUS + 20}
      text-anchor="middle"
      fill="var(--text-muted)"
      font-size="10"
      font-weight="600"
      letter-spacing="0.08em"
    >
      {t('soundscape.radarRear')}
    </text>
    <text
      x={CENTER - MAX_RADIUS - 12}
      y={CENTER + 3}
      text-anchor="end"
      fill="var(--text-muted)"
      font-size="10"
      font-weight="600"
    >
      {t('soundscape.radarLeft')}
    </text>
    <text
      x={CENTER + MAX_RADIUS + 12}
      y={CENTER + 3}
      text-anchor="start"
      fill="var(--text-muted)"
      font-size="10"
      font-weight="600"
    >
      {t('soundscape.radarRight')}
    </text>

    <!-- Listener at (0, 0) -->
    <g transform="translate({CENTER}, {CENTER})">
      <circle
        r={14 + (masterMuted ? 0 : audioEnergy * 7)}
        fill="var(--accent)"
        opacity={masterMuted ? 0.05 : 0.14}
      />
      <circle
        r="9"
        fill="var(--bg-elevated)"
        stroke="var(--accent)"
        stroke-width="1.6"
      />
      <circle r="2.8" fill="var(--accent)" />
    </g>

    <!-- Spatial Audio Source Nodes -->
    {#each sources as src (src.id)}
      {@const pos = sourceToSvg(src)}
      {@const color = sourceColor(src)}
      {@const isSelected = src.id === selectedId}
      {@const isDragging = src.id === draggingId}
      {@const isOutside = src.distance > OUTSIDE_WINDOW_DIST}
      {@const waveScale = src.muted || masterMuted ? 1 : 1.0 + Math.min(1.4, src.volume) * 0.85}
      {@const haloRadius = src.muted || masterMuted ? 18 : 22 + audioEnergy * 14 * Math.min(src.volume, 1.4)}
      <g
        transform="translate({pos.cx}, {pos.cy})"
        class="cursor-grab active:cursor-grabbing focus:outline-none"
        role="button"
        tabindex="0"
        aria-label={t('soundscape.radarSourceAria', {
          name: shortName(src),
          x: src.x.toFixed(2),
          y: src.y.toFixed(2),
        })}
        onpointerdown={(e) => handlePointerDown(e, src)}
        onpointermove={(e) => handlePointerMove(e, src)}
        onpointerup={(e) => handlePointerUp(e, src)}
        onpointercancel={() => (draggingId = null)}
        onkeydown={(e) => {
          const step = e.shiftKey ? 0.1 : 0.04;
          let dx = 0;
          let dy = 0;
          if (e.key === 'ArrowLeft') dx = -step;
          else if (e.key === 'ArrowRight') dx = step;
          else if (e.key === 'ArrowUp') dy = step;
          else if (e.key === 'ArrowDown') dy = -step;
          else return;
          e.preventDefault();
          const nx = Math.round(Math.max(-1, Math.min(1, src.x + dx)) * 1000) / 1000;
          const ny = Math.round(Math.max(-1, Math.min(1, src.y + dy)) * 1000) / 1000;
          const radial = Math.hypot(nx, ny);
          const nextDist = radialToDistance(radial);
          onSelect(src.id);
          onMove({ ...src, x: nx, y: ny, distance: nextDist }, true);
        }}
      >
        <!-- Line to listener when selected -->
        {#if isSelected}
          <line
            x1="0"
            y1="0"
            x2={CENTER - pos.cx}
            y2={CENTER - pos.cy}
            stroke={color}
            stroke-opacity="0.32"
            stroke-width="1.2"
            stroke-dasharray="3 3"
          />
        {/if}

        <!-- Animated pulsing sound waves (static CSS timing avoids 45 Hz inline animation restarts) -->
        {#if !src.muted && !masterMuted && src.volume > 0.02}
          <circle
            r="16"
            fill="none"
            stroke={color}
            stroke-width={isOutside ? '1.0' : '1.35'}
            stroke-dasharray={isOutside ? '3 3' : undefined}
            class="radar-wave"
            style="--wave-scale: {waveScale.toFixed(2)}; --wave-opacity: {Math.min(0.6, 0.22 + src.volume * 0.24).toFixed(2)};"
          />
          <circle
            r="16"
            fill="none"
            stroke={color}
            stroke-width={isOutside ? '0.9' : '1.15'}
            stroke-dasharray={isOutside ? '3 3' : undefined}
            class="radar-wave radar-wave-delayed"
            style="--wave-scale: {waveScale.toFixed(2)}; --wave-opacity: {Math.min(0.5, 0.16 + src.volume * 0.2).toFixed(2)};"
          />
        {/if}

        <!-- Pulsing audio halo -->
        <circle
          r={haloRadius}
          fill={color}
          opacity={src.muted ? 0.06 : isSelected ? 0.2 : 0.12}
        />

        <!-- Glass boundary hint ring when source sits behind the window -->
        {#if isOutside && !src.muted}
          <circle
            r="19.5"
            fill="none"
            stroke="rgba(125, 211, 252, 0.55)"
            stroke-width="1"
            stroke-dasharray="2.5 2.5"
          />
        {/if}

        <!-- Selection ring -->
        {#if isSelected || isDragging}
          <circle
            r="21"
            fill="none"
            stroke={color}
            stroke-width="1.6"
            stroke-opacity="0.85"
          />
        {/if}

        <!-- Node puck -->
        <circle
          r="15.5"
          fill="var(--bg-elevated)"
          stroke={color}
          stroke-width={isSelected ? '2' : '1.4'}
          filter={src.muted ? undefined : 'url(#node-glow)'}
        />

        <!-- Centered icon -->
        <g transform="translate(-8, -8)" style="color: {color}">
          <Icons name={sourceIcon(src)} size={16} />
        </g>

        <!-- Label pill -->
        <g transform="translate(0, 27)">
          <rect
            x="-46"
            y="-9"
            width="92"
            height="17"
            rx="5"
            fill="var(--bg-well)"
            fill-opacity="0.9"
            stroke={isSelected ? color : 'var(--border-subtle)'}
            stroke-width="0.9"
          />
          <text
            y="3"
            text-anchor="middle"
            fill={src.muted ? 'var(--text-muted)' : 'var(--text-primary)'}
            font-size="10"
            font-weight="500"
          >
            {shortName(src).slice(0, 14)}
          </text>
        </g>
      </g>
    {/each}
  </svg>
</div>

<style>
  .radar-wave {
    transform-origin: 0 0;
    animation: radarPulse 2.4s ease-out infinite;
    pointer-events: none;
    will-change: transform, opacity;
  }

  .radar-wave-delayed {
    animation-delay: 1.2s;
  }

  @keyframes radarPulse {
    0% {
      transform: scale(0.95);
      opacity: var(--wave-opacity, 0.35);
    }
    100% {
      transform: scale(var(--wave-scale, 2.0));
      opacity: 0;
    }
  }
</style>
