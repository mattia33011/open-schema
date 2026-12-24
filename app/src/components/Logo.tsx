/** The open-schema symbol: two interlocking schemas in three teals. The app icon and docs/logo.svg are the same on a dark tile. */
export function Logo({ size }: { size: number }) {
  return (
    <svg viewBox="4 4 56 56" width={size} height={size} aria-hidden="true">
      <rect x="8" y="8" width="33" height="33" rx="9" fill="#12A594" />
      <rect x="23" y="23" width="33" height="33" rx="9" fill="#6FE3D2" />
      <path d="M23 32a9 9 0 0 1 9-9h9v9a9 9 0 0 1-9 9h-9Z" fill="#0A5F55" />
    </svg>
  );
}
