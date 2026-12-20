<script lang="ts">
  export type IconName =
    | 'sparkles'
    | 'radar'
    | 'monitor'
    | 'sliders'
    | 'rain'
    | 'wind'
    | 'fire'
    | 'nature'
    | 'pad'
    | 'audio-file'
    | 'video'
    | 'music'
    | 'play'
    | 'pause'
    | 'skip-prev'
    | 'skip-next'
    | 'volume-on'
    | 'volume-off'
    | 'camera'
    | 'minimize'
    | 'close'
    | 'plus'
    | 'trash'
    | 'folder'
    | 'check'
    | 'refresh'
    | 'link'
    | 'layout'
    | 'shield'
    | 'clock'
    | 'cpu'
    | 'brush'
    | 'sun'
    | 'chevron-left'
    | 'chevron-right'
    | 'compact'
    | 'lock'
    | 'unlock'
    | 'wave'
    | 'layers'
    | 'code'
    | 'alert';

  let { name, size = 16, class: className = '' }: { name: IconName; size?: number; class?: string } =
    $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.65"
  stroke-linecap="round"
  stroke-linejoin="round"
  class={className}
  aria-hidden="true"
>
  {#if name === 'sparkles'}
    <path d="M12 3l1.9 4.7L18.5 9.5l-4.6 1.8L12 16l-1.9-4.7L5.5 9.5l4.6-1.8L12 3z" />
    <path d="M19 15l.9 2.1 2.1.9-2.1.9L19 21l-.9-2.1L16 18l2.1-.9L19 15z" />
  {:else if name === 'radar'}
    <circle cx="12" cy="12" r="9" />
    <circle cx="12" cy="12" r="4.5" stroke-dasharray="2 2.5" />
    <circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none" />
    <path d="M12 12l5.8-5.8" />
  {:else if name === 'monitor'}
    <rect x="2.5" y="4" width="19" height="12.5" rx="2" />
    <path d="M8.5 20h7M12 16.5V20" />
  {:else if name === 'sliders'}
    <path d="M4 6h16M4 12h16M4 18h16" />
    <circle cx="9" cy="6" r="2" fill="var(--bg-panel)" />
    <circle cx="15" cy="12" r="2" fill="var(--bg-panel)" />
    <circle cx="10" cy="18" r="2" fill="var(--bg-panel)" />
  {:else if name === 'rain'}
    <path d="M7 14.5a4.2 4.2 0 0 1-.4-8.3 5.5 5.5 0 0 1 10.6 1.5A3.6 3.6 0 0 1 17 14.5H7z" />
    <path d="M8.5 18l-1 2.5M12.5 18l-1 2.5M16.5 18l-1 2.5" />
  {:else if name === 'wind'}
    <path d="M3 9h12.5a2.5 2.5 0 1 0-2.5-2.5" />
    <path d="M3 13h16a2 2 0 1 1-2 2" />
    <path d="M3 17h8.5a2 2 0 1 1-2 2" />
  {:else if name === 'fire'}
    <path d="M12 22c4.2 0 7-2.8 7-6.8 0-3.5-2.7-6.2-4.6-8.4-.5-.6-1.4-.3-1.5.5-.1 1.4-.6 2.7-1.6 3.5C10.5 7.5 11.4 4.8 11 2.4c-3.8 2.2-6 6.2-6 12.8C5 19.2 7.8 22 12 22z" />
    <path d="M12 22c1.8 0 3-1.3 3-3.1 0-1.6-1.2-2.9-2.2-4.1-.5 1.1-1.3 1.7-2.2 2.2-.3.5-.6 1.2-.6 1.9 0 1.8 1.2 3.1 2 3.1z" />
  {:else if name === 'nature'}
    <path d="M12 3l-6.5 9h4l-3.5 6h12l-3.5-6h4L12 3z" />
    <path d="M12 18v3" />
  {:else if name === 'video'}
    <rect x="2.5" y="5" width="14" height="14" rx="2" />
    <path d="M16.5 10l5-3v10l-5-3z" />
  {:else if name === 'music'}
    <path d="M9 18V6l11-2v12" />
    <circle cx="6.5" cy="18" r="2.5" />
    <circle cx="17.5" cy="16" r="2.5" />
  {:else if name === 'play'}
    <polygon points="7 4 20 12 7 20 7 4" fill="currentColor" stroke="none" />
  {:else if name === 'pause'}
    <rect x="6" y="4" width="4.5" height="16" rx="1" fill="currentColor" stroke="none" />
    <rect x="13.5" y="4" width="4.5" height="16" rx="1" fill="currentColor" stroke="none" />
  {:else if name === 'skip-prev'}
    <rect x="5" y="5" width="2.2" height="14" rx="0.6" fill="currentColor" stroke="none" />
    <polygon points="19 5 9 12 19 19 19 5" fill="currentColor" stroke="none" />
  {:else if name === 'skip-next'}
    <polygon points="5 5 15 12 5 19 5 5" fill="currentColor" stroke="none" />
    <rect x="16.8" y="5" width="2.2" height="14" rx="0.6" fill="currentColor" stroke="none" />
  {:else if name === 'pad'}
    <path d="M4 12c2-4.5 4-4.5 6 0s4 4.5 6 0 3-3.5 4 0" />
    <circle cx="12" cy="12" r="9" opacity="0.3" />
  {:else if name === 'audio-file'}
    <path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" />
    <path d="M14 3v5h5" />
    <path d="M10 16.5v-4.2l4-1v4.2" />
    <circle cx="8.8" cy="16.5" r="1.2" />
    <circle cx="12.8" cy="15.5" r="1.2" />
  {:else if name === 'volume-on'}
    <path d="M11 5L6 9H3v6h3l5 4V5z" />
    <path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12" />
  {:else if name === 'volume-off'}
    <path d="M11 5L6 9H3v6h3l5 4V5z" />
    <path d="M16 9l5 6M21 9l-5 6" />
  {:else if name === 'camera'}
    <path d="M4 8.5h3l1.5-2.5h7L17 8.5h3a1.5 1.5 0 0 1 1.5 1.5v8.5A1.5 1.5 0 0 1 20 20H4a1.5 1.5 0 0 1-1.5-1.5V10A1.5 1.5 0 0 1 4 8.5z" />
    <circle cx="12" cy="14" r="3.2" />
  {:else if name === 'minimize'}
    <path d="M5 12h14" />
  {:else if name === 'close'}
    <path d="M6 6l12 12M18 6L6 18" />
  {:else if name === 'plus'}
    <path d="M12 5v14M5 12h14" />
  {:else if name === 'trash'}
    <path d="M4 7h16M9 7V4.5h6V7M7 7l1 13h8l1-13" />
  {:else if name === 'folder'}
    <path d="M3 7a2 2 0 0 1 2-2h4.5l2 2H19a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
  {:else if name === 'check'}
    <path d="M5 12.5l4.5 4.5L19 7.5" />
  {:else if name === 'refresh'}
    <path d="M20 12a8 8 0 1 1-2.3-5.6L20 8.5M20 4v4.5h-4.5" />
  {:else if name === 'link'}
    <path d="M10 13a4.5 4.5 0 0 0 6.4 0l2.1-2.1a4.5 4.5 0 0 0-6.4-6.4L10.8 5.8" />
    <path d="M14 11a4.5 4.5 0 0 0-6.4 0l-2.1 2.1a4.5 4.5 0 0 0 6.4 6.4l1.3-1.3" />
  {:else if name === 'layout'}
    <rect x="3" y="3" width="18" height="18" rx="2.5" />
    <path d="M3 9h18M9 21V9" />
  {:else if name === 'shield'}
    <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
    <path d="m9 12 2 2 4-4" />
  {:else if name === 'clock'}
    <circle cx="12" cy="12" r="9" />
    <path d="M12 7v5l3 2" />
  {:else if name === 'cpu'}
    <rect x="6" y="6" width="12" height="12" rx="2" />
    <rect x="9" y="9" width="6" height="6" rx="0.5" />
    <path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4" />
  {:else if name === 'brush'}
    <path d="M18.4 2.6a2.1 2.1 0 0 1 3 3L11 16l-4 1 1-4Z" />
    <path d="M5 17c-1.5 0-3 1.2-3 3 0 1.2 1 2 2.2 2 2.3 0 3.8-1.4 3.8-3 0-1-.9-2-3-2Z" />
  {:else if name === 'sun'}
    <circle cx="12" cy="12" r="4" />
    <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
  {:else if name === 'chevron-left'}
    <path d="M15 18l-6-6 6-6" />
  {:else if name === 'chevron-right'}
    <path d="M9 18l6-6-6-6" />
  {:else if name === 'compact'}
    <polyline points="4 14 10 14 10 20" />
    <polyline points="20 10 14 10 14 4" />
    <line x1="14" y1="10" x2="21" y2="3" />
    <line x1="3" y1="21" x2="10" y2="14" />
  {:else if name === 'lock'}
    <rect x="4" y="11" width="16" height="10" rx="2" />
    <path d="M8 11V7a4 4 0 0 1 8 0v4" />
  {:else if name === 'unlock'}
    <rect x="4" y="11" width="16" height="10" rx="2" />
    <path d="M8 11V7a4 4 0 0 1 7.6-1.7" />
  {:else if name === 'wave'}
    <path d="M2 12c2.2-5 4.4-5 6.6 0s4.4 5 6.6 0 4.4-5 6.6 0" />
    <path d="M2 12c2.2 2.4 4.4 2.4 6.6 0s4.4-2.4 6.6 0 4.4 2.4 6.6 0" opacity="0.45" />
  {:else if name === 'layers'}
    <polygon points="12 2 2 7 12 12 22 7 12 2" />
    <polyline points="2 12 12 17 22 12" />
    <polyline points="2 17 12 22 22 17" />
  {:else if name === 'code'}
    <polyline points="16 18 22 12 16 6" />
    <polyline points="8 6 2 12 8 18" />
  {:else if name === 'alert'}
    <path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" />
    <line x1="12" y1="9" x2="12" y2="13" />
    <line x1="12" y1="17" x2="12.01" y2="17" />
  {/if}
</svg>
