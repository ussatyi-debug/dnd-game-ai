// Значки плеера озвучки — своими SVG: «⏸» и «⏹» Android рисовал цветными эмодзи, а «▶» и
// «⟲» — текстом (06.12.2026). SVG одного цвета и размера на всех экранах.

const box = { width: 14, height: 14, viewBox: "0 0 16 16", "aria-hidden": true } as const;

export function PlayIcon({ size = 14 }: { size?: number }) {
  return (
    <svg {...box} width={size} height={size} fill="currentColor">
      <path d="M4 2.5v11l9-5.5z" />
    </svg>
  );
}

export function PauseIcon() {
  return (
    <svg {...box} fill="currentColor">
      <rect x="3.5" y="2.5" width="3" height="11" rx="0.5" />
      <rect x="9.5" y="2.5" width="3" height="11" rx="0.5" />
    </svg>
  );
}

export function StopIcon() {
  return (
    <svg {...box} fill="currentColor">
      <rect x="3" y="3" width="10" height="10" rx="1" />
    </svg>
  );
}

export function RestartIcon() {
  return (
    <svg {...box} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M3.5 8a4.5 4.5 0 1 0 1.4-3.3" />
      <path d="M3.2 2.2v3h3" />
    </svg>
  );
}
